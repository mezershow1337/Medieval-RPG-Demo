//! Сервер: факел в левой руке горит и прогорает. Взять факел в руку — зажечь его: нужно
//! огниво в сумке или огонь рядом (очаг, горн, настенный факел, светильник, горящий факел
//! другого игрока). Горит около двух игровых часов, потом в руке остаётся головня —
//! «Догоревший факел» уходит в сумку (или падает под ноги, если сумка полна).
//!
//! Сколько огня осталось, хранится в самом факеле (`Make::dur`/`dur_max` = секунды горения):
//! убрал недогоревший, продал, сохранился и вышел — потом догорит остаток. Клиент узнаёт
//! остаток из сумки (сервер присылает её каждые [`SYNC_STEP`] с горения) и сам ведёт его
//! между присылками: пламя и свет сникают по мере прогорания, а не только в последние секунды.
//! Игроки с огнём видны стражникам и свидетелям издалека (`CivilWorld::torch_bearers`).

use crate::inventory::Target;
use crate::items::{EquipSlot, Item, ItemBaseId, ItemUid, Make, Quality};
use crate::loot_net::Owner;
use crate::loot_server::LootWorld;
use bevy::prelude::*;
use bevy_renet::RenetServer;

/// Сколько горит факел, реальных секунд: два игровых часа (`world_clock::TIME_SCALE` = 20).
pub const BURN_SECS: f32 = 2.0 * 3600.0 / 20.0;
/// От огня ближе этого факел можно зажечь, м.
const LIGHT_REACH: f32 = 2.5;
/// Как часто (секунд горения) присылать игроку сумку с остатком огня.
pub const SYNC_STEP: f32 = 15.0;

pub struct TorchServerPlugin;

impl Plugin for TorchServerPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, burn_torches);
    }
}

/// Сколько секунд ещё гореть факелу. Новый (без отметки) — полный: [`BURN_SECS`].
pub fn fuel_left(item: &Item) -> f32 {
    match &item.make {
        Some(m) if is_fuel(m) => m.dur.clamp(0.0, BURN_SECS),
        _ => BURN_SECS,
    }
}

/// Отметка горения: `dur_max` = [`BURN_SECS`] (у старых факелов из лавки там была прочность).
fn is_fuel(m: &Make) -> bool {
    (m.dur_max - BURN_SECS).abs() < 0.5
}

/// Записать в факел, сколько ему ещё гореть.
pub fn set_fuel(item: &mut Item, left: f32) {
    let left = left.clamp(0.0, BURN_SECS);
    match &mut item.make {
        Some(m) if is_fuel(m) => m.dur = left,
        _ => item.make = Some(Box::new(Make { smith: String::new(), finish: 0.5, edge: 0.0, balance: 0.0, flaws: Vec::new(), dur: left, dur_max: BURN_SECS, carbon: 0.0 })),
    }
}

/// Неподвижный огонь уровня: очаги, горны, факелы в скобах, светильники.
fn level_fires() -> &'static [Vec3] {
    static FIRES: std::sync::OnceLock<Vec<Vec3>> = std::sync::OnceLock::new();
    FIRES.get_or_init(|| {
        let l = crate::level::shared();
        let mut v: Vec<Vec3> = l.torches.iter().map(|t| t.pos).collect();
        v.extend(l.hearths.iter().copied());
        v.extend(l.lamps.iter().map(|x| x.pos));
        v.extend(l.forges.iter().map(|f| f.fire));
        v.extend(crate::level::places::hearths().iter().copied());
        v
    })
}

pub fn is_torch(item: &Item) -> bool {
    crate::torch::torch_base() == Some(item.base)
}

/// Есть ли рядом огонь, от которого зажечь факел (без огнива).
pub fn fire_near(feet: Vec3, others_with_torch: impl IntoIterator<Item = Vec3>) -> bool {
    let near = |p: Vec3| {
        let d = p - feet;
        Vec2::new(d.x, d.z).length() < LIGHT_REACH && d.y.abs() < 3.0
    };
    level_fires().iter().any(|p| near(*p)) || others_with_torch.into_iter().any(near)
}

/// Почему нельзя взять этот факел в руку (`None` — можно; не факел — тоже можно).
pub fn cannot_light(world: &LootWorld, player: u64, from: Owner, uid: ItemUid, feet: Vec3) -> Option<&'static str> {
    let item = match from {
        Owner::Me => world.inventories.get(&player).and_then(|i| i.find(uid)).map(|(_, i)| i),
        Owner::Container(id) => world.corpses.get(&id).and_then(|c| c.inv.find(uid)).map(|(_, i)| i),
    }?;
    if !is_torch(item) {
        return None;
    }
    let steel = ItemBaseId::find(crate::torch::FIRE_STEEL);
    let inv = world.inventories.get(&player)?;
    if inv.all_items().any(|i| Some(i.base) == steel) {
        return None;
    }
    let others = world.inventories.iter().filter(|(p, inv)| **p != player && inv.equipped(EquipSlot::OffHand).is_some_and(is_torch)).filter_map(|(p, _)| world.positions.get(p).copied());
    if fire_near(feet, others) {
        return None;
    }
    Some("Нечем зажечь факел: нужно огниво или огонь рядом")
}

fn burn_torches(
    time: Res<Time>,
    world: Option<ResMut<LootWorld>>,
    server: Option<ResMut<RenetServer>>,
    game: Option<Res<crate::server::GameWorld>>,
    civil: Option<ResMut<crate::civil_server::CivilWorld>>,
) {
    let (Some(mut world), Some(mut server)) = (world, server) else { return };
    let dt = time.delta_secs();
    let world = &mut *world;
    // Где игроки (для огня от чужого факела и для свидетелей).
    if let Some(game) = &game {
        world.positions.clear();
        for (id, a) in &game.actors {
            if a.kind == crate::protocol::ActorKind::Player && a.alive {
                world.positions.insert(*id, a.pose.feet);
            }
        }
    }
    // Для снимков: `MRPG_TORCH_DEMO` — каждому игроку сразу факел в левую руку, и он не прогорает.
    let demo = std::env::var_os("MRPG_TORCH_DEMO").is_some();
    if demo {
        let pids: Vec<u64> = world.inventories.keys().copied().collect();
        for pid in pids {
            let Some(inv) = world.inventories.get_mut(&pid) else { continue };
            if inv.equipped(EquipSlot::OffHand).is_some() {
                continue;
            }
            let Some(uid) = inv.all_items().find(|i| is_torch(i)).map(|i| i.uid) else { continue };
            let Some((item, _)) = inv.take(uid) else { continue };
            let _ = inv.place(item, Target::Equip(EquipSlot::OffHand));
            world.sync(&mut server, pid, &[Owner::Me], &[]);
        }
    }
    let mut burnt_out = Vec::new();
    let mut resync = Vec::new();
    let mut bearers = Vec::new();
    for (pid, inv) in world.inventories.iter_mut() {
        let Some(t) = inv.equipped_mut(EquipSlot::OffHand).filter(|i| is_torch(i)) else { continue };
        let before = fuel_left(t);
        // Для снимков факел не прогорает.
        let left = if demo { before } else { (before - dt).max(0.0) };
        if left != before || t.make.is_none() {
            set_fuel(t, left);
        }
        if left <= 0.0 {
            burnt_out.push((*pid, t.uid));
        } else if (before / SYNC_STEP).ceil() != (left / SYNC_STEP).ceil() {
            resync.push(*pid);
        }
        if let Some(p) = world.positions.get(pid) {
            bearers.push(*p + Vec3::Y * 1.3);
        }
    }
    if let Some(mut civil) = civil {
        civil.torch_bearers = bearers;
    }
    for pid in resync {
        world.sync(&mut server, pid, &[Owner::Me], &[]);
    }
    for (pid, uid) in burnt_out {
        let Some(inv) = world.inventories.get_mut(&pid) else { continue };
        inv.take(uid);
        let Some(base) = ItemBaseId::find(crate::torch::BURNT) else { continue };
        let stub = Item { uid: world.uids.next(), base, quality: Quality::Common, affixes: vec![], count: 1, make: None };
        let dropped = inv.place(stub, Target::Auto).err();
        if let Some(stub) = dropped
            && let Some(at) = world.positions.get(&pid).copied()
        {
            world.spawn_ground(&mut server, at + Vec3::Y * 0.9, Vec3::new(0.0, -0.5, 0.0), stub);
        }
        crate::loot_server::notice(&mut server, pid, "Факел догорел — осталась головня");
        world.sync(&mut server, pid, &[Owner::Me], &[]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn torch_burns_two_game_hours() {
        assert!((BURN_SECS as f64 * crate::world_clock::TIME_SCALE - 7200.0).abs() < 1.0);
    }

    #[test]
    fn fuel_is_kept_in_the_torch() {
        let base = crate::torch::torch_base().expect("факел");
        let mut uids = crate::items::UidGen::default();
        let mut t = crate::items::plain_item(base, Quality::Common, 1, &mut uids);
        t.make = Some(Box::new(Make::stock(base.base(), Quality::Common)));
        // Из лавки: прочность от формы, а не огонь — считается полным.
        assert_eq!(fuel_left(&t), BURN_SECS);
        set_fuel(&mut t, 100.0);
        assert_eq!(fuel_left(&t), 100.0);
        // Остаток переживает сохранение (вещь сохраняется целиком, номер новый).
        let copy = t.clone();
        assert_eq!(fuel_left(&copy), 100.0);
        set_fuel(&mut t, -5.0);
        assert_eq!(fuel_left(&t), 0.0);
    }
}

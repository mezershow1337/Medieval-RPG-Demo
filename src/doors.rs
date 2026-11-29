//! Двери: каждая дверь уровня открывается и закрывается на «E», состояние общее для всех игроков.
//!
//! Где стоят двери, знают и сервер, и клиент: уровень строится одинаково (`level::Layout::doors`),
//! номер двери — её индекс. Коллизия закрытой створки живёт в `LevelColliders` (флаг открытости
//! меняется без перестройки сетки), поэтому двери останавливают и игроков, и NPC, и стрелы.
//! Сервер — источник правды: клиент просит «открой/закрой», сервер проверяет расстояние и что
//! в проёме никто не стоит, и рассылает новое состояние.
//!
//! Распахнутая створка тоже твёрдая: у каждой двери есть коробки открытых створок (встают
//! поперёк стены у петли, `DoorSpec::open_boxes`). Дверь не распахнётся на того, кто стоит там,
//! куда пойдёт створка. Жители и бойцы мира сами открывают дверь, к которой подошли, и
//! прикрывают её за собой ([`NpcDoors`]). Ворота крепостей — тоже двери, но с засовом и своим
//! распорядком (`gates.rs`).

use crate::collision::{Body, LevelColliders};
use crate::level::DoorSpec;
use crate::protocol::{decode, encode};
use bevy::prelude::*;
use bevy_renet::{RenetClient, RenetServer, RenetServerEvent, renet::ServerEvent};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Канал renet для дверей (надёжный, по порядку). Настроен в `protocol::connection_config`.
pub const CH_DOOR: u8 = 8;

/// Дотянуться до двери можно с этого расстояния (от глаз до проёма, метры).
pub const DOOR_REACH: f32 = 2.6;

#[derive(Serialize, Deserialize, Debug, Clone)]
pub enum DoorClientMessage {
    /// Открыть закрытую или закрыть открытую.
    Toggle { id: u32 },
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub enum DoorServerMessage {
    /// Все двери при подключении: бит на дверь (1 — открыта).
    All(Vec<u8>),
    Set { id: u32, open: bool },
    /// Ворота отпирают: засов уходит в стену, через [`crate::gates::UNBAR_SECS`] придёт `Set`.
    Unbar { id: u32 },
}

pub fn pack(level: &LevelColliders) -> Vec<u8> {
    let n = level.door_count();
    let mut bits = vec![0u8; n.div_ceil(8)];
    for id in 0..n {
        if level.door_open(id) {
            bits[id / 8] |= 1 << (id % 8);
        }
    }
    bits
}

pub fn unpack(level: &LevelColliders, bits: &[u8]) {
    for id in 0..level.door_count() {
        let open = bits.get(id / 8).is_some_and(|b| b & (1 << (id % 8)) != 0);
        level.set_door_open(id, open);
    }
}

/// Расстояние от точки до проёма двери (до коробки закрытой створки).
pub fn distance_to_door(level: &LevelColliders, id: usize, p: Vec3) -> f32 {
    let Some(b) = level.door_box(id) else { return f32::MAX };
    let q = p.clamp(b.min, b.max);
    p.distance(q)
}

/// Никто не стоит там, куда встанут распахнутые створки (иначе створка «прошла» бы сквозь него
/// и он застрял бы в ней).
pub fn swing_clear(level: &LevelColliders, id: usize, game: &crate::server::GameWorld) -> bool {
    let boxes: Vec<_> = level.door_leaf_boxes(id).collect();
    !game.actors.values().any(|a| a.alive && boxes.iter().any(|b| Body::STANDING.aabb_at(a.pose.feet).overlaps(b)))
}

/// В проёме никого (можно закрыть).
pub fn doorway_clear(level: &LevelColliders, id: usize, game: &crate::server::GameWorld) -> bool {
    let Some(b) = level.door_box(id) else { return true };
    !game.actors.values().any(|a| a.alive && Body::STANDING.aabb_at(a.pose.feet).overlaps(&b))
}

/// Открыть или закрыть дверь и разослать всем.
pub fn set_door(level: &LevelColliders, server: &mut RenetServer, id: u32, open: bool) {
    level.set_door_open(id as usize, open);
    server.broadcast_message(CH_DOOR, encode(&DoorServerMessage::Set { id, open }));
}

// ---------------------------------------------------------------------------
// Сервер
// ---------------------------------------------------------------------------

pub struct DoorServerPlugin;

impl Plugin for DoorServerPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<NpcDoors>().add_observer(on_connection).add_systems(Update, (receive_door_messages, npc_doors).chain());
    }
}

fn on_connection(event: On<RenetServerEvent>, mut server: ResMut<RenetServer>, level: Res<LevelColliders>) {
    if let ServerEvent::ClientConnected { client_id } = &event.0 {
        server.send_message(*client_id, CH_DOOR, encode(&DoorServerMessage::All(pack(&level))));
    }
}

#[allow(clippy::too_many_arguments)]
fn receive_door_messages(
    mut server: ResMut<RenetServer>,
    game: Res<crate::server::GameWorld>,
    level: Res<LevelColliders>,
    mut locks: Option<ResMut<crate::towns_server::Locks>>,
    shutters: Option<Res<crate::shop_hours::ShopShutters>>,
    mut gates: Option<ResMut<crate::gates::GateWorld>>,
    mut npc: ResMut<NpcDoors>,
) {
    for pid in server.clients_id() {
        while let Some(bytes) = server.receive_message(pid, CH_DOOR) {
            let Some(DoorClientMessage::Toggle { id }) = decode::<DoorClientMessage>(&bytes) else { continue };
            let id = id as usize;
            let Some(actor) = game.actors.get(&pid).filter(|a| a.alive) else { continue };
            if id >= level.door_count() {
                continue;
            }
            let eye = actor.pose.feet + Vec3::Y * 1.6;
            // Небольшой запас на задержку сети.
            if distance_to_door(&level, id, eye) > DOOR_REACH + 0.8 {
                continue;
            }
            // Ворота: днём открыты, ночью их открывает только стража (изнутри можно попросить).
            if let Some(gates) = gates.as_mut()
                && let Some(answer) = gates.player_asks(id as u32, actor.pose.feet, level.door_open(id))
            {
                if let Some(locks) = locks.as_mut()
                    && !answer.is_empty()
                {
                    locks.denied.push((pid, answer));
                }
                server.send_message(pid, CH_DOOR, encode(&DoorServerMessage::Set { id: id as u32, open: level.door_open(id) }));
                continue;
            }
            // Чужой дом заперт, недостроенный — без дверей.
            if let Some(locks) = locks.as_mut()
                && !locks.door(id as u32, pid)
            {
                server.send_message(pid, CH_DOOR, encode(&DoorServerMessage::Set { id: id as u32, open: level.door_open(id) }));
                continue;
            }
            // Ставни лавки на ночь заперты снаружи (изнутри выйти можно).
            if let Some(Err(why)) = shutters.as_ref().map(|s| s.may_toggle(id as u32, actor.pose.feet)) {
                if let Some(locks) = locks.as_mut() {
                    locks.denied.push((pid, why));
                }
                server.send_message(pid, CH_DOOR, encode(&DoorServerMessage::Set { id: id as u32, open: level.door_open(id) }));
                continue;
            }
            let open = !level.door_open(id);
            // Не захлопываем дверь на ком-то, кто стоит в проёме, и не распахиваем на того,
            // кто стоит у петель (там встанет створка).
            let free = if open { swing_clear(&level, id, &game) } else { doorway_clear(&level, id, &game) };
            if !free {
                if open && let Some(locks) = locks.as_mut() {
                    locks.denied.push((pid, "Створка упирается: у двери кто-то стоит".into()));
                }
                server.send_message(pid, CH_DOOR, encode(&DoorServerMessage::Set { id: id as u32, open: !open }));
                continue;
            }
            // Дверь тронул игрок — жители её больше не прикрывают за собой.
            npc.opened.remove(&(id as u32));
            set_door(&level, &mut server, id as u32, open);
        }
    }
}

/// Жители и бойцы мира у дверей: открывают закрытую дверь, к которой подошли, и прикрывают её
/// за собой, когда отошли (только ту, что открыли сами).
#[derive(Resource, Default)]
pub struct NpcDoors {
    /// Клетки по 4 м -> двери в них (обычные двери, без ворот и ставней лавок).
    cells: HashMap<(i32, i32), Vec<u32>>,
    built: bool,
    /// Открыта жителями: дверь -> когда рядом в последний раз кто-то был.
    pub opened: HashMap<u32, f64>,
    /// Где был каждый житель на прошлой проверке (стоящий у двери её не трогает).
    last: Vec<Vec3>,
    last_actor: HashMap<u64, Vec3>,
    next: f64,
}

/// Как часто проверять (секунды).
const NPC_DOOR_TICK: f64 = 0.2;
/// С какого расстояния (от пояса до проёма) житель открывает дверь.
const NPC_OPEN_AT: f32 = 1.3;
/// Дверь прикрывают, когда в этих метрах никого нет уже столько секунд.
const NPC_NEAR: f32 = 2.2;
const NPC_CLOSE_AFTER: f64 = 2.0;
const CELL: f32 = 4.0;

fn cell(p: Vec3) -> (i32, i32) {
    ((p.x / CELL).floor() as i32, (p.z / CELL).floor() as i32)
}

impl NpcDoors {
    fn build(&mut self, shutters: Option<&crate::shop_hours::ShopShutters>) {
        self.built = true;
        let doors = &crate::level::shared().doors;
        for (id, d) in doors.iter().enumerate() {
            if d.gate.is_some() || shutters.is_some_and(|s| s.list.iter().any(|x| x.door == id as u32)) {
                continue;
            }
            self.cells.entry(cell(d.center)).or_default().push(id as u32);
        }
    }

    /// Двери в клетках вокруг точки.
    fn near(&self, p: Vec3) -> impl Iterator<Item = u32> + '_ {
        let (cx, cz) = cell(p);
        (-1..=1).flat_map(move |dz| (-1..=1).map(move |dx| (cx + dx, cz + dz))).flat_map(|c| self.cells.get(&c).into_iter().flatten().copied())
    }
}

#[allow(clippy::too_many_arguments)]
fn npc_doors(
    time: Res<Time>,
    mut npc: ResMut<NpcDoors>,
    level: Res<LevelColliders>,
    game: Res<crate::server::GameWorld>,
    civil: Option<Res<crate::civil_server::CivilWorld>>,
    locks: Option<Res<crate::towns_server::Locks>>,
    shutters: Option<Res<crate::shop_hours::ShopShutters>>,
    mut server: ResMut<RenetServer>,
) {
    let now = time.elapsed_secs_f64();
    if now < npc.next {
        return;
    }
    npc.next = now + NPC_DOOR_TICK;
    if !npc.built {
        npc.build(shutters.as_deref());
    }
    let npc = &mut *npc;
    // Кто идёт: жители по распорядку (не спят, не «ушли в дом») и бойцы мира.
    let mut walkers: Vec<Vec3> = Vec::new();
    let mut everyone: Vec<Vec3> = Vec::new();
    if let Some(civil) = civil.as_deref() {
        npc.last.resize(civil.people.len(), Vec3::NAN);
        for (i, p) in civil.people.iter().enumerate() {
            if !p.alive() || matches!(p.act, crate::daily_life::Act::Sleep | crate::daily_life::Act::Away) {
                continue;
            }
            everyone.push(p.pos);
            if npc.last[i].distance_squared(p.pos) > 0.03 * 0.03 {
                walkers.push(p.pos);
            }
            npc.last[i] = p.pos;
        }
    }
    for (id, a) in &game.actors {
        if !a.alive {
            continue;
        }
        everyone.push(a.pose.feet);
        if a.brain.is_some() {
            let prev = npc.last_actor.insert(*id, a.pose.feet);
            if prev.is_some_and(|q| q.distance_squared(a.pose.feet) > 0.03 * 0.03) {
                walkers.push(a.pose.feet);
            }
        }
    }
    npc.last_actor.retain(|id, _| game.actors.contains_key(id));
    for p in &walkers {
        let waist = *p + Vec3::Y * 0.9;
        let ids: Vec<u32> = npc.near(*p).collect();
        for id in ids {
            let i = id as usize;
            if level.door_open(i) || distance_to_door(&level, i, waist) > NPC_OPEN_AT {
                continue;
            }
            // Купленный игроком дом заперт: ключ у хозяина.
            if locks.as_deref().is_some_and(|l| !l.npc_may_open(id)) {
                continue;
            }
            if swing_clear(&level, i, &game) {
                set_door(&level, &mut server, id, true);
                npc.opened.insert(id, now);
            }
        }
    }
    // Прикрыть за собой: рядом никого, проём и место створки свободны.
    let mut close = Vec::new();
    for (id, seen) in npc.opened.iter_mut() {
        let i = *id as usize;
        if !level.door_open(i) {
            close.push((*id, false));
            continue;
        }
        if everyone.iter().any(|p| distance_to_door(&level, i, *p + Vec3::Y * 0.9) < NPC_NEAR) {
            *seen = now;
        } else if now - *seen > NPC_CLOSE_AFTER && doorway_clear(&level, i, &game) {
            close.push((*id, true));
        }
    }
    for (id, shut) in close {
        npc.opened.remove(&id);
        if shut {
            set_door(&level, &mut server, id, false);
        }
    }
}

// ---------------------------------------------------------------------------
// Клиент
// ---------------------------------------------------------------------------

pub struct DoorClientPlugin;

impl Plugin for DoorClientPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(DoorAim::default())
            .add_systems(Startup, setup_door_prompt.after(crate::inventory_ui::setup_fonts))
            .add_systems(Update, (receive_doors, door_input).chain().run_if(bevy_renet::client_connected))
            .add_systems(Update, (aim_door, crate::gates::move_bars, swing_doors, crate::gates::gate_sounds, update_door_prompt).chain().in_set(DoorSystems));
    }
}

/// Наведение на двери (после наведения на жителей: у них своё «E»).
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct DoorSystems;

/// На какую дверь смотрит игрок.
#[derive(Resource, Default)]
pub struct DoorAim(pub Option<u32>);

/// Створка: поворачивается вокруг петли (сущность стоит на оси петли).
#[derive(Component)]
pub struct DoorLeaf {
    pub id: u32,
    /// Куда поворачивается при открытии (+1/−1 вокруг Y).
    pub sign: f32,
    pub angle: f32,
    /// Тяжёлая створка ворот: ходит медленно, с разгоном и торможением, ждёт засова.
    pub heavy: bool,
    /// Насколько распахнута (0..1) — для тяжёлых створок.
    pub t: f32,
    /// Ставни лавки — съёмные доски, как в лавках Помпей и Остии: днём их вынимают из паза
    /// порога и уносят внутрь, проём свободен; на ночь вставляют обратно.
    pub removable: bool,
}

/// На сколько распахивается створка: ровно поперёк стены (там её коробка, `DoorSpec::open_boxes`).
pub const OPEN_ANGLE: f32 = std::f32::consts::FRAC_PI_2;
/// Сколько секунд распахиваются ворота.
pub const GATE_SWING_SECS: f32 = 3.4;

/// Клиент: ставит створки во все проёмы (вызывается при постройке уровня).
pub fn spawn_door_leaves(commands: &mut Commands, meshes: &mut Assets<Mesh>, wood: Handle<crate::graphics::SurfaceMaterial>, iron: Handle<crate::graphics::SurfaceMaterial>, oak: Handle<crate::graphics::SurfaceMaterial>, doors: &[DoorSpec]) {
    // Одна створка 1 × 1 м (масштабом растягивается под проём): доски, две оковки, кольцо.
    let mut planks = crate::level::MeshBuilder::default();
    let mut metal = crate::level::MeshBuilder::default();
    let n = 5;
    for k in 0..n {
        let x0 = k as f32 / n as f32;
        let x1 = (k + 1) as f32 / n as f32 - 0.008;
        planks.cuboid(Vec3::new(x0, 0.0, -0.035), Vec3::new(x1, 1.0, 0.035));
    }
    // Поперечные планки с обеих сторон.
    for y in [0.15, 0.82] {
        planks.cuboid(Vec3::new(0.04, y, 0.035), Vec3::new(0.96, y + 0.07, 0.06));
        metal.cuboid(Vec3::new(0.0, y + 0.02, -0.05), Vec3::new(0.75, y + 0.05, -0.035));
    }
    metal.cuboid(Vec3::new(0.86, 0.46, -0.07), Vec3::new(0.9, 0.52, 0.07));
    let leaf_mesh = meshes.add(planks.build());
    let metal_mesh = meshes.add(metal.build());
    for (id, d) in doors.iter().enumerate() {
        for (k, leaf) in d.leaves().enumerate() {
            // Створка лежит от петли к середине проёма: локальный +X — от петли.
            let dir = leaf.closed;
            let base_yaw = (-dir.z).atan2(dir.x);
            let base = Quat::from_rotation_y(base_yaw);
            // Открывается туда, куда смотрит `swing` (у ворот — внутрь крепости).
            let sign = if (base * Vec3::Z).dot(leaf.open) > 0.0 { -1.0 } else { 1.0 };
            let removable = crate::shop_hours::shutter(id as u32).is_some();
            let angle = if d.open && !removable { OPEN_ANGLE } else { 0.0 };
            let mut e = commands.spawn((
                DoorLeaf { id: id as u32, sign, angle, heavy: d.gate.is_some(), t: if d.open { 1.0 } else { 0.0 }, removable },
                Transform::from_translation(leaf.hinge).with_rotation(base * Quat::from_rotation_y(sign * angle)),
                if removable && d.open { Visibility::Hidden } else { Visibility::default() },
            ));
            if let Some(g) = d.gate {
                // Изнанка (поперечины, засов) — по локальной оси Z, если она смотрит внутрь крепости.
                let inside = if (base * Vec3::Z).dot(g.inward) > 0.0 { 1.0 } else { -1.0 };
                let (oak_mb, iron_mb) = crate::gates::leaf_meshes(leaf.width, d.height - 0.006, inside, if k == 0 { 1.0 } else { -1.0 });
                let (oak_m, iron_m) = (meshes.add(oak_mb.build()), meshes.add(iron_mb.build()));
                e.with_children(|p| {
                    p.spawn((Mesh3d(oak_m), MeshMaterial3d(oak.clone()), Transform::IDENTITY));
                    p.spawn((Mesh3d(iron_m), MeshMaterial3d(iron.clone()), Transform::IDENTITY));
                });
                continue;
            }
            e.with_children(|p| {
                let scale = Vec3::new(leaf.width, d.height - 0.03, 1.0);
                p.spawn((Mesh3d(leaf_mesh.clone()), MeshMaterial3d(wood.clone()), Transform::from_scale(scale)));
                p.spawn((Mesh3d(metal_mesh.clone()), MeshMaterial3d(iron.clone()), Transform::from_scale(scale)));
            });
        }
        if d.gate.is_some() {
            crate::gates::spawn_bar(commands, meshes, oak.clone(), iron.clone(), id as u32, d);
        }
    }
}

fn receive_doors(mut client: ResMut<RenetClient>, level: Res<LevelColliders>, time: Res<Time>, mut cues: ResMut<crate::gates::GateCues>) {
    while let Some(bytes) = client.receive_message(CH_DOOR) {
        match decode::<DoorServerMessage>(&bytes) {
            Some(DoorServerMessage::All(bits)) => unpack(&level, &bits),
            Some(DoorServerMessage::Set { id, open }) => level.set_door_open(id as usize, open),
            Some(DoorServerMessage::Unbar { id }) => {
                cues.0.insert(id, time.elapsed_secs());
            }
            None => {}
        }
    }
}

/// Плавный разгон и торможение тяжёлой створки.
fn ease(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}

fn swing_doors(time: Res<Time>, level: Res<LevelColliders>, mut anim: ResMut<crate::gates::GateAnim>, mut leaves: Query<(&mut DoorLeaf, &mut Transform, &mut Visibility)>) {
    let dt = time.delta_secs();
    let step = dt * 2.6;
    for (mut leaf, mut t, mut vis) in &mut leaves {
        let open = level.door_open(leaf.id as usize);
        if leaf.removable {
            // Ставни не поворачиваются: днём их нет, ночью они стоят в пазу.
            let want = if open { Visibility::Hidden } else { Visibility::Inherited };
            if *vis != want {
                *vis = want;
            }
            continue;
        }
        if leaf.heavy {
            // Ворота: распахиваются, только когда засов ушёл в стену.
            let target = if !open {
                0.0
            } else if anim.bar(leaf.id) >= 1.0 {
                1.0
            } else {
                leaf.t
            };
            let pose = crate::gates::shot_pose().map(|(_, l)| l);
            if (leaf.t - target).abs() > 1e-4 || pose.is_some() {
                leaf.t = pose.unwrap_or(leaf.t + (target - leaf.t).clamp(-dt / GATE_SWING_SECS, dt / GATE_SWING_SECS));
                let angle = OPEN_ANGLE * ease(leaf.t);
                t.rotate_local_y(leaf.sign * (angle - leaf.angle));
                leaf.angle = angle;
            }
            anim.note_leaf(leaf.id, leaf.t);
            continue;
        }
        let target = if open { OPEN_ANGLE } else { 0.0 };
        if (leaf.angle - target).abs() < 1e-4 {
            continue;
        }
        let delta = (target - leaf.angle).clamp(-step, step);
        leaf.angle += delta;
        t.rotate_local_y(leaf.sign * delta);
    }
}

#[allow(clippy::too_many_arguments)]
fn aim_door(
    mut aim: ResMut<DoorAim>,
    level: Res<LevelColliders>,
    loot: Res<crate::loot_client::LootState>,
    trade: Res<crate::trade_client::TradeState>,
    lore: Res<crate::lore_client::LoreView>,
    resident: Res<crate::residents::ResidentAim>,
    camera: Query<&GlobalTransform, With<crate::player::PlayerCamera>>,
) {
    aim.0 = None;
    // Тела, вещи, торговцы и травы важнее: у них своё «E».
    if loot.ui_open || loot.target.is_some() || trade.window_open() || trade.aim.is_some() || lore.target.is_some() || resident.0.is_some() {
        return;
    }
    let Ok(cam) = camera.single() else { return };
    let origin = cam.translation();
    let dir = cam.forward().as_vec3();
    let mut best: Option<(f32, u32)> = None;
    for id in 0..level.door_count() {
        let Some(b) = level.door_box(id) else { continue };
        // Быстрый отсев по расстоянию.
        let c = (b.min + b.max) / 2.0;
        if Vec2::new(c.x - origin.x, c.z - origin.z).length_squared() > 36.0 {
            continue;
        }
        // Луч против коробки проёма, чуть утолщённой (за открытую створку тоже можно взяться).
        let pad = Vec3::new(0.25, 0.0, 0.25);
        if let Some(t) = ray_box(origin, dir, b.min - pad, b.max + pad)
            && t <= DOOR_REACH
            && best.is_none_or(|(bt, _)| t < bt)
        {
            best = Some((t, id as u32));
        }
    }
    aim.0 = best.map(|(_, id)| id);
}

/// Пересечение луча с коробкой: расстояние до входа (или 0, если начало внутри).
fn ray_box(origin: Vec3, dir: Vec3, min: Vec3, max: Vec3) -> Option<f32> {
    let inv = dir.recip();
    let t0 = (min - origin) * inv;
    let t1 = (max - origin) * inv;
    let near = t0.min(t1).max_element();
    let far = t0.max(t1).min_element();
    (far >= near.max(0.0)).then_some(near.max(0.0))
}

fn door_input(keys: Res<ButtonInput<KeyCode>>, aim: Res<DoorAim>, mut client: ResMut<RenetClient>, loot: Res<crate::loot_client::LootState>) {
    if loot.ui_open {
        return;
    }
    if keys.just_pressed(KeyCode::KeyE)
        && let Some(id) = aim.0
    {
        client.send_message(CH_DOOR, encode(&DoorClientMessage::Toggle { id }));
    }
}

#[derive(Component)]
struct DoorPrompt;

fn setup_door_prompt(mut commands: Commands, fonts: Res<crate::inventory_ui::UiFonts>) {
    commands
        .spawn(Node { position_type: PositionType::Absolute, width: percent(100), top: percent(56), justify_content: JustifyContent::Center, ..default() })
        .with_children(|p| {
            crate::ui_theme::theme().plaque(p).with_children(|p| {
                p.spawn((
                    DoorPrompt,
                    Text::new(""),
                    TextFont {
                        font: fonts.bold.clone().into(),
                        font_size: bevy::text::FontSize::Px(20.0),
                        ..default()
                    },
                    TextColor(Color::WHITE),
                    TextShadow::default(),
                    crate::ui_theme::Plaque,
                ));
            });
        });
}

fn update_door_prompt(
    aim: Res<DoorAim>,
    level: Res<LevelColliders>,
    clock: Option<Res<crate::world_clock::WorldClock>>,
    camera: Query<&GlobalTransform, With<crate::player::PlayerCamera>>,
    mut text: Single<&mut Text, With<DoorPrompt>>,
) {
    let hour = clock.as_ref().map_or(12.0, |c| c.hour());
    let gate = aim.0.and_then(|id| {
        let feet = camera.single().map(|c| c.translation() - Vec3::Y * 1.6).ok()?;
        crate::gates::prompt(id, level.door_open(id as usize), feet, hour)
    });
    let line = match aim.0 {
        _ if gate.is_some() => gate.unwrap_or_default(),
        Some(id) if level.door_open(id as usize) => "[E] Закрыть дверь".to_string(),
        Some(id) => {
            // Запертые на ночь ставни лавки снаружи не открыть (сервер всё равно откажет).
            let feet = camera.single().map(|c| c.translation() - Vec3::Y * 1.6).ok();
            match (crate::shop_hours::shutter(id), feet) {
                (Some(s), Some(feet)) if !crate::shops::is_open(s.hours, hour) && !s.shop.contains(feet, 0.25) => {
                    format!("Лавка заперта на ночь · открыта {}", crate::shops::hours_text(s.hours))
                }
                _ => "[E] Открыть дверь".to_string(),
            }
        }
        None => String::new(),
    };
    if text.0 != line {
        text.0 = line;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collision::Aabb;

    #[test]
    fn bits_round_trip() {
        let layout = crate::level::layout();
        assert!(layout.doors.len() > 300, "мало дверей: {}", layout.doors.len());
        let level = crate::level::colliders(layout);
        for id in (0..level.door_count()).step_by(3) {
            level.set_door_open(id, !level.door_open(id));
        }
        let bits = pack(&level);
        let other = crate::level::level_colliders();
        unpack(&other, &bits);
        for id in 0..level.door_count() {
            assert_eq!(level.door_open(id), other.door_open(id));
        }
    }

    #[test]
    fn open_leaves_are_solid() {
        let layout = crate::level::layout();
        let level = crate::level::colliders(&layout);
        // Обычная одностворчатая дверь на первом этаже готового дома.
        let (id, d) = layout.doors.iter().enumerate().find(|(i, d)| !d.double && d.gate.is_none() && d.center.y.abs() < 0.1 && level.door_leaf_boxes(*i).count() == 1).expect("дверь");
        let leaf = d.open_boxes()[0];
        let probe = Aabb::new((leaf.min + leaf.max) / 2.0 - Vec3::splat(0.01), (leaf.min + leaf.max) / 2.0 + Vec3::splat(0.01));
        level.set_door_leafless(id, false);
        level.set_door_open(id, false);
        assert_eq!(level.boxes_touching(probe).count(), 0, "закрытая дверь: створки у стены нет");
        level.set_door_open(id, true);
        assert!(level.boxes_touching(probe).count() > 0, "распахнутая створка твёрдая");
        level.set_door_leafless(id, true);
        assert_eq!(level.boxes_touching(probe).count(), 0, "без створок — пусто");
    }

    #[test]
    fn gates_block_when_shut_and_let_through_when_open() {
        let layout = crate::level::layout();
        let level = crate::level::colliders(&layout);
        let gates: Vec<(usize, DoorSpec)> = layout.doors.iter().enumerate().filter(|(_, d)| d.gate.is_some()).map(|(i, d)| (i, *d)).collect();
        assert!(gates.len() >= 3, "ворот: {}", gates.len()); // цитадель и двое городских
        for (id, d) in gates {
            let g = d.gate.unwrap();
            let (along, _) = d.axes();
            // Ворота стоят в арке: в проходе свободно с обеих сторон.
            for k in [-2.2f32, 0.0, 2.2] {
                for u in [-0.9f32, 0.0, 0.9] {
                    let p = d.center + g.inward * k + along * u + Vec3::Y * 0.05;
                    let p = p.with_y(level.ground_height(p.x, p.z).max(p.y));
                    level.set_door_open(id, true);
                    assert!(level.body_is_free(&Body::STANDING, p), "открытые ворота {id} {} загорожены в {p}", d.center);
                    level.set_door_open(id, false);
                    if k == 0.0 {
                        assert!(!level.body_is_free(&Body::STANDING, p), "закрытые ворота {id} пропускают в {p}");
                    }
                }
            }
            // Сквозь щель у колоды не протиснуться.
            for s in [-1.0f32, 1.0] {
                let p = d.center + along * s * (d.width / 2.0 + 0.1);
                assert!(!level.body_is_free(&Body::STANDING, p.with_y(level.ground_height(p.x, p.z).max(p.y))), "щель у откоса ворот {id}");
            }
        }
    }

    #[test]
    fn ray_hits_box() {
        assert!(ray_box(Vec3::ZERO, Vec3::X, Vec3::new(1.0, -1.0, -1.0), Vec3::new(2.0, 1.0, 1.0)).is_some_and(|t| (t - 1.0).abs() < 1e-4));
        assert!(ray_box(Vec3::ZERO, -Vec3::X, Vec3::new(1.0, -1.0, -1.0), Vec3::new(2.0, 1.0, 1.0)).is_none());
    }
}

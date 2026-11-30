//! Крепостные ворота: тяжёлые дубовые створки в арке, засов-брус, комендантский час.
//!
//! Ворота — обычные двери уровня (`doors.rs`, `DoorSpec::gate`): у них та же коллизия закрытых
//! и распахнутых створок и та же рассылка состояния. Здесь — что у них своё:
//! - сервер ([`GateWorld`]): ворота цитадели (замок стратига) на ночь, с [`CLOSE_HOUR`] до
//!   [`OPEN_HOUR`], запирают, утром отпирают. Ночью стража ходит: когда стратиот подходит к
//!   воротам, их отпирают и запирают за ним. Игроку снаружи ночью не откроют, изнутри — можно
//!   попросить выпустить. Отпирая, сервер сначала шлёт `Unbar` (засов уходит в стену) и только
//!   через [`UNBAR_SECS`] — «открыто»: пока засов не вынут, ворота держат.
//!   Городские ворота не запирают (их закрыли бы только при осаде), створки — для вида и коллизии.
//! - клиент: модели створок (доски, поперечины и раскосы с изнанки, кованые полосы, петли,
//!   кольцо), засов, который выдвигается из гнезда в откосе, медленный ход створок и звуки:
//!   засов, скрип петель, глухой удар сомкнувшихся створок.

use crate::audio::Sfx;
use crate::collision::LevelColliders;
use crate::doors::{CH_DOOR, DoorServerMessage};
use crate::level::{DoorSpec, GATE_BAR_OUT, GATE_BAR_Y, GATE_LEDGE, GATE_PLANK, MeshBuilder};
use crate::protocol::{ActorKind, encode};
use bevy::prelude::*;
use bevy_renet::RenetServer;
use std::collections::HashMap;

/// Ворота цитадели запирают в этот час (21:00) и отпирают в этот (6:00).
pub const CLOSE_HOUR: f32 = 21.0;
pub const OPEN_HOUR: f32 = 6.0;
/// Сколько секунд засов уходит в стену, прежде чем створки тронутся.
pub const UNBAR_SECS: f64 = 1.3;
/// Сколько секунд засов выдвигается (клиент).
const BAR_SECS: f32 = 1.1;
/// Сколько ворота стоят открытыми ночью после того, как у них в последний раз была стража.
const HOLD_SECS: f64 = 7.0;
/// Стража, идущая к воротам с этого расстояния, — ворота отпирают заранее (чтобы успели
/// распахнуться к её приходу).
const GUARD_SEEN: f32 = 13.0;
const TICK: f64 = 0.25;

/// Комендантский час: ворота цитадели заперты.
pub fn curfew(hour: f32) -> bool {
    hour >= CLOSE_HOUR || hour < OPEN_HOUR
}

fn hhmm(h: f32) -> String {
    format!("{}:{:02}", h.floor() as u32, ((h.fract()) * 60.0).round() as u32)
}

/// Ворота уровня: (номер двери, дверь). Уровень строится одинаково у сервера и клиентов.
fn gate_doors() -> &'static [(u32, DoorSpec)] {
    static ALL: std::sync::OnceLock<Vec<(u32, DoorSpec)>> = std::sync::OnceLock::new();
    ALL.get_or_init(|| crate::level::shared().doors.iter().enumerate().filter(|(_, d)| d.gate.is_some()).map(|(i, d)| (i as u32, *d)).collect())
}

fn gate_door(id: u32) -> Option<&'static DoorSpec> {
    gate_doors().iter().find(|(i, _)| *i == id).map(|(_, d)| d)
}

/// По какую сторону ворот стоит игрок: внутри крепости.
fn inside(d: &DoorSpec, feet: Vec3) -> bool {
    let g = d.gate.expect("ворота");
    (feet - d.center).dot(g.inward) > 0.0
}

/// Подсказка, когда игрок смотрит на ворота (`None` — это не ворота; пустая — молчим).
pub fn prompt(id: u32, open: bool, feet: Vec3, hour: f32) -> Option<String> {
    let d = gate_door(id)?;
    let g = d.gate?;
    if !g.curfew {
        return Some(String::new());
    }
    Some(match (curfew(hour), open) {
        (false, true) => String::new(),
        (false, false) => "Стража отпирает ворота".into(),
        (true, true) => "Ворота открыты для стражи · скоро их снова запрут".into(),
        (true, false) if inside(d, feet) => "[E] Попросить стражу открыть ворота".into(),
        (true, false) => format!("Ворота цитадели заперты на ночь · откроют в {}", hhmm(OPEN_HOUR)),
    })
}

// ---------------------------------------------------------------------------
// Сервер
// ---------------------------------------------------------------------------

pub struct GatesServerPlugin;

impl Plugin for GatesServerPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(GateWorld::from_level()).add_systems(Update, tick_gates);
    }
}

struct Gate {
    door: u32,
    center: Vec3,
    curfew: bool,
    /// Засов уже вынимают: в это время створки откроются.
    pending: Option<f64>,
    /// Ночью — держать открытыми до этого времени (прошла стража, игрок попросил).
    hold_until: f64,
}

/// Ворота и их распорядок (сервер).
#[derive(Resource)]
pub struct GateWorld {
    gates: Vec<Gate>,
    hour: f32,
    now: f64,
    next: f64,
    /// Где был каждый житель и боец на прошлой проверке (кто идёт и куда).
    last: Vec<Vec3>,
    last_actor: HashMap<u64, Vec3>,
}

impl GateWorld {
    pub fn from_level() -> Self {
        let gates = gate_doors().iter().map(|(id, d)| Gate { door: *id, center: d.center, curfew: d.gate.is_some_and(|g| g.curfew), pending: None, hold_until: 0.0 }).collect();
        Self { gates, hour: 12.0, now: 0.0, next: 0.0, last: Vec::new(), last_actor: HashMap::new() }
    }

    /// Игрок нажал «E» у двери `door`, стоя в `feet`. `None` — это не ворота (обычная дверь);
    /// иначе ворота сами игрок не двигает, а ответ — что ему сказать (пустой — ничего).
    pub fn player_asks(&mut self, door: u32, feet: Vec3, open: bool) -> Option<String> {
        let d = gate_door(door)?;
        let (hour, now) = (self.hour, self.now);
        let g = self.gates.iter_mut().find(|g| g.door == door)?;
        if !g.curfew {
            return Some("Городские ворота не запирают: их закрыли бы только при осаде".into());
        }
        if !curfew(hour) {
            return Some(format!("Ворота цитадели открыты до {}; запирает их стража", hhmm(CLOSE_HOUR)));
        }
        if open || g.pending.is_some() {
            return Some(String::new());
        }
        if !inside(d, feet) {
            return Some(format!("Стража не отпирает ворота до утра ({})", hhmm(OPEN_HOUR)));
        }
        g.hold_until = now + HOLD_SECS;
        Some("Стражник отодвигает засов и выпускает вас".into())
    }
}

#[allow(clippy::too_many_arguments)]
fn tick_gates(
    time: Res<Time>,
    clock: Option<Res<crate::world_clock::WorldClock>>,
    mut gates: ResMut<GateWorld>,
    level: Res<LevelColliders>,
    game: Res<crate::server::GameWorld>,
    civil: Option<Res<crate::civil_server::CivilWorld>>,
    mut server: ResMut<RenetServer>,
) {
    let now = time.elapsed_secs_f64();
    let gw = &mut *gates;
    gw.now = now;
    if let Some(c) = clock.as_deref() {
        gw.hour = c.hour();
    }
    if now < gw.next {
        return;
    }
    gw.next = now + TICK;
    let night = curfew(gw.hour);
    // Стража в пути: (где сейчас, где была на прошлой проверке).
    let mut guards: Vec<(Vec3, Vec3)> = Vec::new();
    if let Some(civil) = civil.as_deref() {
        gw.last.resize(civil.people.len(), Vec3::NAN);
        for (i, p) in civil.people.iter().enumerate() {
            let prev = std::mem::replace(&mut gw.last[i], p.pos);
            // Щитоносцы комита — тоже стража (ходят за ним по городу и через ворота).
            let guard = matches!(p.role, Some(crate::level::Role::Soldier | crate::level::Role::Officer | crate::level::Role::Guardsman));
            if guard && p.alive() && !matches!(p.act, crate::daily_life::Act::Sleep | crate::daily_life::Act::Away) {
                guards.push((p.pos, prev));
            }
        }
    }
    for (id, a) in &game.actors {
        if a.alive && a.brain.is_some() && matches!(a.kind, ActorKind::Stratiotes | ActorKind::Bucellarius) {
            let prev = gw.last_actor.insert(*id, a.pose.feet).unwrap_or(Vec3::NAN);
            guards.push((a.pose.feet, prev));
        }
    }
    gw.last_actor.retain(|id, _| game.actors.contains_key(id));
    for g in &mut gw.gates {
        let id = g.door as usize;
        if id >= level.door_count() {
            continue;
        }
        let open = level.door_open(id);
        if let Some(at) = g.pending {
            if now >= at {
                // Створки тронутся, только если там, куда они лягут, никто не стоит.
                if crate::doors::swing_clear(&level, id, &game) {
                    crate::doors::set_door(&level, &mut server, g.door, true);
                    g.pending = None;
                } else {
                    g.pending = Some(now + 0.5);
                }
            }
            continue;
        }
        let want_open = if !g.curfew || !night {
            true
        } else {
            // Стражник идёт к воротам (ближе, чем был) или уже в проходе.
            let flat = |p: Vec3| Vec2::new(p.x - g.center.x, p.z - g.center.z).length();
            if guards.iter().any(|(p, q)| (flat(*p) < GUARD_SEEN && flat(*p) < flat(*q) - 0.02) || flat(*p) < 4.0) {
                g.hold_until = now + HOLD_SECS;
            }
            g.hold_until > now
        };
        if want_open && !open {
            server.broadcast_message(CH_DOOR, encode(&DoorServerMessage::Unbar { id: g.door }));
            g.pending = Some(now + UNBAR_SECS);
        } else if !want_open && open && crate::doors::doorway_clear(&level, id, &game) {
            crate::doors::set_door(&level, &mut server, g.door, false);
        }
    }
}

// ---------------------------------------------------------------------------
// Клиент
// ---------------------------------------------------------------------------

pub struct GatesClientPlugin;

impl Plugin for GatesClientPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<GateCues>().init_resource::<GateAnim>();
    }
}

/// Когда пришло «засов вынимают» (номер двери -> время).
#[derive(Resource, Default)]
pub struct GateCues(pub HashMap<u32, f32>);

/// Где сейчас засов (0 — задвинут, 1 — в стене) и створки (0 — закрыты, 1 — распахнуты).
#[derive(Resource, Default)]
pub struct GateAnim {
    bar: HashMap<u32, f32>,
    leaf: HashMap<u32, f32>,
}

impl GateAnim {
    pub fn bar(&self, id: u32) -> f32 {
        self.bar.get(&id).copied().unwrap_or(1.0)
    }
    pub fn note_leaf(&mut self, id: u32, t: f32) {
        self.leaf.insert(id, t);
    }
    fn leaf(&self, id: u32) -> f32 {
        self.leaf.get(&id).copied().unwrap_or(0.0)
    }
}

/// Засов ворот: брус на кованых скобах с изнанки створок; отпирая, его задвигают в гнездо откоса.
#[derive(Component)]
pub struct GateBar {
    pub id: u32,
    /// Где брус лежит в скобах.
    home: Vec3,
    /// Куда уходит (к откосу) и на сколько.
    dir: Vec3,
    travel: f32,
    slide: f32,
}

fn ease(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}

/// Для снимков: `MRPG_GATE_POSE="засов,створки"` (0..1) — все ворота замирают в этом положении
/// (засов 1 — в стене, створки 1 — распахнуты), как бы ни шли часы.
pub fn shot_pose() -> Option<(f32, f32)> {
    static P: std::sync::OnceLock<Option<(f32, f32)>> = std::sync::OnceLock::new();
    *P.get_or_init(|| {
        let v = std::env::var("MRPG_GATE_POSE").ok()?;
        let (a, b) = v.split_once(',')?;
        Some((a.trim().parse::<f32>().ok()?.clamp(0.0, 1.0), b.trim().parse::<f32>().ok()?.clamp(0.0, 1.0)))
    })
}

/// Модели створки ворот в её осях: +X — от петли к середине проёма, +Y — вверх, по Z — толщина;
/// `inside` — знак Z изнанки; `lap` (+1 у одной створки, −1 у другой) — с какой стороны
/// у кромки притвор. Возвращает (дуб, железо).
pub fn leaf_meshes(w: f32, h: f32, inside: f32, lap: f32) -> (MeshBuilder, MeshBuilder) {
    let mut oak = MeshBuilder::default();
    let mut iron = MeshBuilder::default();
    let t = GATE_PLANK / 2.0;
    let z = |a: f32, b: f32| (inside * a).min(inside * b)..=(inside * a).max(inside * b);
    let zr = |a: f32, b: f32| {
        let r = z(a, b);
        (*r.start(), *r.end())
    };
    let bx = |m: &mut MeshBuilder, x0: f32, x1: f32, y0: f32, y1: f32, za: f32, zb: f32| {
        let (lo, hi) = zr(za, zb);
        m.cuboid(Vec3::new(x0, y0, lo), Vec3::new(x1, y1, hi));
    };
    // Полотно из досок (рисунок досок и гвоздей — в текстуре). Низ уходит чуть под мостовую,
    // край у петли — в колоду, а посередине створки сходятся в четверть (наружная половина
    // толщины одной заходит за другую): иначе в щели сомкнутых ворот светит солнце.
    const LAP: f32 = 0.015;
    bx(&mut oak, -0.03, w + LAP * lap, -0.04, h, -t, 0.0);
    bx(&mut oak, -0.03, w - LAP * lap, -0.04, h, 0.0, t);
    // Поперечины с изнанки и раскосы между ними (нижний конец раскоса — у петли: он упирается).
    let ledges = [0.42, h * 0.5, h - 0.42];
    for y in ledges {
        bx(&mut oak, 0.15, w - 0.04, y - 0.085, y + 0.085, t, t + GATE_LEDGE);
    }
    for k in 0..2 {
        let (y0, y1) = (ledges[k] + 0.09, ledges[k + 1] - 0.09);
        let zc = inside * (t + 0.03);
        oak.beam(Vec3::new(0.28, y0, zc), Vec3::new(w - 0.22, y1, zc), 0.065, 0.03, Vec3::Z);
    }
    // Снаружи — кованые полосы с заклёпками по рядам гвоздей.
    for y in ledges {
        bx(&mut iron, 0.03, w - 0.05, y - 0.04, y + 0.04, -t, -t - 0.012);
        let mut x = 0.12;
        while x < w - 0.08 {
            bx(&mut iron, x - 0.016, x + 0.016, y - 0.016, y + 0.016, -t - 0.012, -t - 0.024);
            x += 0.22;
        }
    }
    // Петли: полосы по поперечинам с изнанки, у петли — проушина на штыре.
    for y in ledges {
        bx(&mut iron, 0.0, w * 0.68, y - 0.035, y + 0.035, t + GATE_LEDGE, t + GATE_LEDGE + 0.012);
        let mut x = 0.2;
        while x < w * 0.66 {
            bx(&mut iron, x - 0.014, x + 0.014, y - 0.014, y + 0.014, t + GATE_LEDGE + 0.012, t + GATE_LEDGE + 0.022);
            x += 0.18;
        }
        iron.prism(Vec3::new(0.0, y - 0.1, 0.0), 0.05, 0.2, 8);
        iron.prism(Vec3::new(0.0, y - 0.16, 0.0), 0.018, 0.32, 6);
    }
    // Кольцо снаружи (тянуть створку), на кованой бляхе.
    let ring = Vec3::new(w - 0.32, h * 0.42, -inside * (t + 0.035));
    bx(&mut iron, w - 0.37, w - 0.27, h * 0.42 + 0.04, h * 0.42 + 0.14, -t, -t - 0.015);
    let pts: Vec<Vec3> = (0..=16).map(|k| ring + Vec3::new((k as f32 / 16.0 * std::f32::consts::TAU).sin() * 0.085, -(k as f32 / 16.0 * std::f32::consts::TAU).cos() * 0.085 + 0.0, 0.0)).collect();
    iron.beam_path(&pts, 0.011, 0.011, Vec3::Z);
    // Скобы засова с изнанки: полка под брусом и наружная щека.
    for x in [0.38, w - 0.3] {
        let (lo, hi) = (GATE_BAR_Y - BAR_HALF - 0.022, GATE_BAR_Y + 0.06);
        bx(&mut iron, x - 0.035, x + 0.035, lo, lo + 0.022, t, t + GATE_BAR_OUT + 0.1);
        bx(&mut iron, x - 0.035, x + 0.035, lo, hi, t + GATE_BAR_OUT + 0.085, t + GATE_BAR_OUT + 0.1);
        bx(&mut oak, x - 0.06, x + 0.06, lo - 0.06, lo, t, t + 0.05);
    }
    (oak, iron)
}

/// Засов ворот `id` (клиент, при постройке уровня).
/// Полвысоты дубового бруса-засова (брус 20 × 15 см).
const BAR_HALF: f32 = 0.1;

pub fn spawn_bar(commands: &mut Commands, meshes: &mut Assets<Mesh>, oak: Handle<crate::graphics::SurfaceMaterial>, iron: Handle<crate::graphics::SurfaceMaterial>, id: u32, d: &DoorSpec) {
    let Some(g) = d.gate else { return };
    let (along, _) = d.axes();
    let len = d.width + 0.5;
    let half = along * len / 2.0 + (Vec3::ONE - along) * 0.075;
    let mut m = MeshBuilder::default();
    m.cuboid(-half.with_y(BAR_HALF), half.with_y(BAR_HALF));
    let mut bands = MeshBuilder::default();
    for f in [-0.42f32, 0.42] {
        let c = along * len * f;
        let hb = along * 0.03 + (Vec3::ONE - along) * 0.082;
        bands.cuboid(c - hb.with_y(BAR_HALF + 0.002), c + hb.with_y(BAR_HALF + 0.002));
    }
    let home = d.center + g.inward * (GATE_PLANK / 2.0 + GATE_BAR_OUT) + Vec3::Y * GATE_BAR_Y;
    let slide = if d.open { 1.0 } else { 0.0 };
    let (dir, travel) = (-along, d.width + 0.35);
    commands
        .spawn((GateBar { id, home, dir, travel, slide }, Transform::from_translation(home + dir * travel * ease(slide)), Visibility::default()))
        .with_children(|p| {
            p.spawn((Mesh3d(meshes.add(m.build())), MeshMaterial3d(oak), Transform::IDENTITY));
            p.spawn((Mesh3d(meshes.add(bands.build())), MeshMaterial3d(iron), Transform::IDENTITY));
        });
}

/// Засов: вынимают, когда ворота отпирают; задвигают, когда створки сомкнулись.
pub fn move_bars(time: Res<Time>, level: Res<LevelColliders>, mut cues: ResMut<GateCues>, mut anim: ResMut<GateAnim>, mut bars: Query<(&mut GateBar, &mut Transform)>) {
    let now = time.elapsed_secs();
    let dt = time.delta_secs();
    cues.0.retain(|_, at| now - *at < 6.0);
    for (mut bar, mut t) in &mut bars {
        let open = level.door_open(bar.id as usize);
        let out = open || cues.0.contains_key(&bar.id) || anim.leaf(bar.id) > 0.0;
        let target = if out { 1.0 } else { 0.0 };
        if let Some((pose, _)) = shot_pose() {
            bar.slide = pose;
            t.translation = bar.home + bar.dir * bar.travel * ease(bar.slide);
        } else if (bar.slide - target).abs() > 1e-4 {
            bar.slide += (target - bar.slide).clamp(-dt / BAR_SECS, dt / BAR_SECS);
            t.translation = bar.home + bar.dir * bar.travel * ease(bar.slide);
        }
        anim.bar.insert(bar.id, bar.slide);
    }
}

#[derive(Default)]
pub struct GateSoundMemory {
    prev: HashMap<u32, (f32, f32)>,
    since: Option<f32>,
}

/// Звуки ворот: засов, скрип петель, удар сомкнувшихся створок.
pub fn gate_sounds(time: Res<Time>, anim: Res<GateAnim>, bars: Query<&GateBar>, mut mem: Local<GateSoundMemory>, mut out: MessageWriter<Sfx>) {
    let now = time.elapsed_secs();
    let since = *mem.since.get_or_insert(now);
    // Первые секунды приходит состояние всех дверей сразу — это не звуки.
    let quiet = now - since < 4.0;
    for bar in &bars {
        let (b, l) = (anim.bar(bar.id), anim.leaf(bar.id));
        let Some((pb, pl)) = mem.prev.insert(bar.id, (b, l)) else { continue };
        if quiet {
            continue;
        }
        let at = bar.home;
        let mid = at - Vec3::Y * (GATE_BAR_Y - 1.8);
        if (pb == 0.0 || pb == 1.0) && b != pb {
            out.write(Sfx::at("gate_bar", at).gain(0.9).range(3.0, 45.0));
        }
        if (pl == 0.0 || pl == 1.0) && l != pl {
            out.write(Sfx::at("gate_creak", mid).gain(1.0).range(4.0, 60.0));
        }
        if pl > 0.0 && l == 0.0 {
            out.write(Sfx::at("gate_boom", mid).gain(1.0).range(5.0, 80.0));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curfew_hours() {
        assert!(curfew(21.5) && curfew(0.0) && curfew(5.9));
        assert!(!curfew(6.0) && !curfew(12.0) && !curfew(20.9));
    }

    #[test]
    fn citadel_gate_is_a_curfew_gate() {
        let gates: Vec<_> = gate_doors().iter().filter(|(_, d)| d.gate.is_some_and(|g| g.curfew)).collect();
        assert_eq!(gates.len(), 1, "ворота цитадели — одни");
        let (_, d) = gates[0];
        // Изнутри — двор цитадели (плац гарнизона).
        let yard = crate::level::place_pos("garrison").expect("плац");
        let inside_p = d.center + d.gate.unwrap().inward * 3.0;
        assert!(inside_p.distance(yard) < (d.center - d.gate.unwrap().inward * 3.0).distance(yard));
        assert!(d.center.distance(yard) < 30.0, "ворота у плаца: {}", d.center);
        assert!(prompt(gates[0].0, false, inside_p, 23.0).unwrap().starts_with("[E]"));
        assert!(prompt(gates[0].0, false, d.center - d.gate.unwrap().inward * 3.0, 23.0).unwrap().contains("заперты"));
        assert_eq!(prompt(gates[0].0, true, inside_p, 12.0).as_deref(), Some(""));
        // Городские ворота тоже стали воротами (с коллизией створок), но их не запирают.
        assert!(gate_doors().len() >= 3, "ворот: {}", gate_doors().len());
    }
}

//! Клиент торговли: торговцы в мире (фигуры и прилавки), наведение и клавиши,
//! приём сообщений сервера. Окна рисует `trade_ui.rs`.
//!
//! Клавиши:
//! - E, глядя на торговца — заговорить (окно торговли);
//! - T, глядя на другого игрока — предложить обмен; Y / N — принять или отказать;
//! - J — репутация у фракций и розыск;
//! - X — бросить урок или смену.

use crate::client::RemoteActor;
use crate::factions::Reputation;
use crate::inventory_ui::UiFonts;
use crate::loot_client::LootState;
use crate::player::PlayerCamera;
use crate::protocol::{ActorKind, decode, encode};
use crate::appearance::{Folk, Look};
use crate::rig::{FootGear, HeadGear, LegGear, NeedsRig, Outfit, RigPose, Tunic};
use crate::trade::MerchantId;
use crate::trade_net::*;
use bevy::prelude::*;
use bevy::window::{CursorGrabMode, CursorOptions, PrimaryWindow};
use bevy_renet::{RenetClient, client_connected};

pub struct TradeClientPlugin;

impl Plugin for TradeClientPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(TradeState::default())
            .add_plugins((crate::trade_ui::TradeUiPlugin, crate::trade_thumbs::TradeThumbsPlugin))
            .add_systems(
                Startup,
                setup_trade_hud.after(crate::inventory_ui::setup_fonts),
            )
            .add_systems(
                Update,
                (receive_trade, trade_keys).chain().run_if(client_connected),
            )
            .add_systems(Update, (aim_merchants, idle_merchants, update_trade_hud))
            .add_systems(Update, local_stalls.run_if(crate::settings::env_flag("MRPG_STALLS_LOCAL")))
            .add_systems(PostUpdate, free_cursor_while_trading);
    }
}

/// На кого смотрит игрок.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Aim {
    Merchant(MerchantId),
    Player(u64),
}

#[derive(Resource, Default)]
pub struct TradeState {
    pub merchants: Vec<MerchantInfo>,
    /// Открытое окно торговца.
    pub view: Option<MerchantView>,
    /// Когда пришло окно (для отсчёта времени заказов).
    pub view_at: f32,
    /// Корзина: что берём с прилавка и что отдаём (номер предмета, штук).
    pub basket_buy: Vec<Line>,
    pub basket_sell: Vec<Line>,
    /// Последняя реплика торговца.
    pub said: Option<String>,
    pub rep: Option<Reputation>,
    pub fine: u32,
    pub rep_open: bool,
    /// Урок или смена: подпись, начало, длительность.
    pub lesson: Option<(String, f32, f32)>,
    /// Приглашение к обмену: от кого, когда.
    pub invite: Option<(u64, f32)>,
    pub p2p: Option<P2pState>,
    pub aim: Option<Aim>,
    /// Растёт при изменениях — окно перестраивается.
    pub rev: u64,
}

impl TradeState {
    pub fn window_open(&self) -> bool {
        self.view.is_some() || self.rep_open || self.p2p.is_some()
    }

    pub fn merchant(&self, id: MerchantId) -> Option<&MerchantInfo> {
        self.merchants.iter().find(|m| m.id == id)
    }
}

pub fn send(client: &mut RenetClient, msg: &TradeClientMessage) {
    client.send_message(CH_TRADE, encode(msg));
}

#[derive(Component)]
pub struct MerchantNpc {
    pub id: MerchantId,
    /// Фаза «дыхания», чтобы торговцы не стояли как статуи синхронно.
    phase: f32,
    /// Часы работы лавки: ночью продавец дома, его не видно и с ним не поговорить.
    hours: Option<[f32; 2]>,
}

impl MerchantNpc {
    /// На месте ли торговец в час `hour`.
    pub fn at_work(&self, hour: f32) -> bool {
        self.hours.is_none_or(|h| crate::shops::is_open(h, hour))
    }
}

pub fn outfit_for(info: &MerchantInfo) -> Outfit {
    use crate::factions::Faction;
    let c = |v: [f32; 3]| Color::srgb(v[0], v[1], v[2]);
    // Облик по народу: ромеи в туниках, готы с длинными волосами, аланы и кочевники в кафтанах.
    let seed = info.id.0 as u64;
    let (tunic, folk, head) = match info.faction {
        Faction::Goths => (Tunic::Gothic, Folk::Goths, HeadGear::Spangenhelm),
        Faction::Alans => (Tunic::Kaftan, Folk::Alans, HeadGear::Conical),
        Faction::Nomads => (Tunic::Kaftan, Folk::Nomads, HeadGear::FeltCap),
        // Среди купцов порта много заморских: сирийцы, египтяне, понтийцы.
        Faction::Merchants if seed % 3 == 1 => (Tunic::Byzantine, Folk::Overseas, HeadGear::Spangenhelm),
        _ => (Tunic::Byzantine, Folk::Romaioi, HeadGear::Spangenhelm),
    };
    let base = Outfit::for_actor(ActorKind::Player, seed).with_look(Look::random(seed.wrapping_mul(31) ^ 0xA11CE, folk));
    Outfit {
        head: if info.look.helmet { head } else { HeadGear::Bare },
        tunic,
        legs: if info.id.0.is_multiple_of(2) { LegGear::Wrapped } else { LegGear::Trousers },
        feet: if info.look.helmet { FootGear::Boots } else { FootGear::Shoes },
        tunic_color: c(info.look.tunic),
        trousers: c(info.look.trousers),
        ..base
    }
}

/// Меши прилавка по материалам.
#[derive(Default)]
struct StallParts(std::collections::HashMap<crate::level::Mat, crate::level::MeshBuilder>);

impl StallParts {
    fn of(&mut self, mat: crate::level::Mat) -> &mut crate::level::MeshBuilder {
        self.0.entry(mat).or_default()
    }
}

/// Торговец с прилавком (то, что приходит с сервером при входе).
fn spawn_merchant(commands: &mut Commands, i: usize, info: &MerchantInfo, meshes: &mut Assets<Mesh>, surfaces: &mut Assets<crate::graphics::SurfaceMaterial>) {
    let pos: Vec3 = info.pos.into();
    commands
        .spawn((
            MerchantNpc { id: info.id, phase: i as f32 * 1.7, hours: info.hours },
            Transform::from_translation(pos).with_rotation(Quat::from_rotation_y(info.yaw)),
            Visibility::default(),
        ))
        .with_children(|p| {
            p.spawn((NeedsRig(outfit_for(info)), Transform::default(), Visibility::default()));
            spawn_stall(p, meshes, surfaces, info);
        });
}

/// Снимки без сети (`MRPG_STALLS_LOCAL=1`): торговцы и прилавки — там же, где их ставит сервер,
/// но сразу, без подключения (на программном рендере в облаке связь рвётся раньше, чем
/// приходит список торговцев).
fn local_stalls(
    mut commands: Commands,
    level: Option<Res<crate::collision::LevelColliders>>,
    npcs: Query<(), With<MerchantNpc>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut surfaces: ResMut<Assets<crate::graphics::SurfaceMaterial>>,
    mut done: Local<bool>,
) {
    let Some(level) = level else { return };
    if *done || !npcs.is_empty() {
        return;
    }
    *done = true;
    for (i, (pos, yaw, stall)) in crate::trade_server::merchant_spots(&level).into_iter().enumerate() {
        let id = MerchantId(i as u16);
        let def = id.def();
        let info = MerchantInfo { id, name: def.name.into(), title: def.title.into(), faction: def.faction, pos: pos.into(), yaw, look: def.look, stall, hours: None };
        spawn_merchant(&mut commands, i, &info, &mut meshes, &mut surfaces);
    }
}

/// Прилавок: стол, навес на столбах и немного товара. За стенами — расстеленный войлок и тюки.
///
/// Всё строится тем же набором, что и уровень (`level::MeshBuilder`), и на тех же фотоматериалах:
/// доски — дерево, жерди — окорённый кругляк, навес — некрашеный лён с подкраской под цвет
/// одежды торговца. Ножки, передняя доска и жерди уходят до земли в каждой своей точке, так что
/// на склоне прилавок не висит; жерди — разной высоты, ровно под наклон навеса.
fn spawn_stall(
    p: &mut ChildSpawnerCommands,
    meshes: &mut Assets<Mesh>,
    surfaces: &mut Assets<crate::graphics::SurfaceMaterial>,
    info: &MerchantInfo,
) {
    use crate::level::Mat;
    // Продавец лавки торгует с каменного прилавка — он часть дома, рисовать нечего.
    if info.stall.iter().any(|b| b.fixed) {
        return;
    }
    let pos: Vec3 = info.pos.into();
    let rot = Quat::from_rotation_y(info.yaw);
    // Земля под точкой прилавка (в системе торговца): не выше его ног и не глубже полутора метров.
    // В городе пол — мостовая, а не рельеф: там считаем ровным.
    let foot = |x: f32, z: f32| -> f32 {
        let w = pos + rot * Vec3::new(x, 0.0, z);
        if crate::level::active() != crate::level::LevelKind::Chersonesus || crate::level::inside_city(w.x, w.z) {
            return 0.0;
        }
        (crate::level::ground_y(w.x, w.z) - pos.y).clamp(-1.5, 0.0) - 0.06
    };
    let mut m = StallParts::default();
    let seed = info.id.0 as u32;
    for b in &info.stall {
        let c = Vec3::from_array(b.center);
        let h = Vec3::from_array(b.half);
        if b.felt {
            felt_spread(&mut m, c, h, seed);
            continue;
        }
        trestle_table(&mut m, c, h, &foot, seed);
    }
    if info.faction.outside_walls() {
        // Тюки с остальным товаром — за спиной торговца: мешки и увязанные кипы шерсти.
        for (i, x) in [-0.6f32, 0.0, 0.6].into_iter().enumerate() {
            let y = foot(x, 0.8).max(-0.3);
            let q = Vec3::new(x, y, 0.8);
            if i == 1 {
                let s = Vec3::new(0.34, 0.24, 0.42);
                m.of(Mat::Felt).cuboid(q - Vec3::new(s.x, 0.0, s.z), q + Vec3::new(s.x, s.y * 2.0, s.z));
                for dz in [-0.22f32, 0.22] {
                    m.of(Mat::Leather).cuboid(q + Vec3::new(-s.x - 0.01, -0.005, dz - 0.02), q + Vec3::new(s.x + 0.01, s.y * 2.0 + 0.01, dz + 0.02));
                }
            } else {
                let hh = 0.55 + i as f32 * 0.04;
                m.of(Mat::Sacking).lathe(q, &[(0.0, 0.0), (0.2, 0.0), (0.27, hh * 0.4), (0.23, hh * 0.82), (0.1, hh * 0.97), (0.05, hh * 1.06), (0.0, hh * 1.08)], 10);
            }
        }
    } else {
        canopy(&mut m, &foot, seed);
    }
    // Ткань навеса — в цвет одежды торговца (крашеный лён), остальное — как в уровне.
    let tunic = info.look.tunic;
    // Лён, подкрашенный под одежду торговца (в тёплых тонах — некрашеный лён желтоват, не бел).
    let dyed = Color::srgb(tunic[0] * 0.6 + 0.12, tunic[1] * 0.6 + 0.1, tunic[2] * 0.6 + 0.06);
    for (mat, mb) in m.0 {
        if mb.is_empty() {
            continue;
        }
        let mut s = crate::graphics::surface_material(mat);
        if mat == Mat::Canvas && !info.faction.outside_walls() {
            // Перекраска фото полностью: фото льна голубоватое, при неполной перекраске полотно
            // выходило серо-голубым, «пластиковым».
            s.base.base_color = dyed;
        }
        let mut mesh = mb.build();
        crate::graphics::push_along_normals(&mut mesh, crate::graphics::depth_rank(mat));
        p.spawn((Mesh3d(meshes.add(mesh)), MeshMaterial3d(surfaces.add(s)), Transform::IDENTITY));
    }
}

/// Стол на козлах: столешница из досок с напуском, спереди — дощатый щит до земли (за ним товар
/// под прилавком), сзади — ножки и проножка. `c`/`h` — коробка столешницы (верх — `c.y + h.y`).
fn trestle_table(m: &mut StallParts, c: Vec3, h: Vec3, foot: &impl Fn(f32, f32) -> f32, seed: u32) {
    use crate::level::Mat;
    let top = c.y + h.y;
    let th = 0.045;
    // Столешница: три-четыре доски вдоль, с щелями и чуть разной толщиной.
    let n = ((h.z * 2.0) / 0.24).round().max(2.0) as usize;
    let bw = h.z * 2.0 / n as f32;
    for k in 0..n {
        let z0 = c.z - h.z + bw * k as f32 + 0.004;
        let dy = ((seed.wrapping_mul(31).wrapping_add(k as u32 * 17) % 5) as f32) * 0.002;
        m.of(Mat::Wood).cuboid(Vec3::new(c.x - h.x - 0.03, top - th - dy, z0), Vec3::new(c.x + h.x + 0.03, top - dy, z0 + bw - 0.008));
    }
    // Перекладины под столешницей.
    for x in [c.x - h.x + 0.12, c.x + h.x - 0.12] {
        m.of(Mat::Wood).cuboid(Vec3::new(x - 0.035, top - th - 0.07, c.z - h.z + 0.02), Vec3::new(x + 0.035, top - th, c.z + h.z - 0.02));
    }
    // Передний щит: вертикальные доски до земли у каждой своей точки.
    let front = c.z - h.z + 0.02;
    let nb = ((h.x * 2.0) / 0.2).round().max(3.0) as usize;
    let w = h.x * 2.0 / nb as f32;
    for k in 0..nb {
        let x0 = c.x - h.x + w * k as f32;
        let y0 = foot(x0 + w * 0.5, front).min(0.0);
        let sag = ((seed.wrapping_add(k as u32 * 7) % 3) as f32) * 0.012;
        m.of(Mat::Wood).cuboid(Vec3::new(x0 + 0.005, y0, front - 0.012), Vec3::new(x0 + w - 0.005, top - th - 0.02 - sag, front + 0.012));
    }
    // Ножки: передние — за щитом, задние — у продавца; между задними — проножка.
    let legs = [(c.x - h.x + 0.06, front + 0.05), (c.x + h.x - 0.06, front + 0.05), (c.x - h.x + 0.06, c.z + h.z - 0.06), (c.x + h.x - 0.06, c.z + h.z - 0.06)];
    for (x, z) in legs {
        let y0 = foot(x, z);
        m.of(Mat::Wood).cuboid(Vec3::new(x - 0.035, y0, z - 0.035), Vec3::new(x + 0.035, top - th, z + 0.035));
    }
    let zb = c.z + h.z - 0.06;
    let yb = (foot(c.x - h.x, zb).max(foot(c.x + h.x, zb)) + 0.18).max(0.12);
    m.of(Mat::Wood).cuboid(Vec3::new(c.x - h.x + 0.06, yb, zb - 0.025), Vec3::new(c.x + h.x - 0.06, yb + 0.06, zb + 0.025));
}

/// Навес над городским прилавком: четыре жерди из кругляка (передние ниже задних), по ним —
/// поперечины и продольные слеги, сверху — полотно с подзором; от передних углов — оттяжки к
/// колышкам в земле. Жерди стоят там же, где их коробки столкновений (`trade::STALL_POSTS`).
fn canopy(m: &mut StallParts, foot: &impl Fn(f32, f32) -> f32, seed: u32) {
    use crate::level::Mat;
    let posts = crate::trade::STALL_POSTS;
    let (zf, zb) = (posts[0].1, posts[2].1);
    let (hf, hb) = (crate::trade::STALL_POST_HEIGHT - 0.2, crate::trade::STALL_POST_HEIGHT + 0.12);
    let height = |z: f32| hf + (hb - hf) * (z - zf) / (zb - zf);
    for (k, (x, z)) in posts.into_iter().enumerate() {
        let y0 = foot(x, z) - 0.15;
        let top = height(z) + 0.06;
        // Кругляк сбегает к вершине; у каждой жерди своя толщина.
        let r = 0.05 + ((seed + k as u32 * 3) % 5) as f32 * 0.003;
        m.of(Mat::Timber).lathe(Vec3::new(x, y0, z), &[(0.0, 0.0), (r, 0.0), (r * 0.95, (top - y0) * 0.5), (r * 0.82, top - y0), (0.0, top - y0 + 0.01)], 9);
    }
    // Поперечины (по X) на вершинах жердей и продольные слеги (по Z) поверх них.
    for z in [zf, zb] {
        let y = height(z);
        m.of(Mat::Timber).beam_along(Vec3::new(posts[0].0 - 0.22, y, z), Vec3::new(posts[1].0 + 0.22, y, z), 0.045, 0.045, Vec3::Y);
    }
    let over = 0.35;
    let (za, zc) = (zf - over, zb + 0.2);
    for x in [posts[0].0, 0.0, posts[1].0] {
        m.of(Mat::Timber).beam_along(Vec3::new(x, height(za) + 0.075, za), Vec3::new(x, height(zc) + 0.075, zc), 0.03, 0.03, Vec3::Y);
    }
    // Полотно: лежит на слегах, между ними провисает, за крайними — свисает; с обеих сторон
    // (видно и снизу). Не ровная доска, а ткань.
    let (x0, x1) = (posts[0].0 - 0.3, posts[1].0 + 0.3);
    let rails = [posts[0].0, 0.0, posts[1].0];
    let sag = move |x: f32| -> f32 {
        if x < rails[0] {
            -0.1 * ((rails[0] - x) / 0.3)
        } else if x > rails[2] {
            -0.1 * ((x - rails[2]) / 0.3)
        } else {
            let (a, c) = if x < rails[1] { (rails[0], rails[1]) } else { (rails[1], rails[2]) };
            -0.06 * (std::f32::consts::PI * (x - a) / (c - a)).sin()
        }
    };
    let y = |z: f32| height(z) + 0.11;
    let (nx, nz) = (16usize, 6usize);
    let at = |i: usize, j: usize| {
        let x = x0 + (x1 - x0) * i as f32 / nx as f32;
        let z = za + (zc - za) * j as f32 / nz as f32;
        let ripple = 0.012 * ((z * 9.0 + x * 2.0 + seed as f32).sin());
        Vec3::new(x, y(z) + sag(x) + ripple, z)
    };
    let up = Vec3::new(0.0, 1.0, -(hb - hf) / (zb - zf));
    for i in 0..nx {
        for j in 0..nz {
            let c = [at(i, j), at(i + 1, j), at(i + 1, j + 1), at(i, j + 1)];
            m.of(Mat::Canvas).quad(c, up);
            m.of(Mat::Canvas).quad([c[1], c[0], c[3], c[2]], -up);
        }
    }
    let q = [at(0, 0), at(nx, 0), at(nx, nz), at(0, nz)];
    // Подзор спереди: полоса с «языками».
    let drop = Vec3::Y * -0.22;
    let n = 6;
    for k in 0..n {
        let (ia, ic) = (k * nx / n, (k + 1) * nx / n);
        let (a, c) = (at(ia, 0), at(ic, 0));
        let mid = (a + c) * 0.5 + drop * 1.3;
        m.of(Mat::Canvas).quad([a, c, c + drop, a + drop], Vec3::NEG_Z);
        m.of(Mat::Canvas).quad([c, a, a + drop, c + drop], Vec3::Z);
        m.of(Mat::Canvas).tri(a + drop, c + drop, mid, Vec3::NEG_Z);
        m.of(Mat::Canvas).tri(c + drop, a + drop, mid, Vec3::Z);
    }
    // Боковые края полотна свисают коротко.
    for (x, s) in [(x0, -1.0f32), (x1, 1.0)] {
        let (a, c) = if s < 0.0 { (q[0], q[3]) } else { (q[1], q[2]) };
        let _ = x;
        let d = Vec3::Y * -0.12;
        m.of(Mat::Canvas).quad([a, c, c + d, a + d], Vec3::X * s);
        m.of(Mat::Canvas).quad([c, a, a + d, c + d], -Vec3::X * s);
    }
    // Оттяжки от передних углов к колышкам.
    for (x, s) in [(posts[0].0, -1.0f32), (posts[1].0, 1.0)] {
        let t = Vec3::new(x, height(zf), zf);
        let pz = zf - 0.15;
        let peg = Vec3::new(x + s * 0.9, foot(x + s * 0.9, pz) + 0.12, pz);
        // Верёвка — Mat::Rope: у ткани сдвиг против мерцания раздувал тонкую оттяжку в жердь.
        m.of(Mat::Rope).beam(t, peg, 0.006, 0.006, Vec3::Y);
        m.of(Mat::Wood).beam(peg - Vec3::Y * 0.2, peg + Vec3::Y * 0.04, 0.018, 0.018, Vec3::X);
    }
}

/// Войлок, расстеленный на земле (за стенами): толстый ковёр с подвёрнутыми краями.
fn felt_spread(m: &mut StallParts, c: Vec3, h: Vec3, seed: u32) {
    use crate::level::Mat;
    let _ = seed;
    m.of(Mat::Rug).cuboid(c - Vec3::new(h.x, h.y, h.z), c + Vec3::new(h.x, h.y + 0.01, h.z));
    m.of(Mat::Felt).cuboid(c - Vec3::new(h.x + 0.06, h.y, h.z + 0.06), c + Vec3::new(h.x + 0.06, h.y - 0.004, h.z + 0.06));
}

#[allow(clippy::too_many_arguments)]
fn receive_trade(
    mut commands: Commands,
    mut client: ResMut<RenetClient>,
    mut state: ResMut<TradeState>,
    mut loot: ResMut<LootState>,
    time: Res<Time>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut surfaces: ResMut<Assets<crate::graphics::SurfaceMaterial>>,
    npcs: Query<Entity, With<MerchantNpc>>,
    mut work: ResMut<crate::work_client::MyWork>,
    level: Option<ResMut<crate::collision::LevelColliders>>,
) {
    let now = time.elapsed_secs();
    let mut level = level;
    while let Some(bytes) = client.receive_message(CH_TRADE) {
        let Some(msg) = decode::<TradeServerMessage>(&bytes) else {
            continue;
        };
        match msg {
            TradeServerMessage::Merchants(list) => {
                for e in &npcs {
                    commands.entity(e).despawn();
                }
                // Прилавки для физики своего предмета в руках.
                let statics = list.iter().flat_map(|i| crate::trade::stall_obbs(i.pos.into(), i.yaw, &i.stall)).collect();
                commands.insert_resource(crate::props_server::PropStatics(statics));
                // Те же коробки, что у сервера: сквозь прилавок и навес не пройти.
                if let Some(level) = level.as_mut() {
                    level.set_extra(list.iter().flat_map(|i| crate::trade::stall_solids(i.pos.into(), i.yaw, &i.stall)).collect());
                }
                for (i, info) in list.iter().enumerate() {
                    spawn_merchant(&mut commands, i, info, &mut meshes, &mut surfaces);
                }
                state.merchants = list;
            }
            TradeServerMessage::View(view) => {
                // Корзина живёт, пока открыт тот же торговец; исчезнувшие товары убираем.
                if state.view.as_ref().map(|v| v.id) != Some(view.id) {
                    state.basket_buy.clear();
                    state.basket_sell.clear();
                    state.said = None;
                }
                state
                    .basket_buy
                    .retain(|(uid, _)| view.shelf.iter().any(|s| s.item.uid == *uid));
                state.basket_sell.retain(|(uid, _)| {
                    view.bids.iter().any(|b| b.uid == *uid && b.price.is_some())
                });
                if loot.ui_open {
                    loot.ui_open = false;
                    loot.rev += 1;
                }
                state.view = Some(view);
                state.view_at = now;
                state.rev += 1;
            }
            TradeServerMessage::Closed => {
                state.view = None;
                state.rev += 1;
            }
            TradeServerMessage::Standing { rep, fine } => {
                if fine > state.fine {
                    loot.notify(
                        format!("Вы в розыске: штраф {}", crate::economy::format_money(fine)),
                        now,
                    );
                }
                state.rep = Some(rep);
                state.fine = fine;
                state.rev += 1;
            }
            TradeServerMessage::LessonStarted {
                title,
                secs,
                done,
                drill,
                skill,
            } => {
                work.begin(drill, skill, crate::work_client::Via::Trade, &title, done);
                state.lesson = Some((title, now, secs));
                // Урок идёт в мире: окно закрываем, чтобы можно было смотреть на мастера.
                if state.view.take().is_some() {
                    send(&mut client, &TradeClientMessage::Close);
                }
                state.rev += 1;
            }
            TradeServerMessage::LessonProgress(p) => work.progress = p,
            TradeServerMessage::LessonFinished { ok } => {
                work.end(crate::work_client::Via::Trade);
                // Почему кончился (отложен, ушли) — скажет сервер.
                let _ = ok;
                state.lesson = None;
            }
            TradeServerMessage::Say(text) => {
                loot.notify(text.clone(), now);
                state.said = Some(text);
                // Сделка прошла — корзину очищаем (сервер пришлёт новое окно следом).
                state.basket_buy.clear();
                state.basket_sell.clear();
                state.rev += 1;
            }
            TradeServerMessage::P2pInvite { from } => {
                state.invite = Some((from, now));
            }
            TradeServerMessage::P2p(p) => {
                if loot.ui_open {
                    loot.ui_open = false;
                    loot.rev += 1;
                }
                state.p2p = Some(p);
                state.rev += 1;
            }
            TradeServerMessage::P2pClosed { reason } => {
                state.p2p = None;
                loot.notify(reason, now);
                state.rev += 1;
            }
        }
    }
}

fn close_windows(state: &mut TradeState, client: &mut RenetClient) {
    if state.view.take().is_some() {
        send(client, &TradeClientMessage::Close);
    }
    if state.p2p.is_some() {
        send(client, &TradeClientMessage::P2pCancel);
    }
    state.rep_open = false;
    state.rev += 1;
}

#[allow(clippy::too_many_arguments)]
fn trade_keys(
    keys: Res<ButtonInput<KeyCode>>,
    mut client: ResMut<RenetClient>,
    mut state: ResMut<TradeState>,
    loot: Res<LootState>,
    time: Res<Time>,
    mut cursor: Single<&mut CursorOptions, With<PrimaryWindow>>,
) {
    let now = time.elapsed_secs();
    // Открылся инвентарь — окна торговли убираем.
    if loot.ui_open && state.window_open() {
        close_windows(&mut state, &mut client);
        return;
    }
    if state.window_open() {
        let close = keys.just_pressed(KeyCode::Escape)
            || (state.view.is_some() && keys.just_pressed(KeyCode::KeyE))
            || (state.rep_open && keys.just_pressed(KeyCode::KeyJ));
        if close {
            close_windows(&mut state, &mut client);
            if !keys.just_pressed(KeyCode::Escape) {
                cursor.grab_mode = CursorGrabMode::Locked;
                cursor.visible = false;
            }
        }
        return;
    }
    if loot.ui_open {
        return;
    }
    if keys.just_pressed(KeyCode::KeyJ) {
        state.rep_open = true;
        state.rev += 1;
    }
    // Говорить с торговцем можно, если не смотрим на тело или вещь (их «E» важнее).
    if keys.just_pressed(KeyCode::KeyE)
        && loot.target.is_none()
        && let Some(Aim::Merchant(id)) = state.aim
    {
        send(&mut client, &TradeClientMessage::Open { merchant: id });
    }
    if keys.just_pressed(KeyCode::KeyT)
        && let Some(Aim::Player(id)) = state.aim
    {
        send(&mut client, &TradeClientMessage::P2pRequest { target: id });
    }
    if let Some((from, at)) = state.invite {
        if now - at > 30.0 {
            state.invite = None;
        } else if keys.just_pressed(KeyCode::KeyY) || keys.just_pressed(KeyCode::KeyN) {
            send(
                &mut client,
                &TradeClientMessage::P2pRespond {
                    from,
                    accept: keys.just_pressed(KeyCode::KeyY),
                },
            );
            state.invite = None;
        }
    }
    if keys.just_pressed(KeyCode::KeyX) && state.lesson.is_some() {
        send(&mut client, &TradeClientMessage::StopLesson);
    }
}

/// Пока открыто окно торговли, мышь свободна.
fn free_cursor_while_trading(
    state: Res<TradeState>,
    mut cursor: Single<&mut CursorOptions, With<PrimaryWindow>>,
) {
    if state.window_open() && (cursor.grab_mode != CursorGrabMode::None || !cursor.visible) {
        cursor.grab_mode = CursorGrabMode::None;
        cursor.visible = true;
    }
}

/// На кого смотрит игрок: торговец (до TALK_RANGE) или другой игрок (до P2P_RANGE).
fn aim_merchants(
    mut state: ResMut<TradeState>,
    loot: Res<LootState>,
    camera: Query<&GlobalTransform, With<PlayerCamera>>,
    npcs: Query<(&MerchantNpc, &GlobalTransform), Without<crate::civil_client::Fallen>>,
    players: Query<(&RemoteActor, &GlobalTransform)>,
    clock: Option<Res<crate::world_clock::WorldClock>>,
) {
    let hour = clock.map_or(12.0, |c| c.hour());
    let aim = (|| {
        if loot.ui_open || state.window_open() {
            return None;
        }
        let cam = camera.single().ok()?;
        let origin = cam.translation();
        let dir = cam.forward().as_vec3();
        let mut best: Option<(f32, Aim)> = None;
        let mut test = |center: Vec3, radius: f32, range: f32, aim: Aim| {
            let to = center - origin;
            let along = to.dot(dir);
            if along < 0.0 || along > range + 0.6 {
                return;
            }
            if (to - dir * along).length() <= radius && best.is_none_or(|(d, _)| along < d) {
                best = Some((along, aim));
            }
        };
        for (npc, t) in npcs.iter().filter(|(n, _)| n.at_work(hour)) {
            test(
                t.translation() + Vec3::Y * 1.1,
                0.55,
                TALK_RANGE,
                Aim::Merchant(npc.id),
            );
        }
        for (actor, t) in &players {
            if actor.kind == ActorKind::Player {
                test(
                    t.translation() + Vec3::Y * 1.1,
                    0.5,
                    P2P_RANGE,
                    Aim::Player(actor.id),
                );
            }
        }
        best.map(|(_, a)| a)
    })();
    if state.aim != aim {
        state.aim = aim;
    }
}

/// Торговцы дышат, переминаются и время от времени поправляют товар.
/// Как и жителей (`life_client`), не рисуем тех, кто вне кадра или далеко (прилавок
/// остаётся), а позу дальних считаем реже.
#[allow(clippy::type_complexity)]
fn idle_merchants(
    time: Res<Time>,
    camera: Query<(&Camera, &GlobalTransform, &Projection), With<Camera3d>>,
    npcs: Query<(&MerchantNpc, &GlobalTransform, &Children, Has<crate::civil_client::Fallen>)>,
    mut poses: Query<(&mut RigPose, &mut Visibility)>,
    mood: Option<Res<crate::daylight::CurrentMood>>,
    clock: Option<Res<crate::world_clock::WorldClock>>,
    mut frame: Local<u32>,
) {
    use crate::life_client::{ALWAYS_NEAR, BODY_REACH, ViewCone, shadow_light};
    /// Дальше этого торговца не рисуем (жителей — дальше 60 м).
    const MERCHANT_VIEW: f32 = 90.0;
    /// Продавцы лавок стоят в комнатах, как жители: дальше 60 м их не видно.
    const SHOP_VIEW: f32 = 60.0;
    let hour = clock.map_or(12.0, |c| c.hour());
    *frame = frame.wrapping_add(1);
    let t = time.elapsed_secs();
    let view = camera
        .iter()
        .find(|(c, _, _)| c.is_active)
        .map(|(_, t, p)| ViewCone::new(t, p, shadow_light(mood.as_deref())));
    for (k, (npc, at, children, fallen)) in npcs.iter().enumerate() {
        let pos = at.translation();
        let dist = view.map_or(0.0, |v| v.eye.distance(pos));
        // Убитого торговца прячет `civil_client` — не показываем его снова.
        let view_max = if npc.hours.is_some() { SHOP_VIEW } else { MERCHANT_VIEW };
        // Ночью лавочник дома: лавка заперта.
        let seen = !fallen
            && npc.at_work(hour)
            && dist <= view_max
            && view.is_none_or(|v| dist < ALWAYS_NEAR || v.sees_person(pos, dist, BODY_REACH));
        let every = if dist < 22.0 {
            1
        } else if dist < 38.0 {
            2
        } else {
            4
        };
        let pose_now = (*frame + k as u32).is_multiple_of(every);
        for child in children.iter() {
            let Ok((mut pose, mut vis)) = poses.get_mut(child) else {
                continue;
            };
            let was_hidden = *vis == Visibility::Hidden;
            vis.set_if_neq(if seen { Visibility::Inherited } else { Visibility::Hidden });
            if !seen || !(pose_now || was_hidden) {
                continue;
            }
            let solved = crate::rig::solve_pose(&crate::life_client::merchant_pose(t, npc.phase));
            *pose = solved.pose;
        }
    }
}

// ---------------------------------------------------------------------------
// Подсказки на экране: «[E] Торговать», приглашение к обмену, полоска урока
// ---------------------------------------------------------------------------

#[derive(Component)]
struct TradePrompt;

#[derive(Component)]
struct LessonBar;

#[derive(Component)]
struct LessonFill;

#[derive(Component)]
struct LessonText;

fn setup_trade_hud(mut commands: Commands, fonts: Res<UiFonts>) {
    commands
        .spawn(Node {
            position_type: PositionType::Absolute,
            width: percent(100),
            top: percent(60),
            justify_content: JustifyContent::Center,
            ..default()
        })
        .with_children(|p| {
            crate::ui_theme::theme().plaque(p).with_children(|p| {
                p.spawn((
                    TradePrompt,
                    Text::new(""),
                    TextFont {
                        font: fonts.bold.clone().into(),
                        font_size: bevy::text::FontSize::Px(19.0),
                        ..default()
                    },
                    TextColor(Color::srgb(0.95, 0.88, 0.7)),
                    TextLayout::justify(Justify::Center),
                    TextShadow::default(),
                    crate::ui_theme::Plaque,
                ));
            });
        });
    commands
        .spawn((
            LessonBar,
            Node {
                position_type: PositionType::Absolute,
                width: percent(100),
                bottom: px(140),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                row_gap: px(4),
                display: Display::None,
                ..default()
            },
        ))
        .with_children(|p| {
            p.spawn((
                LessonText,
                Text::new(""),
                TextFont {
                    font: fonts.bold.clone().into(),
                    font_size: bevy::text::FontSize::Px(16.0),
                    ..default()
                },
                TextColor(Color::srgb(0.95, 0.9, 0.8)),
                TextShadow::default(),
            ));
            p.spawn((
                Node {
                    width: px(320),
                    height: px(16),
                    padding: UiRect::axes(px(5), px(4)),
                    ..default()
                },
                crate::ui_theme::theme().bar_frame(),
            ))
            .with_children(|b| {
                b.spawn((
                    LessonFill,
                    Node {
                        width: percent(0),
                        height: percent(100),
                        ..default()
                    },
                    BackgroundColor(Color::srgb(0.85, 0.7, 0.35)),
                ));
            });
        });
}

#[allow(clippy::type_complexity)]
fn update_trade_hud(
    time: Res<Time>,
    state: Res<TradeState>,
    loot: Res<LootState>,
    party: Option<Res<crate::map::Party>>,
    mut prompt: Single<&mut Text, (With<TradePrompt>, Without<LessonText>)>,
    mut bar: Single<&mut Node, (With<LessonBar>, Without<LessonFill>)>,
    mut fill: Single<&mut Node, (With<LessonFill>, Without<LessonBar>)>,
    mut lesson_text: Single<&mut Text, (With<LessonText>, Without<TradePrompt>)>,
    work: Res<crate::work_client::MyWork>,
) {
    let now = time.elapsed_secs();
    let mut lines = Vec::new();
    if loot.target.is_none() && !loot.ui_open && !state.window_open() {
        match state.aim {
            Some(Aim::Merchant(id)) => {
                if let Some(m) = state.merchant(id) {
                    lines.push(format!("[E] Говорить: {} — {}", m.name, m.title));
                    let standing = state
                        .rep
                        .as_ref()
                        .map(|r| r.standing(m.faction).name())
                        .unwrap_or("");
                    lines.push(format!("{} · {}", m.faction.name(), standing));
                }
            }
            Some(Aim::Player(id)) => lines.push(format!("[T] Предложить обмен: {}", crate::trade_ui::partner_name(party.as_deref(), id))),
            None => {}
        }
    }
    if let Some((from, at)) = state.invite
        && now - at <= 30.0
    {
        lines.push(format!(
            "{} предлагает обмен: [Y] согласиться, [N] отказать",
            crate::trade_ui::partner_name(party.as_deref(), from)
        ));
    }
    if state.fine > 0 && !state.window_open() {
        lines.push(format!(
            "В розыске: штраф {} (уплатить казначею гарнизона)",
            crate::economy::format_money(state.fine)
        ));
    }
    let line = lines.join("\n");
    if prompt.0 != line {
        prompt.0 = line;
    }
    match &state.lesson {
        Some((title, start, secs)) => {
            let k = if work.busy() && work.via == crate::work_client::Via::Trade {
                work.progress
            } else {
                ((now - start) / secs.max(0.1)).clamp(0.0, 1.0)
            };
            bar.display = Display::Flex;
            fill.width = percent(k * 100.0);
            let t = format!("{title}… не отходите от мастера · X — отложить (прогресс сохранится)");
            if lesson_text.0 != t {
                lesson_text.0 = t;
            }
        }
        None => bar.display = Display::None,
    }
}

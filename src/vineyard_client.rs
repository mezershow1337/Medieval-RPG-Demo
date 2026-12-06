//! Клиент виноградника клера: что меняется по времени года и кто там работает.
//!
//! Год — неделями поселений (`towns`: неделя 0 — 1 сентября), день — часами мира. Всё
//! считается из недели и часа, одинаково у всех игроков, без сети.
//!
//! - Грозди: зелёные с июля, спелые с середины августа; в сбор (сентябрь — октябрь) ряды
//!   обирают по очереди, и на обобранных лозах гроздей нет.
//! - Листва: летом зелёная, в октябре желтеет, в ноябре опадает, до конца апреля лозы голые.
//! - Сбор: резчики идут вдоль рядов с ножами-серпиками, носильщики носят корзины к
//!   давильне, двое топчут виноград в тарапане, третий жмёт выжимки прессом, приказчик
//!   ходит между участками; в августе — октябре ночью виноградник сторожат с факелом.
//! - После сбора: доглядывают пифосы с молодым вином; в ноябре окучивают лозы на зиму
//!   (присыпают штамб землёй); зимой чинят ограды сухой кладки и тешут колья; в феврале —
//!   марте отгребают землю, обрезают лозы и вяжут обрезки в вязанки; весной и летом мотыжат
//!   полосы и подвязывают побеги к кольям.

use crate::graphics::{SurfaceMaterial, surface_material};
use crate::level::vineyard::{self, VineRow, Winery};
use crate::level::{Mat, MeshBuilder};
use crate::rig::{NeedsRig, PoseInput, RigPose};
use crate::vegetation::{FoliageMaterial, VineFruit, VineFruitMaterials, VineLeafMaterial};
use crate::world_clock::WorldClock;
use bevy::light::NotShadowCaster;
use bevy::prelude::*;
use std::collections::HashMap;
use std::f32::consts::{PI, TAU};

pub struct VineyardClientPlugin;

impl Plugin for VineyardClientPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(VineSeason::default())
            .add_systems(Startup, setup_vine_assets)
            .add_systems(Startup, spawn_workers.after(setup_vine_assets))
            .add_systems(Update, (resolve_vine_tools, advance_season, update_fruit, update_leaves, update_props, drive_workers, update_worker_props).chain());
    }
}

// ---------------------------------------------------------------------------
// Календарь виноградаря
// ---------------------------------------------------------------------------

/// Неделя года (0..52, с долями): 0 — 1 сентября.
#[derive(Resource, Default)]
pub struct VineSeason {
    pub yw: f32,
    seen_week: Option<u32>,
    since: f32,
}

/// Сбор: со второй недели сентября до третьей недели октября.
pub const HARVEST: (f32, f32) = (1.0, 7.5);
/// Зелёные грозди (после цветения и завязи) — с начала июля.
pub const BERRY_SET: f32 = 43.3;
/// Ягоды окрашиваются и наливаются — с середины августа.
pub const VERAISON: f32 = 49.0;

fn in_range(yw: f32, (a, b): (f32, f32)) -> bool {
    yw >= a && yw < b
}

/// Доля пройденного отрезка (0 до начала, 1 после конца).
fn progress(yw: f32, (a, b): (f32, f32)) -> f32 {
    ((yw - a) / (b - a)).clamp(0.0, 1.0)
}

/// Чем заняты на винограднике в эту неделю.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Regime {
    /// Сбор и давление.
    Harvest,
    /// Молодое вино бродит в пифосах: доглядывают, моют корзины, допрессовывают выжимки.
    Cellar,
    /// Окучивание лоз на зиму.
    Cover,
    /// Зима: починка оград, заготовка кольев.
    Walls,
    /// Отгребают землю, обрезают лозы.
    Prune,
    /// Мотыжат полосы, подвязывают побеги.
    Tend,
    /// Ягоды наливаются: мотыжат, готовят корзины, сторожат от птиц и воров.
    Ripen,
}

pub const CELLAR: (f32, f32) = (7.5, 9.5);
pub const COVER: (f32, f32) = (9.5, 12.5);
pub const WALLS: (f32, f32) = (12.5, 21.0);
pub const UNCOVER: (f32, f32) = (21.0, 24.5);
pub const PRUNE: (f32, f32) = (22.0, 28.0);
pub const HOE: (f32, f32) = (28.0, 49.0);
pub const TIE: (f32, f32) = (33.0, 45.0);

pub fn regime(yw: f32) -> Regime {
    let yw = yw.rem_euclid(52.0);
    if in_range(yw, HARVEST) {
        Regime::Harvest
    } else if in_range(yw, CELLAR) {
        Regime::Cellar
    } else if in_range(yw, COVER) {
        Regime::Cover
    } else if in_range(yw, WALLS) {
        Regime::Walls
    } else if in_range(yw, (UNCOVER.0, PRUNE.1)) {
        Regime::Prune
    } else if in_range(yw, HOE) {
        Regime::Tend
    } else {
        Regime::Ripen
    }
}

/// Время мира (секунды от начала), а на снимках — замороженное время снимка.
fn game_now(clock: &WorldClock) -> f64 {
    crate::graphics::frozen_time().unwrap_or(clock.game)
}

fn advance_season(time: Res<Time>, clock: Res<WorldClock>, towns: Option<Res<crate::towns_client::TownUi>>, mut s: ResMut<VineSeason>) {
    // Для снимков: `MRPG_VINE_WEEK=3.2` — неделя года стоит на месте; `MRPG_VINE_WEEK=day+0.5` —
    // неделя = номер суток мира + 0,5 (в обходе `имя@часы` так снимают разные времена года).
    if let Ok(v) = std::env::var("MRPG_VINE_WEEK") {
        if let Some(add) = v.strip_prefix("day").map(|a| a.trim_start_matches('+').parse::<f32>().unwrap_or(0.0)) {
            s.yw = ((game_now(&clock) / 86_400.0).floor() as f32 + add).rem_euclid(52.0);
            return;
        }
        if let Ok(w) = v.parse::<f32>() {
            s.yw = w.rem_euclid(52.0);
            return;
        }
    }
    let week = towns.map_or(0, |t| t.week);
    if s.seen_week != Some(week) {
        s.seen_week = Some(week);
        s.since = 0.0;
    }
    s.since += time.delta_secs();
    let frac = (s.since / crate::towns::DEFAULT_WEEK_SECS as f32).min(0.999);
    s.yw = ((week % crate::towns::WEEKS_PER_YEAR) as f32 + frac).rem_euclid(52.0);
}

// ---------------------------------------------------------------------------
// Работа рядами: кто на каком ряду и докуда дошёл
// ---------------------------------------------------------------------------

/// Ряды обходят «полосой» по `crew` рядов сразу: каждый работник на своём ряду идёт от
/// поворотной полосы вглубь. `p` — доля всей работы. Возвращает (ранг ряда, сколько лоз
/// ряда пройдено, дробно) для работника `j` или `None`, если ему ряда не досталось.
pub fn band_spot(p: f32, rows: usize, crew: usize, j: usize) -> Option<(usize, f32)> {
    let bands = rows.div_ceil(crew);
    let q = (p * bands as f32).min(bands as f32 - 1e-4);
    let band = q.floor() as usize;
    let rank = band * crew + j;
    (rank < rows).then_some((rank, (q.fract() - lag(j)).max(0.0)))
}

/// Работники полосы идут не в ногу: кто-то отстаёт на пару лоз.
fn lag(j: usize) -> f32 {
    (j as f32 * 0.618).fract() * 0.07
}

/// Пройдена ли уже лоза `k` ряда `rank` при доле работы `p`.
pub fn band_done(p: f32, rows: usize, crew: usize, rank: usize, k: usize, n: usize) -> bool {
    if p >= 1.0 {
        return true;
    }
    let bands = rows.div_ceil(crew);
    let q = p * bands as f32;
    let band = q.floor() as usize;
    let my = rank / crew;
    my < band || (my == band && ((k + 1) as f32) <= (q.fract() - lag(rank % crew)).max(0.0) * n as f32)
}

/// Бригада резчиков в сбор.
pub const PICKERS: usize = 8;

/// Какие грозди висят на лозе: `None` — нет гроздей, `Some(false)` — зелёные, `Some(true)` — спелые.
pub fn fruit_on(yw: f32, tag: &VineFruit, rows: usize) -> Option<bool> {
    let yw = yw.rem_euclid(52.0);
    if yw >= BERRY_SET && yw < VERAISON {
        return Some(false);
    }
    if yw >= VERAISON || yw < HARVEST.0 {
        return Some(true);
    }
    if yw >= HARVEST.1 {
        return None;
    }
    let p = progress(yw, HARVEST);
    // Лозы во дворах и садах вне клера обирают к концу сбора.
    if tag.rank == 255 {
        return (p < 0.9).then_some(true);
    }
    (!band_done(p, rows, PICKERS, tag.rank as usize, tag.k as usize, tag.n.max(1) as usize)).then_some(true)
}

fn update_fruit(
    time: Res<Time>,
    season: Res<VineSeason>,
    mats: Option<Res<VineFruitMaterials>>,
    rows: Res<VineRows>,
    mut fruit: Query<(&VineFruit, &mut Visibility, &mut MeshMaterial3d<FoliageMaterial>)>,
    mut next: Local<f32>,
) {
    let Some(mats) = mats else { return };
    let now = time.elapsed_secs();
    if now < *next {
        return;
    }
    *next = now + 0.5;
    let n = rows.0.len();
    for (tag, mut vis, mut mat) in &mut fruit {
        let state = fruit_on(season.yw, tag, n);
        vis.set_if_neq(if state.is_some() { Visibility::Inherited } else { Visibility::Hidden });
        let want = match state {
            Some(false) => &mats.unripe,
            _ if tag.white => &mats.white,
            _ => &mats.red,
        };
        if mat.0 != *want {
            mat.0 = want.clone();
        }
    }
}

/// Листва по неделе: (множитель цвета к летнему, непрозрачность). Ниже порога маски (0,45)
/// листья не рисуются.
pub fn leaf_look(yw: f32) -> (Vec3, f32) {
    let yw = yw.rem_euclid(52.0);
    // Множители в линейном цвете поверх зелёного атласа: красный канал зелёного листа
    // слабый, и чтобы лист стал золотисто-жёлтым, его надо поднять в разы.
    let gold = Vec3::new(5.0, 1.35, 0.55);
    let spring = Vec3::new(1.7, 1.25, 0.7);
    if yw < 4.0 {
        (Vec3::ONE, 1.0)
    } else if yw < 9.0 {
        // Октябрь: лист желтеет (у старых лоз — с бурыми краями).
        (Vec3::ONE.lerp(gold, (yw - 4.0) / 5.0), 1.0)
    } else if yw < 11.5 {
        // Ноябрь: листопад.
        (gold, 1.0 - (yw - 9.0) / 2.5 * 0.7)
    } else if yw < 33.0 {
        (gold, 0.0)
    } else if yw < 36.0 {
        // Конец апреля — май: молодой светлый лист.
        (spring, 1.0)
    } else if yw < 40.0 {
        (spring.lerp(Vec3::ONE, (yw - 36.0) / 4.0), 1.0)
    } else {
        (Vec3::ONE, 1.0)
    }
}

fn update_leaves(season: Res<VineSeason>, leaf: Option<Res<VineLeafMaterial>>, mut foliage: ResMut<Assets<FoliageMaterial>>, mut shown: Local<Option<(Vec3, f32)>>) {
    let Some(leaf) = leaf else { return };
    let (k, a) = leaf_look(season.yw);
    // Квантуем: правка материала заставляет заново готовить все лозы к отрисовке.
    let key = ((k * 25.0).round() / 25.0, (a * 25.0).round() / 25.0);
    if *shown == Some(key) {
        return;
    }
    *shown = Some(key);
    let Some(mut m) = foliage.get_mut(&leaf.handle) else { return };
    let s = leaf.summer.to_linear();
    m.base.base_color = Color::linear_rgba(s.red * key.0.x, s.green * key.0.y, s.blue * key.0.z, key.1);
}

// ---------------------------------------------------------------------------
// Сезонные вещи: виноград в тарапане, сусло в чане, выжимки, корзины, вязанки, окучки
// ---------------------------------------------------------------------------

#[derive(Resource)]
struct VineRows(Vec<VineRow>);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Tool {
    /// Корзина с виноградом на плече / у ног.
    Basket,
    /// Пустая корзина.
    Empty,
    /// Нож-серпик (falx vinitoria): срезать гроздь, обрезать лозу.
    Knife,
    /// Двузубая мотыга (дикелла).
    Hoe,
    /// Заступ.
    Spade,
    /// Камень для ограды.
    Stone,
    /// Вязанка обрезков лозы.
    Bundle,
    /// Тесло — тесать колья.
    Adze,
    /// Шест: мешать сусло в пифосе.
    Pole,
    /// Чаша (обед).
    Cup,
    /// Мочало (лыко): подвязывать побеги.
    Bast,
    /// Факел сторожа (общая модель и огонь — `torch::spawn_hand_torch`).
    Torch,
}

/// Модели инструмента, корзин, вязанок и камней (Blender: tools/vegetation/blender_vine_tools.py).
pub const TOOLS_PATH: &str = "models/vineyard/vine_tools.glb";

/// Материалы мешей `vine_tools.glb` (имя меша — `<вещь>.<материал>`): фото-текстура слоя
/// поверхностей (развёртка в Blender — в метрах её тайла), линейный множитель цвета (фото
/// приводится к цвету вещи; цвет вершин модели — затенение и пятна), шероховатость, металл.
const TOOL_MATS: &[(&str, Option<&str>, [f32; 3], f32, f32)] = &[
    // Рукояти: светлое, залощенное руками дерево (фото — тёмный красноватый брус).
    ("wood", Some("surface/beam"), [1.9, 2.3, 2.2], 0.72, 0.0),
    ("iron", Some("surface/iron"), [0.42, 0.4, 0.38], 0.5, 0.85),
    ("wicker", Some("surface/wicker"), [1.2, 1.08, 0.86], 0.85, 0.0),
    ("bark", Some("vegetation/bark"), [0.82, 0.7, 0.6], 0.85, 0.0),
    // Глина с красным ангобом: фото керамики в полосах похоже на дерево — гладкий цвет, пятна — в цвете вершин.
    ("clay", None, [0.36, 0.12, 0.055], 0.62, 0.0),
    ("stone", Some("surface/rock"), [1.08, 1.02, 0.92], 0.9, 0.0),
    // Лыко: волокнистое, соломенно-серое (фото бруса сильно высветлено; рыжину гасит оттенок).
    ("bast", Some("surface/beam"), [2.6, 4.2, 3.6], 0.8, 0.0),
    ("wine", None, [0.06, 0.008, 0.016], 0.12, 0.0),
];

/// Вещь из `vine_tools.glb` для инструмента в руке.
fn tool_model(t: Tool) -> (&'static str, Transform) {
    match t {
        Tool::Basket | Tool::Empty => ("basket", Transform::IDENTITY),
        Tool::Knife => ("knife", Transform::IDENTITY),
        Tool::Hoe => ("hoe", Transform::IDENTITY),
        Tool::Spade => ("spade", Transform::IDENTITY),
        // Камень несут перед собой двумя руками: середина камня — ниже и впереди хвата.
        Tool::Stone => ("stone0", Transform::from_xyz(0.0, -0.1, -0.05)),
        Tool::Bundle => ("bundle", Transform::IDENTITY),
        Tool::Adze => ("adze", Transform::IDENTITY),
        Tool::Pole => ("pole", Transform::IDENTITY),
        Tool::Cup => ("cup", Transform::IDENTITY),
        Tool::Bast => ("bast", Transform::IDENTITY),
        // Факел — общая модель предмета (`torch::spawn_hand_torch`).
        Tool::Torch => ("", Transform::IDENTITY),
    }
}

/// Корзина: от хвата (верх дужки) до дна.
const BASKET_DROP: f32 = 0.5;
/// Корзина: от хвата до края (ягоды насыпаны чуть ниже края, горкой над ним).
const BASKET_RIM: f32 = 0.16;

#[derive(Resource)]
struct VineToolModel {
    gltf: Handle<bevy::gltf::Gltf>,
    mats: HashMap<&'static str, Handle<StandardMaterial>>,
    done: bool,
}

#[derive(Resource)]
struct VineAssets {
    /// Части инструмента (меш, материал, сдвиг); пусто, пока `vine_tools.glb` грузится.
    tools: HashMap<Tool, Vec<(Handle<Mesh>, Handle<StandardMaterial>, Transform)>>,
    /// Ягоды на корзине — материалом гроздей.
    berries: Handle<Mesh>,
}

/// Что показывать по неделе.
#[derive(Component, Clone, Copy)]
enum SeasonProp {
    /// Груда винограда в тарапане (уровень — от хода сбора).
    Heap,
    /// Сусло в приёмном чане.
    Must,
    /// «Пирог» выжимок под прессом.
    Cake,
    /// Корзины с виноградом на поворотной полосе (ряд в работе).
    RowBaskets(usize),
    /// Вязанки обрезков на поворотной полосе участков.
    Bundles,
    /// Окучки у лоз ряда.
    Mounds(usize),
    /// Камни для починки ограды.
    Stones,
}

/// Лозы, присыпанные землёй (ряд `rank`).
pub fn row_covered(yw: f32, rows: usize, rank: usize) -> bool {
    let yw = yw.rem_euclid(52.0);
    let crew = 6;
    if in_range(yw, COVER) {
        return band_done(progress(yw, COVER), rows, crew, rank, 0, 1);
    }
    if yw >= COVER.1 && yw < UNCOVER.0 {
        return true;
    }
    if in_range(yw, UNCOVER) {
        return !band_done(progress(yw, UNCOVER), rows, 3, rank, 0, 1);
    }
    false
}

fn setup_vine_assets(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut surfaces: ResMut<Assets<SurfaceMaterial>>,
    mut standard: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
    server: Res<AssetServer>,
) {
    let mut surf = |m: Mat, tint: Option<(Color, f32)>| {
        let mut s = surface_material(m);
        if let Some((c, k)) = tint {
            s.base.base_color = c;
            s.extension.photo_mean.w = k;
        }
        surfaces.add(s)
    };
    let earth = surf(Mat::Earth, Some((Color::srgb(0.33, 0.25, 0.17), 0.9)));
    let mut m = |mesh: Mesh| meshes.add(mesh);
    // Инструмент, корзины, вязанки и камни — модели из Blender (tools/vegetation/blender_vine_tools.py):
    // меши разбираем, когда .glb загрузится (`resolve_vine_tools`).
    let tex = |images: &mut Assets<Image>, name: &str, srgb: bool| crate::vegetation::load_image(images, &format!("textures/{name}"), srgb, false);
    let mut tool_mats = HashMap::new();
    // (материал, фото, оттенок, шероховатость, металл)
    for (key, photo, tint, rough, metal) in TOOL_MATS {
        let (albedo, normal) = match photo {
            Some(ph) => {
                // Рукояти и лыко гладкие, залощенные: поры фото бруса вблизи выглядели губкой —
                // контраст фото вдвое ниже, без рельефа (правка до сжатия текстуры).
                if matches!(*key, "wood" | "bast") {
                    let soft: &dyn Fn(&mut Image) = &|img| soften(img, 0.5);
                    (Some(crate::vegetation::load_image_with(&mut images, &format!("textures/{ph}_albedo.jpg"), true, false, Some(("soften0.5", soft)))), None)
                } else {
                    (Some(tex(&mut images, &format!("{ph}_albedo.jpg"), true)), Some(tex(&mut images, &format!("{ph}_nrm.jpg"), false)))
                }
            }
            None => (None, None),
        };
        let mat = standard.add(StandardMaterial {
            base_color: Color::linear_rgb(tint[0], tint[1], tint[2]),
            base_color_texture: albedo,
            normal_map_texture: normal,
            perceptual_roughness: *rough,
            metallic: *metal,
            reflectance: if *key == "wine" { 0.5 } else { 0.35 },
            ..default()
        });
        tool_mats.insert(*key, mat);
    }
    let gltf = server.load(TOOLS_PATH);
    crate::loading::track(&gltf);
    commands.insert_resource(VineToolModel { gltf, mats: tool_mats, done: false });
    let tools = HashMap::new();

    // Ягоды — горка на корзине; та же форма — груды в тарапане (меш с ветром: шейдер листвы).
    let berries = m(with_wind(berry_heap(0.2, 0.09, 140, 11)));
    let assets = VineAssets { tools, berries };

    // Сезонные вещи давильни.
    let w = vineyard::winery();
    let rows = vineyard::rows();
    let tr = w.tread;
    let heap_mesh = m(with_wind(berry_heap((tr.w() * 0.5 - 0.3).min(tr.d() * 0.5 - 0.3), 0.45, 1600, 23)));
    let must_mat = standard.add(StandardMaterial { base_color: Color::srgb(0.16, 0.04, 0.07), perceptual_roughness: 0.12, reflectance: 0.5, ..default() });
    let pomace = surf(Mat::Earth, Some((Color::srgb(0.2, 0.08, 0.08), 1.0)));
    commands.insert_resource(PropMats { red: None });
    let center = Vec3::new(tr.cx(), w.tread_y + 0.02, tr.cz());
    commands.spawn((SeasonProp::Heap, PendingFruitMat, Mesh3d(heap_mesh), Transform::from_translation(center).with_scale(Vec3::new(1.0, 0.0, 1.0)), Visibility::Hidden));
    let must = m(Cuboid::new(w.vat_half * 2.0, 0.01, w.vat_half * 2.0).into());
    commands.spawn((SeasonProp::Must, Mesh3d(must), MeshMaterial3d(must_mat), Transform::from_translation(w.vat + Vec3::Y * 0.02), Visibility::Hidden, NotShadowCaster));
    let mut cake = MeshBuilder::default();
    cake.lathe(Vec3::ZERO, &[(0.0, 0.0), (0.72, 0.0), (0.74, 0.08), (0.7, 0.3), (0.6, 0.34), (0.0, 0.34)], 18);
    commands.spawn((SeasonProp::Cake, Mesh3d(m(cake.build())), MeshMaterial3d(pomace), Transform::from_translation(w.press_bed), Visibility::Hidden));
    // Горки винограда в корзинах у рядов в работе (сами корзины — из модели, `resolve_vine_tools`).
    for r in &rows {
        for p in row_basket_spots(r) {
            let y = p.y + BASKET_DROP - BASKET_RIM - 0.04;
            commands.spawn((SeasonProp::RowBaskets(r.rank), PendingFruitMat, Mesh3d(assets.berries.clone()), Transform::from_xyz(p.x, y, p.z), Visibility::Hidden, NotShadowCaster));
        }
    }
    // Окучки: холмик земли вокруг каждого штамба ряда.
    for r in &rows {
        let mut mb = MeshBuilder::default();
        for k in 0..r.n {
            let x = r.vine_x(k);
            let y = crate::level::mesh_y(x, r.z);
            mb.lathe(Vec3::new(x, y - 0.03, r.z), &[(0.0, 0.0), (0.42, 0.0), (0.3, 0.1), (0.15, 0.2), (0.05, 0.24), (0.0, 0.24)], 9);
        }
        commands.spawn((SeasonProp::Mounds(r.rank), Mesh3d(m(mb.build())), MeshMaterial3d(earth.clone()), Transform::IDENTITY, Visibility::Hidden));
    }
    commands.insert_resource(assets);
    commands.insert_resource(VineRows(rows));
}

/// Тянет цвет каждого текселя (на всех мип-уровнях) к среднему картинки: `k` — доля контраста,
/// что остаётся.
fn soften(img: &mut Image, k: f32) {
    let Some(data) = img.data.as_mut() else { return };
    let n = (data.len() / 4).max(1) as f32;
    let mut mean = [0.0f32; 3];
    for p in data.chunks_exact(4) {
        for c in 0..3 {
            mean[c] += p[c] as f32;
        }
    }
    let mean = mean.map(|m| m / n);
    for p in data.chunks_exact_mut(4) {
        for c in 0..3 {
            p[c] = (mean[c] + (p[c] as f32 - mean[c]) * k).round().clamp(0.0, 255.0) as u8;
        }
    }
}

/// Когда `vine_tools.glb` загрузился: части инструмента по вещам и вещи на земле — корзины
/// у рядов в сбор, вязанки обрезков, камни для оград.
fn resolve_vine_tools(
    mut commands: Commands,
    mut model: ResMut<VineToolModel>,
    gltfs: Res<Assets<bevy::gltf::Gltf>>,
    gltf_meshes: Res<Assets<bevy::gltf::GltfMesh>>,
    mut assets: ResMut<VineAssets>,
    rows: Res<VineRows>,
) {
    if model.done {
        return;
    }
    let Some(gltf) = gltfs.get(&model.gltf) else { return };
    model.done = true;
    // Части вещи: меши `<вещь>.<материал>`.
    let parts = |thing: &str| -> Vec<(Handle<Mesh>, Handle<StandardMaterial>)> {
        let mut out: Vec<_> = gltf
            .named_meshes
            .iter()
            .filter_map(|(name, h)| {
                let (t, mat) = name.split_once('.')?;
                if t != thing {
                    return None;
                }
                let mesh = gltf_meshes.get(h)?.primitives.first()?.mesh.clone();
                Some((name.to_string(), mesh, model.mats.get(mat)?.clone()))
            })
            .collect();
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out.into_iter().map(|(_, m, mat)| (m, mat)).collect()
    };
    for t in [Tool::Basket, Tool::Empty, Tool::Knife, Tool::Hoe, Tool::Spade, Tool::Stone, Tool::Bundle, Tool::Adze, Tool::Pole, Tool::Cup, Tool::Bast] {
        let (thing, tf) = tool_model(t);
        let p = parts(thing);
        if p.is_empty() {
            warn!("Виноградник: в {TOOLS_PATH} нет «{thing}»");
        }
        assets.tools.insert(t, p.into_iter().map(|(m, mat)| (m, mat, tf)).collect());
    }
    let mut spawn = |prop: SeasonProp, thing: &[(Handle<Mesh>, Handle<StandardMaterial>)], tf: Transform| {
        commands.spawn((prop, tf, Visibility::Hidden)).with_children(|c| {
            for (m, mat) in thing {
                c.spawn((Mesh3d(m.clone()), MeshMaterial3d(mat.clone())));
            }
        });
    };
    let mut rng = crate::items::Rng::new(91);
    // Корзины с виноградом на поворотной полосе у рядов в работе (горки ягод — в `setup_vine_assets`).
    let basket = parts("basket");
    for r in &rows.0 {
        for p in row_basket_spots(r) {
            let tf = Transform::from_translation(p + Vec3::Y * BASKET_DROP).with_rotation(Quat::from_rotation_y(rng.f32() * TAU));
            spawn(SeasonProp::RowBaskets(r.rank), &basket, tf);
        }
    }
    // Вязанки обрезков у поворотной полосы каждого участка: лежат поперёк полосы.
    let bundle = parts("bundle");
    for (pi, p) in vineyard::plots().iter().enumerate() {
        let x = vineyard::headland_x(pi) + 0.6;
        for k in 0..7 {
            let z = p.z0 + 3.0 + k as f32 * 3.4;
            let y = crate::level::mesh_y(x, z);
            // Ось вязанки (+Y модели) — вдоль X; середина модели — на z = −0,1.
            let rot = Quat::from_rotation_y((rng.f32() - 0.5) * 0.5) * Quat::from_rotation_z(-PI / 2.0) * Quat::from_rotation_y(rng.f32() * TAU);
            let tf = Transform::from_translation(Vec3::new(x, y + 0.07, z) - rot * Vec3::new(0.0, 0.0, -0.1)).with_rotation(rot);
            spawn(SeasonProp::Bundles, &bundle, tf);
        }
    }
    // Камни у оград, которые чинят зимой.
    let stones: Vec<_> = (0..4).map(|k| parts(&format!("stone{k}"))).collect();
    for spot in wall_spots() {
        for i in 0..9 {
            let p = spot.pile + Vec3::new(rng.f32() - 0.5, 0.0, rng.f32() - 0.5) * 0.9;
            let y = crate::level::mesh_y(p.x, p.z);
            // Модель камня — полуоси около 0,15 × 0,09 × 0,11 м.
            let s = (0.1 + 0.08 * rng.f32()) / 0.15;
            let tf = Transform::from_xyz(p.x, y + 0.075 * s, p.z).with_rotation(Quat::from_rotation_y(rng.f32() * TAU)).with_scale(Vec3::splat(s));
            spawn(SeasonProp::Stones, &stones[i % 4], tf);
        }
    }
}

/// Где стоят корзины у ряда в сбор (точки на земле).
fn row_basket_spots(r: &VineRow) -> [Vec3; 3] {
    let h = r.head();
    [-1.0f32, 0.0, 1.0].map(|k| {
        let (x, z) = (h.x + 0.35, h.y + k * 0.55);
        Vec3::new(x, crate::level::mesh_y(x, z), z)
    })
}

/// Меш для материала листвы: второй UV (ветер) — нули (виноград в корзинах не качается).
fn with_wind(mut mesh: Mesh) -> Mesh {
    let n = mesh.count_vertices();
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_1, vec![[0.0f32, 0.0]; n]);
    mesh
}

/// Горка гроздей и ягод: бугорки из мелких «гроздей» на пологом холмике.
fn berry_heap(radius: f32, height: f32, n: usize, seed: u32) -> Mesh {
    let mut mb = MeshBuilder::default();
    let mut rng = crate::items::Rng::new(seed as u64);
    let unit = (radius / 0.2).clamp(1.0, 4.0);
    for _ in 0..n {
        let a = rng.f32() * TAU;
        let d = rng.f32().sqrt();
        let top = height * (1.0 - d * d).max(0.0);
        let s = (0.022 + rng.f32() * 0.02) * unit.sqrt();
        let c = Vec3::new(a.cos() * d * radius, top * (0.75 + 0.25 * rng.f32()) - s * 0.3, a.sin() * d * radius);
        mb.lathe(c - Vec3::Y * s, &[(0.0, 0.0), (s * 0.8, s * 0.35), (s, s), (s * 0.8, s * 1.65), (0.0, s * 2.0)], 6);
    }
    mb.lathe(Vec3::ZERO, &[(0.0, 0.0), (radius * 1.02, 0.0), (radius * 0.7, height * 0.5), (0.0, height * 0.88)], 12);
    mb.build()
}

#[derive(Component)]
struct PendingFruitMat;

#[derive(Resource)]
struct PropMats {
    red: Option<Handle<FoliageMaterial>>,
}

/// Груда в тарапане (0..1): растёт с началом сбора, держится, пока носят, и пропадает,
/// когда отжали последнее.
pub fn heap_level(yw: f32) -> f32 {
    let yw = yw.rem_euclid(52.0);
    if !(HARVEST.0 + 0.1..HARVEST.1 + 0.4).contains(&yw) {
        return 0.0;
    }
    let up = ((yw - HARVEST.0 - 0.1) / 0.5).clamp(0.0, 1.0);
    let down = ((HARVEST.1 + 0.4 - yw) / 0.5).clamp(0.0, 1.0);
    (0.35 + 0.65 * up).min(down * 1.0) * (0.85 + 0.15 * (yw * 2.3).sin())
}

#[allow(clippy::type_complexity)]
fn update_props(
    mut commands: Commands,
    season: Res<VineSeason>,
    fruit: Option<Res<VineFruitMaterials>>,
    rows: Res<VineRows>,
    mut mats: ResMut<PropMats>,
    assets: Option<Res<VineAssets>>,
    pending: Query<(Entity, Has<Mesh3d>), With<PendingFruitMat>>,
    mut props: Query<(&SeasonProp, &mut Visibility, &mut Transform)>,
) {
    if let Some(f) = fruit.as_ref() {
        if mats.red.is_none() {
            mats.red = Some(f.red.clone());
        }
        for (e, has_mesh) in &pending {
            let mut ec = commands.entity(e);
            ec.remove::<PendingFruitMat>().insert(MeshMaterial3d(f.red.clone()));
            if !has_mesh && let Some(a) = assets.as_ref() {
                ec.insert(Mesh3d(a.berries.clone()));
            }
        }
    }
    let yw = season.yw;
    let n = rows.0.len();
    let harvest = in_range(yw, HARVEST);
    let p = progress(yw, HARVEST);
    for (prop, mut vis, mut tf) in &mut props {
        let on = match *prop {
            SeasonProp::Heap => {
                let l = heap_level(yw);
                tf.scale = Vec3::new(1.0, l.max(0.01), 1.0);
                l > 0.02
            }
            SeasonProp::Must => {
                let w = yw.rem_euclid(52.0);
                let l = if (HARVEST.0 + 0.2..CELLAR.1).contains(&w) { 0.25 + 0.55 * progress(w, (HARVEST.0, HARVEST.1 + 0.5)) - 0.6 * progress(w, (HARVEST.1 + 0.5, CELLAR.1)) } else { 0.0 };
                tf.translation.y = vineyard::winery().vat.y + 0.02 + l.max(0.0) * 0.75;
                l > 0.03
            }
            SeasonProp::Cake => in_range(yw.rem_euclid(52.0), (HARVEST.0 + 0.6, CELLAR.0 + 1.2)),
            SeasonProp::RowBaskets(rank) => {
                // У ряда, где идут резчики (и чуть после: носильщики не успевают).
                harvest && (0..PICKERS).any(|j| band_spot(p, n, PICKERS, j).is_some_and(|(r, _)| r == rank))
            }
            SeasonProp::Bundles => in_range(yw.rem_euclid(52.0), (PRUNE.0 + 1.0, PRUNE.1 + 1.5)),
            SeasonProp::Mounds(rank) => row_covered(yw, n, rank),
            SeasonProp::Stones => in_range(yw.rem_euclid(52.0), WALLS),
        };
        vis.set_if_neq(if on { Visibility::Inherited } else { Visibility::Hidden });
    }
}

// ---------------------------------------------------------------------------
// Работники
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Job {
    /// Присел у лозы: срезает грозди в корзину.
    Cut,
    /// Стоит у лозы, обрезает старые побеги.
    Prune,
    /// Мотыжит полосу между стенками.
    Hoe,
    /// Заступом окучивает или отгребает землю.
    Dig,
    /// Подвязывает побеги к колу.
    Tie,
    /// Набирает корзину (присел).
    Load,
    /// Несёт корзину с виноградом на плече (идёт).
    Carry,
    /// Высыпает корзину в тарапан.
    Dump,
    /// Топчет виноград.
    Tread,
    /// Налегает на ворот пресса.
    Press,
    /// Мешает сусло шестом.
    Stir,
    /// Кладёт камни в ограду (присел).
    Set,
    /// Несёт камень.
    Haul,
    /// Тешет кол.
    Hew,
    /// Вяжет обрезки в вязанку.
    Bind,
    /// Обед в тени навеса.
    Eat,
    /// Стоит, смотрит (приказчик).
    Watch,
    /// Сторож с факелом.
    Guard,
    /// Идёт налегке.
    Walk,
    /// Нет на винограднике.
    Away,
}

/// Работник: кто он и что у него в руках по делу.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Crew {
    /// Резчик / работник на рядах (номер в бригаде).
    Hand(usize),
    /// Носильщик (номер).
    Carrier(usize),
    /// Давильщик (номер).
    Treader(usize),
    Pressman,
    Overseer,
    Watchman,
}

const CREW: [Crew; 16] = [
    Crew::Hand(0),
    Crew::Hand(1),
    Crew::Hand(2),
    Crew::Hand(3),
    Crew::Hand(4),
    Crew::Hand(5),
    Crew::Hand(6),
    Crew::Hand(7),
    Crew::Carrier(0),
    Crew::Carrier(1),
    Crew::Carrier(2),
    Crew::Treader(0),
    Crew::Treader(1),
    Crew::Pressman,
    Crew::Overseer,
    Crew::Watchman,
];

/// Шаг работника, м/с.
const SPEED: f32 = 1.05;
/// Сколько часов мира идёт `m` метров.
fn walk_hours(m: f32) -> f32 {
    m / SPEED * crate::world_clock::TIME_SCALE as f32 / 3600.0
}

/// Ломаная по точкам (высоты — по земле и по полу давильни).
#[derive(Clone, Debug, Default)]
pub struct Path {
    pts: Vec<Vec3>,
    cum: Vec<f32>,
}

impl Path {
    fn new(way: &[Vec3]) -> Path {
        let mut pts: Vec<Vec3> = Vec::new();
        for w in way.windows(2) {
            let n = (w[0].distance(w[1]) / 0.5).ceil().max(1.0) as usize;
            if pts.is_empty() {
                pts.push(w[0]);
            }
            for k in 1..=n {
                let mut p = w[0].lerp(w[1], k as f32 / n as f32);
                p.y = stand_y(p.x, p.z);
                pts.push(p);
            }
        }
        if pts.is_empty() {
            pts.extend(way.first().copied());
        }
        let mut cum = vec![0.0];
        for w in pts.windows(2) {
            cum.push(cum.last().unwrap() + w[0].distance(w[1]));
        }
        Path { pts, cum }
    }
    pub fn len(&self) -> f32 {
        *self.cum.last().unwrap_or(&0.0)
    }
    /// Точка в `d` метрах от начала и направление шага.
    fn at(&self, d: f32) -> (Vec3, Vec3) {
        if self.pts.len() < 2 {
            return (self.pts.first().copied().unwrap_or_default(), Vec3::NEG_Z);
        }
        let d = d.clamp(0.0, self.len());
        let j = self.cum.partition_point(|c| *c <= d).clamp(1, self.pts.len() - 1);
        let (a, b) = (self.pts[j - 1], self.pts[j]);
        let seg = (self.cum[j] - self.cum[j - 1]).max(1e-4);
        (a.lerp(b, ((d - self.cum[j - 1]) / seg).clamp(0.0, 1.0)), b - a)
    }
    fn end(&self) -> Vec3 {
        *self.pts.last().unwrap_or(&Vec3::ZERO)
    }
    fn reversed(&self) -> Path {
        let pts: Vec<Vec3> = self.pts.iter().rev().copied().collect();
        let mut cum = vec![0.0];
        for w in pts.windows(2) {
            cum.push(cum.last().unwrap() + w[0].distance(w[1]));
        }
        Path { pts, cum }
    }
}

/// Высота, на которой стоят ноги: пол давильни на её площадке, иначе земля.
pub fn stand_y(x: f32, z: f32) -> f32 {
    let r = vineyard::winery_rect();
    if x > r.x0 - 0.05 && x < r.x1 + 0.05 && z > r.z0 - 0.05 && z < r.z1 + 0.05 {
        return vineyard::winery_floor();
    }
    let yard = crate::level::kleros_yard();
    if x > yard.x0 && x < yard.x1 && z > yard.z0 && z < yard.z1 {
        return crate::level::kleros_floor();
    }
    crate::level::ground_y(x, z)
}

fn g(x: f32, z: f32) -> Vec3 {
    Vec3::new(x, stand_y(x, z), z)
}

/// Дорожная сеть усадьбы (план — в `vineyard.rs`): от ворот двора по полосе вдоль южной
/// ограды давильни, по межевому проходу между участками, в проход участка и по поворотной
/// полосе к ряду.
pub struct Ways {
    pub w: Winery,
    /// Ворота двора (снаружи).
    pub gate: Vec3,
    /// Перекрёсток у южного края давильни.
    pub hub: Vec3,
    /// Обед — во дворе усадьбы, в кругу у смоковницы: место и куда смотрит.
    pub shade: Vec<(Vec3, Vec3)>,
    /// Сразу за воротами двора.
    pub yard_in: Vec3,
}

impl Ways {
    pub fn new() -> Ways {
        let w = vineyard::winery();
        let r = vineyard::winery_rect();
        let gate = g(w.yard_gate.x, w.yard_gate.z - 0.6);
        let hub = g(r.x0 + 1.5, r.z1 + 1.6);
        let yard = crate::level::kleros_yard();
        let fy = crate::level::kleros_floor();
        let c = Vec3::new(yard.x0 + 11.5, fy, yard.z0 + 5.6);
        let shade = (0..14)
            .map(|k| {
                let a = k as f32 / 14.0 * TAU + 0.2;
                // Не теснее метра на человека: сидят кругом, а не друг в друге.
                let r = 2.55 + 0.2 * (k % 2) as f32;
                (c + Vec3::new(a.cos() * r, 0.0, a.sin() * r), c)
            })
            .collect();
        let yard_in = Vec3::new(w.yard_gate.x, fy, yard.z0 + 1.3);
        Ways { w, gate, hub, shade, yard_in }
    }

    /// От перекрёстка до точки в участке `pi` (по полосе `lane_z` до x).
    fn hub_to_plot(&self, pi: usize, inside: Vec3) -> Vec<Vec3> {
        let p = vineyard::plots()[pi];
        let gate = vineyard::plot_gate(pi);
        let corridor_x = -176.0;
        let mut way = vec![self.hub, g(corridor_x, self.hub.z)];
        let (lane, step_in) = if p.z1 > 280.0 { (self.hub.z, -1.8) } else { (262.0, -1.8) };
        way.push(g(corridor_x, lane));
        way.push(g(gate.x, lane));
        way.push(g(gate.x, gate.y + step_in));
        // По поворотной полосе — к нужному z, потом по полосе ряда.
        let hx = vineyard::headland_x(pi);
        way.push(g(hx, gate.y + step_in));
        way.push(g(hx, inside.z));
        way.push(g(inside.x, inside.z));
        way
    }

    /// Путь от перекрёстка до места в давильне (вдоль западного края площадки).
    fn hub_to_winery(&self, to: Vec3) -> Vec<Vec3> {
        let r = vineyard::winery_rect();
        let f = self.w.floor;
        vec![self.hub, Vec3::new(r.x0 + 0.6, f, r.z1 - 0.5), Vec3::new(r.x0 + 0.6, f, to.z.max(r.z0 + 0.6)), to]
    }

    fn gate_to_hub(&self) -> Vec<Vec3> {
        vec![self.gate, g(self.gate.x + 1.0, self.hub.z + 1.2), self.hub]
    }
}

impl Default for Ways {
    fn default() -> Self {
        Self::new()
    }
}

/// Места у оград, которые чинят зимой: где лежат камни и где кладут.
struct WallSpot {
    pile: Vec3,
    work: Vec3,
    look: Vec3,
}

fn wall_spots() -> Vec<WallSpot> {
    let plots = vineyard::plots();
    [(4usize, 0.35f32), (2, 0.6)]
        .into_iter()
        .map(|(pi, f)| {
            let p = plots[pi];
            // Северная ограда участка (снаружи — со стороны межи).
            let x = p.x0 + f * p.w();
            let z = p.z0 - 1.0;
            WallSpot { pile: g(x + 1.6, z - 0.6), work: g(x, z - 0.15), look: g(x, p.z0 + 0.3) }
        })
        .collect()
}

/// Что делает работник сейчас: где, лицом куда, дело, идёт ли и сколько прошёл.
#[derive(Clone, Copy, Debug)]
pub struct State {
    pub pos: Vec3,
    pub yaw: f32,
    pub job: Job,
    pub walking: bool,
    pub walked: f32,
    /// Что несёт / держит в правой и левой руке.
    tools: [Option<Tool>; 2],
}

fn stand(pos: Vec3, look: Vec3, job: Job) -> State {
    State { pos, yaw: crate::daily_life::yaw_to(pos, look), job, walking: false, walked: 0.0, tools: [None, None] }
}

fn walking(path: &Path, d: f32, carry: Option<Tool>) -> State {
    let (pos, dir) = path.at(d);
    State { pos, yaw: crate::daily_life::yaw_to(Vec3::ZERO, dir), job: if carry == Some(Tool::Basket) { Job::Carry } else { Job::Walk }, walking: true, walked: d, tools: [carry, None] }
}

/// Рабочее место на этот день: точка, куда смотреть, дело, инструменты, и путь от перекрёстка.
struct Post {
    at: Vec3,
    look: Vec3,
    job: Job,
    tools: [Option<Tool>; 2],
    way: Vec<Vec3>,
}

fn hand_post(ways: &Ways, rows: &[VineRow], j: usize, yw: f32, t: f32) -> Option<Post> {
    let yw = yw.rem_euclid(52.0);
    let n = rows.len();
    // Работник у лозы `k` ряда: стоит в полосе южнее ряда, лицом к лозе.
    let at_vine = |rank: usize, along: f32, job: Job, tools: [Option<Tool>; 2]| -> Option<Post> {
        let row = rows.get(rank)?;
        let kf = along * row.n as f32;
        let k = (kf.floor() as usize).min(row.n - 1);
        // Последние 15 % времени у лозы — шаг к следующей.
        let x = row.vine_x(k) - (kf.fract() - 0.85).max(0.0) / 0.15 * vineyard::VINE_STEP;
        let side = if j % 2 == 0 { 0.62 } else { -0.62 };
        let at = g(x, row.z + side);
        let look = g(row.vine_x(k), row.z);
        let way = ways.hub_to_plot(row.plot, at);
        Some(Post { at, look, job, tools, way })
    };
    match regime(yw) {
        Regime::Harvest => {
            let (rank, along) = band_spot(progress(yw, HARVEST), n, PICKERS, j)?;
            at_vine(rank, along, Job::Cut, [Some(Tool::Knife), Some(Tool::Empty)])
        }
        Regime::Cellar => {
            let w = &ways.w;
            match j {
                0 | 1 => {
                    // У пифосов: мешают бродящее сусло, снимают пену.
                    let k = ((t / 40.0) as usize + j * 3) % 6;
                    let p = w.pithoi[k];
                    let at = Vec3::new(p.x - 0.7, w.floor, p.z + 0.2);
                    Some(Post { at, look: p, job: Job::Stir, tools: [Some(Tool::Pole), None], way: ways.hub_to_winery(at) })
                }
                2 => {
                    // Моет и сушит корзины у тарапана.
                    let at = Vec3::new(w.baskets.x + 0.9, w.floor, w.baskets.z - 0.4);
                    Some(Post { at, look: w.baskets, job: Job::Load, tools: [None, Some(Tool::Empty)], way: ways.hub_to_winery(at) })
                }
                _ => None,
            }
        }
        Regime::Cover => {
            let (rank, along) = band_spot(progress(yw, COVER), n, 6, j)?;
            at_vine(rank, along, Job::Dig, [Some(Tool::Spade), None])
        }
        Regime::Walls => {
            let spots = wall_spots();
            if j >= 4 {
                if j == 4 {
                    // Тешет новые колья у поворотной полосы.
                    let x = vineyard::headland_x(4);
                    let at = g(x + 0.2, 288.6);
                    return Some(Post { at, look: g(x + 0.2, 287.6), job: Job::Hew, tools: [Some(Tool::Adze), None], way: ways.hub_to_plot(4, at) });
                }
                return None;
            }
            let s = spots.get(j / 2)?;
            let way = vec![ways.hub, g(-176.0, ways.hub.z), g(-176.0, s.pile.z), s.pile];
            if j % 2 == 0 {
                Some(Post { at: s.work, look: s.look, job: Job::Set, tools: [None, None], way: [way, vec![s.work]].concat() })
            } else {
                // Носит камни от кучи к пролому (переноска — в `worker_state`).
                Some(Post { at: s.pile, look: s.work, job: Job::Haul, tools: [Some(Tool::Stone), None], way })
            }
        }
        Regime::Prune => {
            if j < 3 {
                if in_range(yw, UNCOVER) {
                    let (rank, along) = band_spot(progress(yw, UNCOVER), n, 3, j)?;
                    return at_vine(rank, along, Job::Dig, [Some(Tool::Spade), None]);
                }
                // Земля отгребена: вяжут обрезки в вязанки на поворотной полосе.
                let pi = [4usize, 2, 1][j];
                let x = vineyard::headland_x(pi);
                let p = vineyard::plots()[pi];
                let at = g(x, p.z0 + 6.0 + j as f32 * 4.0);
                return Some(Post { at, look: g(x + 0.6, at.z), job: Job::Bind, tools: [None, None], way: ways.hub_to_plot(pi, at) });
            }
            if j < 7 {
                let (rank, along) = band_spot(progress(yw, PRUNE), n, 4, j - 3)?;
                return at_vine(rank, along, Job::Prune, [Some(Tool::Knife), None]);
            }
            None
        }
        Regime::Tend => {
            if j < 4 {
                // Два прохода мотыгой за весну и лето.
                let half = (HOE.0, (HOE.0 + HOE.1) / 2.0);
                let p = if yw < half.1 { progress(yw, half) } else { progress(yw, (half.1, HOE.1)) };
                let (rank, along) = band_spot(p, n, 4, j)?;
                return at_vine(rank, along, Job::Hoe, [Some(Tool::Hoe), None]);
            }
            if j < 6 && in_range(yw, TIE) {
                let (rank, along) = band_spot(progress(yw, TIE), n, 2, j - 4)?;
                return at_vine(rank, along, Job::Tie, [None, Some(Tool::Bast)]);
            }
            None
        }
        Regime::Ripen => {
            if j < 3 {
                let w = yw - if yw >= HARVEST.0 { HOE.1 } else { HOE.1 - 52.0 };
                let (rank, along) = band_spot((w / (52.0 - HOE.1 + HARVEST.0)).clamp(0.0, 1.0), n, 3, j)?;
                return at_vine(rank, along, Job::Hoe, [Some(Tool::Hoe), None]);
            }
            None
        }
    }
}

/// Распорядок дня работника на винограднике.
const START: f32 = 6.0;
const NOON: f32 = 12.0;
const BACK: f32 = 13.4;
const END: f32 = 18.4;

/// Сторожат ли ночью (виноград спеет и в сбор).
pub fn guarded(yw: f32) -> bool {
    let yw = yw.rem_euclid(52.0);
    yw >= 47.0 || yw < HARVEST.1
}

/// Где работник и чем занят в час `h`, неделю `yw` и настоящее время `t` (для переноски).
fn worker_state(ways: &Ways, rows: &[VineRow], crew: Crew, yw: f32, h: f32, t: f32, seed: u32) -> State {
    let away = State { pos: ways.gate, yaw: 0.0, job: Job::Away, walking: false, walked: 0.0, tools: [None, None] };
    let harvest = in_range(yw.rem_euclid(52.0), HARVEST);
    // Сторож — ночью, с факелом, обходит участки.
    if crew == Crew::Watchman {
        if !guarded(yw) || (5.5..19.8).contains(&h) {
            return away;
        }
        return patrol(ways, &watch_route(ways), h, 0.6, 7.0, Job::Guard, seed);
    }
    if !(START..END + 0.6).contains(&h) {
        return away;
    }
    let post = match crew {
        Crew::Hand(j) => hand_post(ways, rows, j, yw, t),
        Crew::Carrier(c) if harvest => {
            // Носит корзины от ряда, где режут, к тарапану.
            let p = progress(yw, HARVEST);
            let j = [1usize, 4, 6][c];
            band_spot(p, rows.len(), PICKERS, j).or_else(|| band_spot(p, rows.len(), PICKERS, 0)).map(|(rank, _)| {
                let row = &rows[rank];
                let h2 = row.head();
                let at = g(h2.x, h2.y + (c as f32 - 1.0) * 0.55);
                Post { at, look: g(h2.x + 0.4, at.z), job: Job::Load, tools: [None, None], way: ways.hub_to_plot(row.plot, at) }
            })
        }
        Crew::Treader(k) if in_range(yw.rem_euclid(52.0), (HARVEST.0 + 0.1, HARVEST.1 + 0.4)) => {
            let w = &ways.w;
            let c = Vec3::new(w.tread.cx(), w.tread_y + 0.08, w.tread.cz());
            Some(Post { at: c + Vec3::X * (k as f32 - 0.5) * 1.2, look: c, job: Job::Tread, tools: [None, None], way: ways.hub_to_winery(w.dump) })
        }
        Crew::Pressman if in_range(yw.rem_euclid(52.0), (HARVEST.0 + 0.6, CELLAR.0 + 1.2)) => {
            let w = &ways.w;
            // У западного конца ворота (с востока — край площадки).
            let at = Vec3::new(w.screw.x - 0.75, w.floor, w.screw.z + 0.72);
            Some(Post { at, look: Vec3::new(w.screw.x - 0.7, w.floor, w.screw.z), job: Job::Press, tools: [None, None], way: ways.hub_to_winery(at) })
        }
        Crew::Overseer => None,
        _ => return away,
    };
    if crew == Crew::Overseer {
        // Приказчик: смотрит за работой; в сбор — от давильни к участкам и обратно.
        if (NOON..BACK).contains(&h) {
            let (s, c) = ways.shade[13];
            return stand(s, c, Job::Eat);
        }
        let route = overseer_route(ways, rows, yw);
        return patrol(ways, &route, h, SPEED * 0.8, 9.0, Job::Watch, seed);
    }
    let Some(post) = post else { return away };
    let to_work = Path::new(&[ways.gate_to_hub(), post.way.clone()].concat());
    let (shade, meal_c) = ways.shade[CREW.iter().position(|c| *c == crew).unwrap_or(0) % ways.shade.len()];
    let to_yard: Vec<Vec3> = ways.gate_to_hub().into_iter().rev().chain([ways.yard_in, shade]).collect();
    let to_shade = Path::new(&[post.way.iter().rev().copied().collect::<Vec<_>>(), to_yard].concat());
    let home = Path::new(&[post.way.iter().rev().copied().collect::<Vec<_>>(), ways.gate_to_hub().into_iter().rev().collect()].concat());
    // Утром — от ворот к месту, в полдень — в тень, после обеда — обратно, вечером — домой.
    let leg = |from: f32, path: &Path, carry: Option<Tool>| -> Option<State> {
        let walked = (h - from) / walk_hours(1.0);
        (walked >= 0.0 && walked < path.len()).then(|| walking(path, walked, carry))
    };
    // Разный выход: кто раньше, кто позже.
    let late = (seed % 7) as f32 * 0.03;
    if let Some(s) = leg(START + late, &to_work, None) {
        return s;
    }
    if let Some(s) = leg(NOON, &to_shade, None) {
        return s;
    }
    let lunch_end = NOON + walk_hours(to_shade.len());
    if (lunch_end..BACK).contains(&h) || (NOON..lunch_end).contains(&h) {
        let mut s = stand(shade, meal_c, Job::Eat);
        s.tools = [Some(Tool::Cup), None];
        return s;
    }
    if let Some(s) = leg(BACK, &to_shade.reversed(), None) {
        return s;
    }
    if let Some(s) = leg(END + late, &home, None) {
        return s;
    }
    if h >= END + late {
        return away;
    }
    // На месте.
    work(ways, rows, &post, crew, yw, t, seed)
}

fn work(ways: &Ways, rows: &[VineRow], post: &Post, crew: Crew, yw: f32, t: f32, seed: u32) -> State {
    let _ = rows;
    let local = t + seed as f32 * 3.7;
    match (crew, post.job) {
        (Crew::Carrier(_), _) => {
            // Набрать — к тарапану — высыпать — обратно.
            let w = &ways.w;
            let dump_at = Vec3::new(w.dump.x, w.floor + 0.54, w.dump.z - 0.45);
            let there = Path::new(&[post.way.iter().rev().copied().collect::<Vec<_>>(), ways.hub_to_winery(w.dump), vec![dump_at]].concat());
            let walk = there.len() / SPEED;
            let cycle = walk * 2.0 + 14.0;
            let ph = local % cycle;
            let _ = yw;
            if ph < 8.0 {
                let mut s = stand(post.at, post.look, Job::Load);
                s.tools = [None, Some(Tool::Basket)];
                return s;
            }
            if ph < 8.0 + walk {
                return walking(&there, (ph - 8.0) * SPEED, Some(Tool::Basket));
            }
            if ph < 14.0 + walk {
                let mut s = stand(dump_at, Vec3::new(dump_at.x, dump_at.y, dump_at.z - 2.0), Job::Dump);
                s.tools = [Some(Tool::Basket), None];
                return s;
            }
            walking(&there.reversed(), (ph - 14.0 - walk) * SPEED, Some(Tool::Empty))
        }
        (Crew::Treader(k), _) => {
            // По кругу в тарапане: топчут, держась друг за друга глазами.
            let w = &ways.w;
            let c = Vec3::new(w.tread.cx(), w.tread_y + 0.03 + 0.18 * heap_level(yw), w.tread.cz());
            let a = local * 0.22 + k as f32 * PI;
            let r = 0.95;
            let pos = c + Vec3::new(a.cos() * r, 0.0, a.sin() * r);
            let dir = Vec3::new(-a.sin(), 0.0, a.cos());
            State { pos, yaw: crate::daily_life::yaw_to(Vec3::ZERO, dir), job: Job::Tread, walking: true, walked: local * 0.22 * r, tools: [None, None] }
        }
        (_, Job::Haul) => {
            // Камни: от кучи к пролому и обратно.
            let spot = wall_spots().into_iter().min_by(|a, b| a.pile.distance(post.at).total_cmp(&b.pile.distance(post.at))).unwrap();
            let path = Path::new(&[spot.pile, spot.work + (spot.pile - spot.work).normalize_or_zero() * 0.8]);
            let walk = path.len() / SPEED * 1.3;
            let cycle = walk * 2.0 + 9.0;
            let ph = local % cycle;
            if ph < 4.0 {
                let mut s = stand(spot.pile, spot.pile + Vec3::new(0.5, 0.0, 0.5), Job::Load);
                s.tools = [Some(Tool::Stone), None];
                return s;
            }
            if ph < 4.0 + walk {
                let mut s = walking(&path, (ph - 4.0) / 1.3 * SPEED, None);
                s.job = Job::Haul;
                s.tools = [Some(Tool::Stone), None];
                return s;
            }
            if ph < 9.0 + walk {
                return stand(path.end(), spot.work, Job::Set);
            }
            walking(&path.reversed(), (ph - 9.0 - walk) * SPEED, None)
        }
        _ => {
            let mut s = stand(post.at, post.look, post.job);
            s.tools = post.tools;
            // Срезанная гроздь — в корзину у ног; корзину видно рядом.
            s
        }
    }
}

/// Обход с остановками: идёт по кругу `route` со скоростью `speed`, у каждой точки стоит `pause` с.
fn patrol(ways: &Ways, route: &[Vec3], h: f32, speed: f32, pause: f32, job: Job, seed: u32) -> State {
    let _ = ways;
    let path = Path::new(route);
    let stops = route.len().max(1);
    let legs: Vec<f32> = route.windows(2).map(|w| w[0].distance(w[1])).collect();
    let walk_total = path.len() / speed;
    let cycle = walk_total + pause * stops as f32;
    // Время в секундах: от часа мира (обход одинаков у всех игроков).
    let secs = h * 3600.0 / crate::world_clock::TIME_SCALE as f32 + seed as f32 * 11.0;
    let mut ph = secs % cycle;
    let mut d = 0.0;
    for (i, len) in legs.iter().enumerate() {
        if ph < pause {
            let at = path.at(d).0;
            let look = route.get(i + 1).copied().unwrap_or(at + Vec3::Z);
            let mut s = stand(at, Vec3::new(look.x, at.y, look.z) + Vec3::new((secs * 0.1).sin(), 0.0, 0.0), job);
            s.job = job;
            return s;
        }
        ph -= pause;
        let lt = len / speed;
        if ph < lt {
            let mut s = walking(&path, d + ph * speed, None);
            if job == Job::Guard {
                s.job = Job::Guard;
            }
            return s;
        }
        ph -= lt;
        d += len;
    }
    let at = path.end();
    stand(at, at + Vec3::Z, job)
}

fn overseer_route(ways: &Ways, rows: &[VineRow], yw: f32) -> Vec<Vec3> {
    let w = &ways.w;
    let mut route = vec![Vec3::new(w.dump.x - 1.4, w.floor, w.dump.z - 0.2), ways.hub];
    // Туда, где сейчас работают.
    let p = progress(yw, HARVEST);
    let rank = band_spot(p, rows.len(), PICKERS, 3).map_or(0, |(r, _)| r);
    if let Some(row) = rows.get(rank) {
        let h = row.head();
        let way = ways.hub_to_plot(row.plot, g(h.x, h.y));
        route.extend(way.into_iter().skip(1));
        let back: Vec<Vec3> = route.iter().rev().skip(1).copied().collect();
        route.extend(back);
    }
    route
}

fn watch_route(ways: &Ways) -> Vec<Vec3> {
    // Вокруг участков по межам: юг (полоса у давильни), запад, север и назад.
    let plots = vineyard::plots();
    let west = plots[0].x0 - 1.6;
    let north = plots[0].z0 - 1.6;
    let east = plots[2].x1 + 1.6;
    vec![ways.hub, g(-176.0, ways.hub.z), g(west, ways.hub.z), g(west, north), g(east, north), g(east, 262.0), g(-176.0, 262.0), g(-176.0, ways.hub.z), ways.hub]
}

/// Поза для дела. Хваты — в пространстве персонажа (вперёд — −Z).
fn worker_pose(s: &State, tt: f32) -> PoseInput {
    let mut i = PoseInput { time: tt, ..default() };
    let two = |i: &mut PoseInput, r: Vec3, l: Vec3| {
        i.right_grip = Some(r);
        i.left_grip = Some(l);
        let axis = (r - l).normalize();
        i.right_axis = Some(axis);
        i.left_axis = Some(axis);
    };
    if s.walking && s.job != Job::Tread {
        i.walk = 1.0;
        i.walk_phase = s.walked / crate::rig::step_cycle(SPEED) * TAU;
        match s.tools[0] {
            Some(Tool::Basket) => {
                // Корзина с виноградом на плече.
                i.right_grip = Some(Vec3::new(0.22, 1.5, 0.02));
                i.left_grip = Some(Vec3::new(0.1, 1.38, -0.16));
                i.lean = -0.08;
            }
            Some(Tool::Empty) => {
                // Пустая корзина в опущенной руке.
                i.right_grip = Some(Vec3::new(0.26, 0.78, 0.0));
            }
            Some(Tool::Stone) => {
                i.right_grip = Some(Vec3::new(0.14, 0.98, -0.3));
                i.left_grip = Some(Vec3::new(-0.14, 0.98, -0.3));
                i.lean = 0.08;
            }
            _ => {}
        }
        if s.job == Job::Guard {
            // Факел в правой руке, у плеча.
            i.right_grip = Some(Vec3::new(0.24, 1.32, -0.22));
            i.right_axis = Some(Vec3::new(0.0, 1.0, -0.2));
        }
        return i;
    }
    match s.job {
        Job::Cut => {
            // Присел у лозы: левой приподнимает гроздь, правой срезает и кладёт в корзину.
            let p = (tt / 4.5).fract();
            let reach = if p < 0.55 { 1.0 } else if p < 0.7 { 1.0 - (p - 0.55) / 0.15 } else if p < 0.85 { 0.0 } else { (p - 0.85) / 0.15 };
            i.crouch = 0.55;
            i.lean = -0.25;
            i.pitch = -0.35;
            let cut = (tt * 5.0).sin() * 0.02 * reach;
            i.right_grip = Some(Vec3::new(0.08, 0.72, -0.5).lerp(Vec3::new(0.28, 0.42, -0.18), 1.0 - reach) + Vec3::Y * cut);
            i.left_grip = Some(Vec3::new(-0.06, 0.8, -0.52));
            i.right_axis = Some(Vec3::new(0.0, 0.4, -1.0).normalize());
        }
        Job::Prune => {
            let p = (tt / 3.2).fract();
            let cut = if p < 0.2 { p / 0.2 } else { 1.0 - ((p - 0.2) / 0.8).min(1.0) };
            i.lean = -0.18;
            i.pitch = -0.2;
            i.right_grip = Some(Vec3::new(0.12, 1.0 + 0.12 * cut, -0.45));
            i.right_axis = Some(Vec3::new(0.0, 0.3, -1.0).normalize());
            i.left_grip = Some(Vec3::new(-0.08, 1.12, -0.5));
        }
        Job::Hoe => {
            // Дикелла: замах над головой и удар в землю перед собой.
            let p = (tt / 1.7).fract();
            let h = if p < 0.6 { 1.0 - p / 0.6 } else if p < 0.75 { (p - 0.6) / 0.15 } else { 1.0 };
            i.lean = -0.25 - 0.12 * (1.0 - h);
            i.pitch = -0.5;
            let r = Vec3::new(0.1, 0.8, -0.42).lerp(Vec3::new(0.16, 1.5, -0.12), h);
            let l = r + Vec3::new(-0.08, 0.32, 0.1).lerp(Vec3::new(-0.06, 0.1, 0.18), h);
            two(&mut i, r, l);
            let axis = (l - r).normalize();
            i.right_axis = Some(axis);
            i.left_axis = Some(axis);
        }
        Job::Dig => {
            // Заступом: воткнуть у штамба, поднять, подбросить землю к лозе.
            let p = (tt / 2.6).fract();
            let (lift, side) = if p < 0.45 { (0.0, 0.0) } else if p < 0.75 { ((p - 0.45) / 0.3, 0.0) } else { (1.0 - (p - 0.75) / 0.25, ((p - 0.75) / 0.25 * PI).sin()) };
            i.lean = -0.35 + 0.15 * lift;
            i.pitch = -0.6;
            i.twist = 0.3 * side;
            let r = Vec3::new(0.12, 0.72 + 0.3 * lift, -0.38);
            let l = r + Vec3::new(-0.08, 0.38, 0.1);
            two(&mut i, r, l);
        }
        Job::Tie => {
            // Обе руки у верхушки кола: обвязывает побег лыком.
            let k = (tt * 1.8).sin();
            i.pitch = 0.05;
            i.right_grip = Some(Vec3::new(0.08 + 0.05 * k, 1.28, -0.42));
            i.left_grip = Some(Vec3::new(-0.08, 1.3 - 0.04 * k, -0.42));
        }
        Job::Load | Job::Set => {
            let k = (tt * 1.4).sin();
            i.crouch = 0.65;
            i.lean = -0.32;
            i.pitch = -0.7;
            i.right_grip = Some(Vec3::new(0.14 + 0.06 * k, 0.42 + 0.06 * k.abs(), -0.5));
            i.left_grip = Some(Vec3::new(-0.16, 0.48, -0.42));
        }
        Job::Bind => {
            let k = (tt * 1.1).sin();
            // Не садим глубоко, а гнём спину: в глубоком приседе бедро прорывало рубаху.
            i.crouch = 0.4;
            i.lean = -0.55;
            i.pitch = -0.75;
            i.right_grip = Some(Vec3::new(0.12, 0.36 + 0.08 * k, -0.48));
            i.left_grip = Some(Vec3::new(-0.12, 0.36 - 0.08 * k, -0.48));
        }
        Job::Dump => {
            // Высыпает корзину через бортик тарапана.
            let p = (tt / 6.0).fract();
            let tip = (p * 2.0).min(1.0);
            i.lean = -0.25 * tip;
            i.pitch = -0.4;
            i.right_grip = Some(Vec3::new(0.18, 1.35, -0.2).lerp(Vec3::new(0.16, 1.05, -0.5), tip));
            i.left_grip = Some(Vec3::new(-0.12, 1.3, -0.25).lerp(Vec3::new(-0.12, 1.2, -0.5), tip));
        }
        Job::Tread => {
            // Высоко поднимает колени, руки в стороны для равновесия.
            i.walk = 1.0;
            i.walk_phase = s.walked / crate::rig::step_cycle(0.4) * TAU;
            i.crouch = 0.18 + 0.1 * (s.walked * 6.0).sin().abs();
            i.right_grip = Some(Vec3::new(0.42, 1.08, -0.05));
            i.left_grip = Some(Vec3::new(-0.42, 1.1, -0.05));
        }
        Job::Press => {
            // Налегает грудью на ворот винта.
            let k = (tt * 0.6).sin() * 0.5 + 0.5;
            i.lean = -0.35 - 0.1 * k;
            i.pitch = -0.1;
            i.right_grip = Some(Vec3::new(0.12, 1.35, -0.55 - 0.05 * k));
            i.left_grip = Some(Vec3::new(-0.12, 1.35, -0.55 - 0.05 * k));
        }
        Job::Stir => {
            let k = (tt * 0.9).sin();
            i.lean = -0.25;
            i.pitch = -0.5;
            let r = Vec3::new(0.16, 1.0, -0.15) + Vec3::new(0.06 * k, 0.0, -0.1);
            let l = Vec3::new(-0.04, 1.08, -0.45) + Vec3::new(0.08 * k, 0.0, 0.0);
            two(&mut i, r, l);
        }
        Job::Hew => {
            // Тешет кол, придерживая его левой.
            let p = (tt / 1.2).fract();
            let h = if p < 0.6 { 1.0 - p / 0.6 } else if p < 0.75 { (p - 0.6) / 0.15 } else { 1.0 };
            i.crouch = 0.45;
            i.lean = -0.25;
            i.pitch = -0.55;
            i.right_grip = Some(Vec3::new(0.1, 0.55, -0.45).lerp(Vec3::new(0.18, 1.0, -0.25), h));
            i.right_axis = Some(Vec3::new(0.0, 1.0, 0.3).normalize());
            i.left_grip = Some(Vec3::new(-0.12, 0.62, -0.42));
        }
        Job::Haul => {
            i.right_grip = Some(Vec3::new(0.14, 0.98, -0.3));
            i.left_grip = Some(Vec3::new(-0.14, 0.98, -0.3));
        }
        Job::Eat => {
            let up = ((tt / 5.0).fract() * TAU).sin().max(0.0).powf(0.6);
            i.crouch = 0.9;
            i.pitch = 0.2 * up - 0.25;
            i.right_grip = Some(Vec3::new(0.14, 0.75, -0.34).lerp(Vec3::new(0.05, 1.12, -0.13), up));
            i.right_axis = Some(Vec3::Y.lerp(Vec3::new(0.0, 0.3, 1.0), up).normalize());
        }
        Job::Guard => {
            i.right_grip = Some(Vec3::new(0.24, 1.32, -0.22));
            i.right_axis = Some(Vec3::new(0.0, 1.0, -0.2));
            i.pitch = 0.1 * (tt * 0.2).sin();
            i.twist = 0.25 * (tt * 0.15).sin();
        }
        Job::Watch | Job::Walk | Job::Away | Job::Carry => {
            i.pitch = 0.12 * (tt * 0.13).sin();
            i.twist = 0.15 * (tt * 0.3).sin();
        }
    }
    i
}

#[derive(Component)]
struct Worker {
    idx: usize,
    right: Entity,
    left: Entity,
    /// Корзина у ног (резчик кладёт в неё гроздья).
    foot: Entity,
    props: [Option<Tool>; 3],
    shown: [Option<Tool>; 3],
    /// Ягоды в корзине (материал гроздей).
    berries: [Entity; 2],
    torch: bool,
    /// Куда вешают инструмент в правой, левой руке и у ног (дети слотов; ягоды — рядом).
    holders: [Entity; 3],
}

#[derive(Resource)]
struct Workers {
    ways: Ways,
}

fn crew_outfit(crew: Crew, i: usize) -> (crate::level::Role, u64) {
    let role = match crew {
        Crew::Overseer => crate::level::Role::Householder,
        Crew::Watchman => crate::level::Role::Servant,
        _ => crate::level::Role::Farmer,
    };
    (role, 710 + i as u64 * 13)
}

fn spawn_workers(mut commands: Commands) {
    for (i, crew) in CREW.iter().enumerate() {
        let (role, seed) = crew_outfit(*crew, i);
        let mut outfit = crate::residents::outfit(role, seed);
        if role == crate::level::Role::Farmer {
            // Рабочая одежда: некрашеная шерсть и лён, у давильщиков — в пятнах сусла.
            let v = (i % 4) as f32;
            outfit.tunic_color = match crew {
                // Давильщики — в коротких рубахах, полы в пятнах сусла.
                Crew::Treader(_) => Color::srgb(0.42, 0.33, 0.3),
                _ => Color::srgb(0.52 - 0.04 * v, 0.46 - 0.03 * v, 0.36 - 0.02 * v),
            };
            outfit.legs = crate::rig::LegGear::Trousers;
            outfit.trousers = Color::srgb(0.3 + 0.02 * v, 0.27, 0.22);
        }
        let right = commands.spawn((Transform::default(), Visibility::Hidden)).id();
        let left = commands.spawn((Transform::default(), Visibility::Hidden)).id();
        let foot = commands.spawn((Transform::default(), Visibility::Hidden)).id();
        let b0 = commands.spawn((Transform::from_xyz(0.0, 0.04 - BASKET_RIM, 0.0), Visibility::Hidden, PendingFruitMat, NotShadowCaster)).id();
        let b1 = commands.spawn((Transform::from_xyz(0.0, 0.04 - BASKET_RIM, 0.0), Visibility::Hidden, PendingFruitMat, NotShadowCaster)).id();
        let holders = [0; 3].map(|_| commands.spawn((Transform::default(), Visibility::default())).id());
        let body = commands.spawn((NeedsRig(outfit), Transform::default(), Visibility::default())).id();
        commands.entity(right).add_child(holders[0]);
        commands.entity(left).add_child(holders[1]);
        commands.entity(foot).add_child(holders[2]);
        commands
            .spawn((
                Worker { idx: i, right, left, foot, props: [None; 3], shown: [None; 3], berries: [b0, b1], torch: false, holders },
                Transform::default(),
                Visibility::Hidden,
            ))
            .add_children(&[body, right, left, foot]);
        commands.entity(right).add_child(b0);
        commands.entity(foot).add_child(b1);
    }
    commands.insert_resource(Workers { ways: Ways::new() });
}

/// Дальше этого работников не рисуем.
const WORKER_VIEW: f32 = 75.0;

#[allow(clippy::too_many_arguments)]
fn drive_workers(
    time: Res<Time>,
    clock: Res<WorldClock>,
    season: Res<VineSeason>,
    defs: Option<Res<Workers>>,
    rows: Res<VineRows>,
    camera: Query<(&Camera, &GlobalTransform), With<Camera3d>>,
    mut workers: Query<(&mut Worker, &mut Transform, &mut Visibility, &Children)>,
    mut poses: Query<&mut RigPose>,
    mut slots: Query<(&mut Transform, &mut Visibility), Without<Worker>>,
    mut frame: Local<u32>,
) {
    let Some(defs) = defs else { return };
    *frame = frame.wrapping_add(1);
    let t = time.elapsed_secs();
    let h = (game_now(&clock).rem_euclid(86_400.0) / 3600.0) as f32;
    let cam = camera.iter().filter(|(c, _)| c.is_active).map(|(_, t)| t.translation()).next();
    for (mut w, mut tf, mut vis, children) in &mut workers {
        let crew = CREW[w.idx];
        // Дальних работников не считаем вовсе: виноградник — в стороне от города.
        let near = cam.is_none_or(|c| c.distance(defs.ways.hub) < 220.0);
        let s = if near { worker_state(&defs.ways, &rows.0, crew, season.yw, h, t, 31 * w.idx as u32 + 7) } else { State { pos: Vec3::ZERO, yaw: 0.0, job: Job::Away, walking: false, walked: 0.0, tools: [None; 2] } };
        let dist = cam.map_or(0.0, |c| c.distance(s.pos));
        let on = s.job != Job::Away && dist < WORKER_VIEW;
        vis.set_if_neq(if on { Visibility::Inherited } else { Visibility::Hidden });
        if !on {
            continue;
        }
        tf.translation = s.pos;
        tf.rotation = Quat::from_rotation_y(s.yaw);
        let every = if dist < 25.0 { 1 } else { 3 };
        if !(*frame + w.idx as u32).is_multiple_of(every) {
            continue;
        }
        let tt = t + w.idx as f32 * 1.37;
        let input = worker_pose(&s, tt);
        let solved = crate::rig::solve_pose(&input);
        for c in children.iter() {
            if let Ok(mut p) = poses.get_mut(c) {
                *p = solved.pose.clone();
            }
        }
        // Корзина у ног резчика и того, кто набирает.
        let foot = matches!(s.job, Job::Cut | Job::Load) && !s.walking;
        let foot_tool = foot.then_some(Tool::Empty);
        let torch = s.job == Job::Guard;
        let hands = [if torch { Some(Tool::Torch) } else { s.tools[0] }, if foot { None } else { s.tools[1] }];
        w.props = [hands[0], hands[1], foot_tool];
        w.torch = torch;
        for (k, (slot, at, axis)) in [(w.right, solved.right_grip, input.right_axis), (w.left, solved.left_grip, input.left_axis)].into_iter().enumerate() {
            let Ok((mut st, mut sv)) = slots.get_mut(slot) else { continue };
            let show = hands[k].is_some();
            sv.set_if_neq(if show { Visibility::Inherited } else { Visibility::Hidden });
            if show {
                st.translation = at;
                st.rotation = Quat::from_rotation_arc(Vec3::Y, axis.unwrap_or(Vec3::Y).normalize_or(Vec3::Y));
            }
        }
        if let Ok((mut st, mut sv)) = slots.get_mut(w.foot) {
            sv.set_if_neq(if foot { Visibility::Inherited } else { Visibility::Hidden });
            // Справа впереди, на земле.
            st.translation = Vec3::new(0.38, BASKET_DROP, -0.3);
            st.rotation = Quat::IDENTITY;
        }
        let full = s.tools[0] == Some(Tool::Basket);
        let [b0, b1] = w.berries;
        if let Ok((_, mut bv)) = slots.get_mut(b0) {
            bv.set_if_neq(if full { Visibility::Inherited } else { Visibility::Hidden });
        }
        if let Ok((_, mut bv)) = slots.get_mut(b1) {
            bv.set_if_neq(if foot && s.job == Job::Cut { Visibility::Inherited } else { Visibility::Hidden });
        }
    }
}

fn update_worker_props(mut commands: Commands, assets: Option<Res<VineAssets>>, models: Option<Res<crate::icons::ItemModels>>, mut workers: Query<&mut Worker>) {
    let Some(assets) = assets else { return };
    if assets.tools.is_empty() {
        return;
    }
    for mut w in &mut workers {
        for k in 0..3 {
            if w.shown[k] == w.props[k] {
                continue;
            }
            let slot = w.holders[k];
            let want = w.props[k];
            if want == Some(Tool::Torch) {
                // Факел — тот же, что у стражи и игрока: модель предмета и живой огонь со светом.
                let Some(models) = models.as_ref() else { continue };
                w.shown[k] = want;
                let mut e = commands.entity(slot);
                e.despawn_related::<Children>();
                // Факел не даёт тени от своего же огня.
                e.insert(crate::self_body::Shade::NoShadow);
                crate::torch::spawn_hand_torch(&mut commands, slot, models, 4400 + w.idx as u32);
                continue;
            }
            w.shown[k] = want;
            let mut e = commands.entity(slot);
            e.despawn_related::<Children>();
            if let Some(parts) = want.and_then(|p| assets.tools.get(&p)) {
                let parts = parts.clone();
                e.with_children(|c| {
                    for (mesh, mat, tf) in parts {
                        c.spawn((Mesh3d(mesh), MeshMaterial3d(mat), tf, NotShadowCaster));
                    }
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn regimes_cover_the_year() {
        let mut seen = std::collections::HashSet::new();
        for k in 0..520 {
            seen.insert(format!("{:?}", regime(k as f32 * 0.1)));
        }
        assert_eq!(seen.len(), 7, "{seen:?}");
        // Сбор — в сентябре и октябре.
        assert_eq!(regime(3.0), Regime::Harvest);
        assert_eq!(crate::towns::month_of(1), 0);
        assert_eq!(crate::towns::month_of(7), 1);
        // Зимой чинят ограды, в феврале — марте режут лозы.
        assert_eq!(regime(16.0), Regime::Walls);
        assert_eq!(crate::towns::month_of(16), 3);
        assert_eq!(regime(25.0), Regime::Prune);
        assert!(matches!(crate::towns::month_of(25), 5 | 6));
    }

    #[test]
    fn harvest_strips_rows_in_order() {
        let rows = vineyard::rows();
        let n = rows.len();
        assert!(n >= 30, "рядов {n}");
        let tag = |rank: usize, k: usize| VineFruit { white: false, rank: rank as u8, k: k as u8, n: rows[rank].n as u8 };
        // До сбора всё висит, после — пусто.
        assert_eq!(fruit_on(0.5, &tag(n - 1, 5), n), Some(true));
        assert_eq!(fruit_on(8.0, &tag(0, 0), n), None);
        // В середине сбора первые ряды обобраны, последние — нет.
        assert_eq!(fruit_on(4.0, &tag(0, 0), n), None);
        assert_eq!(fruit_on(4.0, &tag(n - 1, rows[n - 1].n - 1), n), Some(true));
        // Летом — зелёные, весной — нет вовсе.
        assert_eq!(fruit_on(45.0, &tag(3, 3), n), Some(false));
        assert_eq!(fruit_on(30.0, &tag(3, 3), n), None);
        // Резчики всегда на рядах, где грозди ещё висят (у своей лозы).
        for step in 0..60 {
            let yw = HARVEST.0 + 0.01 + step as f32 * 0.1;
            if yw >= HARVEST.1 {
                break;
            }
            let p = progress(yw, HARVEST);
            for j in 0..PICKERS {
                let Some((rank, along)) = band_spot(p, n, PICKERS, j) else { continue };
                let k = ((along * rows[rank].n as f32) as usize).min(rows[rank].n - 1);
                assert_eq!(fruit_on(yw, &tag(rank, k), n), Some(true), "неделя {yw} ряд {rank} лоза {k}");
            }
        }
    }

    #[test]
    fn leaves_turn_and_fall() {
        assert_eq!(leaf_look(1.0).1, 1.0);
        // Октябрь — жёлтые, декабрь — голые, май — снова листья.
        let (oct, a) = leaf_look(8.0);
        assert!(oct.x > 3.0 && a > 0.9);
        assert!(leaf_look(15.0).1 < 0.45);
        assert!(leaf_look(37.0).1 > 0.9);
    }

    #[test]
    fn workers_keep_hours_and_seasons() {
        let ways = Ways::new();
        let rows = vineyard::rows();
        let busy = |yw: f32, h: f32| CREW.iter().enumerate().filter(|(i, c)| worker_state(&ways, &rows, **c, yw, h, 100.0, *i as u32).job != Job::Away).count();
        // Сбор: днём на винограднике вся артель, ночью — один сторож.
        assert!(busy(3.0, 9.5) >= 14, "в сбор работают {}", busy(3.0, 9.5));
        assert_eq!(busy(3.0, 2.0), 1);
        // Зимой и весной работа тоже есть, но людей меньше.
        for yw in [10.5, 16.0, 23.0, 26.0, 36.0, 50.0] {
            let n = busy(yw, 10.0);
            assert!((3..=10).contains(&n), "неделя {yw}: {n}");
        }
        // В полдень едят в тени.
        let eating = CREW.iter().enumerate().filter(|(i, c)| worker_state(&ways, &rows, **c, 3.0, 12.9, 100.0, *i as u32).job == Job::Eat).count();
        assert!(eating >= 10, "обедают {eating}");
    }

    #[test]
    fn tool_model_has_every_tool() {
        // Модель из Blender: у каждой вещи — меши `<вещь>.<материал>` с материалом из TOOL_MATS,
        // развёрткой и касательными (для карт нормалей).
        let glb = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/", "models/vineyard/vine_tools.glb")).expect("нет vine_tools.glb");
        let len = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
        let json: serde_json::Value = serde_json::from_slice(&glb[20..20 + len]).unwrap();
        let meshes = json["meshes"].as_array().unwrap();
        let names: Vec<&str> = meshes.iter().map(|m| m["name"].as_str().unwrap()).collect();
        for t in [Tool::Basket, Tool::Knife, Tool::Hoe, Tool::Spade, Tool::Stone, Tool::Bundle, Tool::Adze, Tool::Pole, Tool::Cup, Tool::Bast] {
            let (thing, _) = tool_model(t);
            assert!(names.iter().any(|n| n.split_once('.').is_some_and(|(a, _)| a == thing)), "нет «{thing}» в {names:?}");
        }
        for k in 0..4 {
            assert!(names.contains(&format!("stone{k}.stone").as_str()), "нет stone{k}");
        }
        for m in meshes {
            let name = m["name"].as_str().unwrap();
            let mat = name.split_once('.').map(|(_, b)| b).unwrap_or("");
            assert!(TOOL_MATS.iter().any(|(k, ..)| *k == mat), "у {name} нет материала");
            let attrs = &m["primitives"][0]["attributes"];
            for a in ["POSITION", "NORMAL", "TEXCOORD_0", "TANGENT", "COLOR_0"] {
                assert!(attrs.get(a).is_some(), "у {name} нет {a}");
            }
        }
    }

    #[test]
    fn workers_stay_on_paths() {
        // Рабочие места — внутри участков, на полосе между стенками, а не в стенке.
        let ways = Ways::new();
        let rows = vineyard::rows();
        let plots = vineyard::plots();
        for yw in [2.0, 5.0, 10.5, 23.0, 26.0, 36.0] {
            for j in 0..8 {
                let Some(post) = hand_post(&ways, &rows, j, yw, 50.0) else { continue };
                if matches!(post.job, Job::Bind | Job::Hew | Job::Set | Job::Haul | Job::Stir | Job::Load) {
                    continue;
                }
                let inside = plots.iter().any(|p| post.at.x > p.x0 + 0.5 && post.at.x < p.x1 - 0.5 && post.at.z > p.z0 + 0.5 && post.at.z < p.z1 - 0.5);
                assert!(inside, "неделя {yw}, работник {j}: {:?}", post.at);
                let row = rows.iter().min_by(|a, b| (a.z - post.at.z).abs().total_cmp(&(b.z - post.at.z).abs())).unwrap();
                let off = (post.at.z - row.z).abs();
                assert!((0.4..vineyard::LANE_HALF).contains(&off), "в стенке: {off}");
            }
        }
        // Пути — без прыжков по высоте.
        for c in CREW {
            for h in [6.1, 6.3, 12.1, 18.5] {
                let a = worker_state(&ways, &rows, c, 3.0, h, 10.0, 3);
                let b = worker_state(&ways, &rows, c, 3.0, h + 0.002, 10.0, 3);
                if a.job != Job::Away && b.job != Job::Away {
                    assert!((a.pos.y - b.pos.y).abs() < 0.6, "{c:?} в {h}: {:?} → {:?}", a.pos, b.pos);
                }
            }
        }
    }
}

#[cfg(test)]
mod spots {
    use super::*;

    /// Где кто (для снимков): `cargo test print_vine_workers -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn print_vine_workers() {
        let ways = Ways::new();
        let rows = vineyard::rows();
        for (yw, h) in [(1.6f32, 10.0f32), (1.6, 12.9), (15.6, 10.0), (25.6, 10.0), (10.6, 10.0), (36.6, 10.0), (1.6, 22.0)] {
            println!("== неделя {yw} час {h}");
            for (i, c) in CREW.iter().enumerate() {
                let s = worker_state(&ways, &rows, *c, yw, h, 100.0, 31 * i as u32 + 7);
                if s.job != Job::Away {
                    println!("  {c:?} {:?} {:.1},{:.2},{:.1}", s.job, s.pos.x, s.pos.y, s.pos.z);
                }
            }
        }
        let w = vineyard::winery();
        println!("winery {:?} dump {:?} meal {:?} hub {:?} gate {:?}", vineyard::winery_rect(), w.dump, ways.shade[0], ways.hub, ways.gate);
    }
}

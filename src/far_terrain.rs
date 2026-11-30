//! Дальняя земля: горы до самого горизонта — настоящий рельеф, а не картинка на небе.
//!
//! Раньше Главная гряда была панорамой на куполе неба (`mountain_map.rs`) в 900 м от игрока, и
//! сколько к ней ни иди — она оставалась картинкой. Теперь вся земля за краем прорисовки
//! (и за краем старой карты) — меш из участков разной подробности (квадродерево вокруг игрока):
//! рядом клетки по 2 м, у горизонта — по километру. Высота та же, по которой ходят
//! (`terrain::height_lod`, `mountains.rs`), и та же, что рисовала панорама: вершины, к которым
//! идёшь, — те самые, что видны из города.
//!
//! Материал — рельеф уровня (`surface.wesl`, вид 19) с флагом дальней земли: вблизи та же
//! трава, осыпь и скала, что на старой карте, выше — альпийские луга, скалы и снег; вдали —
//! дешёвая раскраска без фото и воздушная дымка. Свет — общий (солнце, небо, время суток).
//!
//! Купол неба стоит в `sky_dome_radius` от камеры и закрыл бы всё, что дальше. Поэтому дальняя
//! земля в вершинном шейдере «поджимает» глубину: точка остаётся на своём месте на экране, но
//! для буфера глубины ложится в тонкий слой у самого купола (порядок дальних склонов при этом
//! сохраняется). Внутри старой карты и ближе купола землю рисует сама карта — там дальние
//! участки прячутся (вершины уходят под землю, остаток режет фрагментный шейдер).

use crate::graphics::SurfaceMaterial;
use crate::level::Mat;
use bevy::asset::RenderAssetUsages;
use bevy::camera::primitives::{Aabb, Frustum};
use bevy::camera::visibility::NoFrustumCulling;
use bevy::light::NotShadowCaster;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use bevy::tasks::{AsyncComputeTaskPool, Task, block_on, futures_lite::future};
use std::collections::{HashMap, HashSet};

/// Сторона самого мелкого участка, м, и клеток на сторону (клетка 2 м).
const LEAF: f32 = 128.0;
const CELLS: usize = 64;
/// Уровней квадродерева: корень — 128 м × 2¹⁰ ≈ 131 км.
const LEVELS: u8 = 10;
/// Угол корня (мир): от −65,5 км по X, от −57,3 км по Z (суша — на юг, +Z).
const ORIGIN: Vec2 = Vec2::new(-65536.0, -57344.0);
/// Участок делится, пока камера ближе `SPLIT` его сторон: клетка выходит на экране не крупнее
/// нескольких точек.
const SPLIT: f32 = 2.6;
/// Дальше этого земли нет (как у панорамы: луч кончался на 42 км).
pub const FAR_RADIUS: f32 = 44000.0;
/// Участки до этого уровня рисуются фотоматериалом, дальше — дешёвой раскраской.
const PHOTO_LEVELS: u8 = 3;
/// Тени отбрасывают только ближние участки.
const SHADOW_LEVELS: u8 = 1;
/// Сколько участков строится одновременно.
const MAX_TASKS: usize = 6;
/// Сколько построенных участков держим про запас (вернулся — не строим заново).
const CACHE: usize = 900;

pub struct FarTerrainPlugin;

impl Plugin for FarTerrainPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, (sync_setting, drive, cull).chain());
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Key {
    level: u8,
    ix: i32,
    iz: i32,
}

impl Key {
    fn size(self) -> f32 {
        LEAF * (1u32 << self.level) as f32
    }
    fn min(self) -> Vec2 {
        ORIGIN + Vec2::new(self.ix as f32, self.iz as f32) * self.size()
    }
    fn center(self) -> Vec2 {
        self.min() + Vec2::splat(self.size() * 0.5)
    }
    /// Шаг сетки участка, м.
    fn spacing(self) -> f32 {
        self.size() / CELLS as f32
    }
    /// Пересекаются ли участки (один внутри другого).
    fn overlaps(self, o: Key) -> bool {
        let (a0, a1) = (self.min(), self.min() + Vec2::splat(self.size()));
        let (b0, b1) = (o.min(), o.min() + Vec2::splat(o.size()));
        a0.x < b1.x && b0.x < a1.x && a0.y < b1.y && b0.y < a1.y
    }
    fn children(self) -> [Key; 4] {
        let l = self.level - 1;
        let (x, z) = (self.ix * 2, self.iz * 2);
        [Key { level: l, ix: x, iz: z }, Key { level: l, ix: x + 1, iz: z }, Key { level: l, ix: x, iz: z + 1 }, Key { level: l, ix: x + 1, iz: z + 1 }]
    }
}

/// Расстояние по горизонтали от точки до участка.
fn rect_distance(p: Vec2, k: Key) -> f32 {
    let (a, b) = (k.min(), k.min() + Vec2::splat(k.size()));
    let d = (a - p).max(p - b).max(Vec2::ZERO);
    d.length()
}

/// Прямоугольник старой карты (там землю рисует сама карта): xmin, xmax, zmin, zmax.
pub fn map_rect() -> Vec4 {
    let h = crate::level::WORLD_HALF;
    Vec4::new(-h, h, -h, crate::level::mountains::MESH_SOUTH)
}

/// Какие участки рисовать, если камера в `eye` и купол неба — в `dome` от неё.
fn select(eye: Vec3, dome: f32, (radius, split): (f32, f32), out: &mut Vec<Key>) {
    let rect = map_rect();
    let p = Vec2::new(eye.x, eye.z);
    // Над горами камера высоко — подробность считаем и по высоте над землёй под ней.
    let lift = (eye.y - crate::level::height_at(eye.x, eye.z)).max(0.0);
    let mut stack = vec![Key { level: LEVELS, ix: 0, iz: 0 }];
    while let Some(k) = stack.pop() {
        let d = rect_distance(p, k);
        if d > radius {
            continue;
        }
        // Участок целиком внутри старой карты и целиком ближе купола: там своя земля.
        let (a, b) = (k.min(), k.min() + Vec2::splat(k.size()));
        let inside = a.x > rect.x + 8.0 && b.x < rect.y - 8.0 && a.y > rect.z + 8.0 && b.y < rect.w - 8.0;
        if inside && within_dome(eye, a, b, dome - 40.0) {
            continue;
        }
        let dd = (d * d + lift * lift).sqrt();
        if k.level > 0 && dd < split * k.size() {
            stack.extend(k.children());
        } else {
            out.push(k);
        }
    }
}

/// Весь участок [a, b] ближе `r` к глазу — по расстоянию в пространстве, не по карте: с высоты
/// (или с горы над долиной) земля под ногами дальше купола неба, и там, где своя земля карты
/// уже за куполом, дальний участок нужен, иначе в земле дыра с небом.
fn within_dome(eye: Vec3, a: Vec2, b: Vec2, r: f32) -> bool {
    let p = Vec2::new(eye.x, eye.z);
    let flat = (a - p).abs().max((b - p).abs()).length();
    if flat >= r {
        return false;
    }
    // Высоты участка по сетке 5×5 с запасом: склон между узлами круче не уходит.
    let (mut lo, mut hi) = (f32::MAX, f32::MIN);
    for j in 0..5 {
        for i in 0..5 {
            let q = a + (b - a) * Vec2::new(i as f32, j as f32) / 4.0;
            let h = crate::level::height_at(q.x, q.y).max(crate::level::WATER_Y - 60.0);
            lo = lo.min(h);
            hi = hi.max(h);
        }
    }
    let up = (eye.y - (lo - 40.0)).abs().max((hi + 40.0 - eye.y).abs());
    flat * flat + up * up < r * r
}

struct Built {
    mesh: Handle<Mesh>,
    entity: Option<Entity>,
    /// Нижняя и верхняя высота участка (для отсечения за краем кадра).
    span: (f32, f32),
}

#[derive(Resource, Default)]
struct FarTerrain {
    built: HashMap<Key, Built>,
    tasks: HashMap<Key, Task<Mesh>>,
    shown: HashSet<Key>,
    photo: Option<Handle<SurfaceMaterial>>,
    plain: Option<Handle<SurfaceMaterial>>,
    /// Где была камера при последнем выборе участков.
    eye: Vec3,
    dome: f32,
    /// С каким SPLIT построены участки.
    split: f32,
}

/// Метка участка дальней земли (для отсечения по направлению взгляда).
#[derive(Component)]
struct FarChunk(Key, (f32, f32));

/// Флаги дальней земли для материала рельефа: x — 1 (вблизи, с фото) или 2 (вдали, без фото),
/// y — радиус купола неба (ближе внутри старой карты землю рисует карта), z — откуда начинать
/// поджимать глубину, w — длина пробега света в воздухе (в концах дымки уровня).
pub fn far_flags(mode: f32, dome: f32) -> Vec4 {
    Vec4::new(mode, dome, dome * 0.975, haze_path())
}

/// Длина пробега света в воздухе у моря — во столько раз больше конца дымки уровня (та
/// идёт по погоде): в ясный день даль прозрачна на десятки километров, в дымку и дождь горы
/// тонут быстрее.
fn haze_path() -> f32 {
    7.0
}

/// Насколько подробно рисовать: (дальность, делить участок ближе стольких его сторон,
/// уровней с фото, уровней с тенью).
/// На низких эффектах (слабые видеокарты) — до 16 км, участков втрое меньше, фото
/// только под ногами и без теней от дальней земли.
fn detail(settings: &crate::settings::Settings) -> (f32, f32, u8, u8) {
    if settings.effects == 0 { (16000.0, 1.4, 1, 0) } else { (FAR_RADIUS, SPLIT, PHOTO_LEVELS, SHADOW_LEVELS + 1) }
}

fn material(mode: f32, dome: f32) -> SurfaceMaterial {
    let mut m = crate::graphics::surface_material(Mat::Terrain);
    m.extension.far = far_flags(mode, dome);
    m.extension.far_rect = map_rect();
    // Дымку дальняя земля кладёт сама (своя воздушная перспектива вместо дымки края прорисовки).
    m.base.fog_enabled = false;
    m
}

#[allow(clippy::too_many_arguments)]
fn drive(
    mut commands: Commands,
    mut state: Local<FarTerrain>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut mats: ResMut<Assets<SurfaceMaterial>>,
    eyes: Query<(&GlobalTransform, &Camera), With<Camera3d>>,
    settings: Res<crate::settings::Settings>,
) {
    if !far_active() {
        // Выключили в настройках — убираем показанное (построенное остаётся в запасе).
        for b in state.built.values_mut() {
            if let Some(e) = b.entity.take() {
                commands.entity(e).despawn();
            }
        }
        state.shown.clear();
        state.eye = Vec3::splat(f32::MAX);
        return;
    }
    let Some(eye) = crate::graphics::active_camera(&eyes).map(|c| c.translation()) else { return };
    let dome = crate::graphics::sky_dome_radius(&settings);
    // Материалы — один раз; радиус купола меняется вместе с настройками.
    if state.photo.is_none() {
        state.photo = Some(mats.add(material(1.0, dome)));
        state.plain = Some(mats.add(material(2.0, dome)));
        state.dome = dome;
    } else if (state.dome - dome).abs() > 0.5 {
        for (h, mode) in [(state.photo.clone().unwrap(), 1.0), (state.plain.clone().unwrap(), 2.0)] {
            if let Some(mut m) = mats.get_mut(&h) {
                m.extension.far = far_flags(mode, dome);
            }
        }
        if (state.dome - dome).abs() > 0.5 {
            state.eye = Vec3::splat(f32::MAX);
        }
        state.dome = dome;
    }
    let (radius, split, photo_levels, shadow_levels) = detail(&settings);
    // Морф участков рассчитан на свой SPLIT: сменился — строим заново.
    if (state.split - split).abs() > 1e-3 {
        for (_, b) in state.built.drain() {
            if let Some(e) = b.entity {
                commands.entity(e).despawn();
            }
        }
        state.tasks.clear();
        state.shown.clear();
        state.split = split;
        state.eye = Vec3::splat(f32::MAX);
    }

    // Готовые участки забираем.
    let ready: Vec<(Key, Mesh)> = state.tasks.iter_mut().filter_map(|(k, t)| block_on(future::poll_once(t)).map(|m| (*k, m))).collect();
    let mut done = Vec::new();
    for (k, m) in ready {
        state.tasks.remove(&k);
        let span = height_span(&m);
        let h = meshes.add(m);
        state.built.insert(k, Built { mesh: h, entity: None, span });
        done.push(k);
    }

    // Выбор участков — когда камера сдвинулась или что-то достроилось.
    if eye.distance(state.eye) < 3.0 && done.is_empty() && state.tasks.is_empty() {
        return;
    }
    if eye.distance(state.eye) >= 3.0 {
        state.eye = eye;
    }
    let mut want = Vec::new();
    select(eye, dome, (radius, split), &mut want);
    let p = Vec2::new(eye.x, eye.z);
    // Недостающие — в работу, ближние и крупные (дальние уровни видны сразу) — первыми.
    let mut missing: Vec<Key> = want.iter().copied().filter(|k| !state.built.contains_key(k) && !state.tasks.contains_key(k)).collect();
    missing.sort_by(|a, b| (rect_distance(p, *a) / a.size()).total_cmp(&(rect_distance(p, *b) / b.size())));
    let pool = AsyncComputeTaskPool::get();
    for k in missing.into_iter().take(MAX_TASKS.saturating_sub(state.tasks.len())) {
        state.tasks.insert(k, pool.spawn(async move { chunk_mesh(k, split) }));
    }
    // Что показывать: готовые нужные, а вместо ещё не готовых — то, что уже стояло на их месте.
    let mut show: HashSet<Key> = want.iter().copied().filter(|k| state.built.contains_key(k)).collect();
    let pending: Vec<Key> = want.iter().copied().filter(|k| !state.built.contains_key(k)).collect();
    if !pending.is_empty() {
        for &old in &state.shown {
            if !show.contains(&old) && pending.iter().any(|k| k.overlaps(old)) {
                show.insert(old);
            }
        }
        // Пока старый участок стоит вместо недостроенных, уже готовые внутри него не показываем:
        // замена — разом, иначе два слоя земли разной подробности торчат друг из друга стенками.
        let kept: Vec<Key> = show.iter().copied().filter(|k| !want.contains(k)).collect();
        show.retain(|k| !want.contains(k) || !kept.iter().any(|o| o.overlaps(*k)));
    }
    // Убираем лишнее, ставим новое.
    let photo = state.photo.clone().unwrap();
    let plain = state.plain.clone().unwrap();
    let gone: Vec<Key> = state.shown.difference(&show).copied().collect();
    for k in gone {
        if let Some(b) = state.built.get_mut(&k)
            && let Some(e) = b.entity.take()
        {
            commands.entity(e).despawn();
        }
    }
    for &k in &show {
        let Some(b) = state.built.get_mut(&k) else { continue };
        if b.entity.is_some() {
            continue;
        }
        let c = k.center();
        let mat = if k.level < photo_levels { photo.clone() } else { plain.clone() };
        let mut e = commands.spawn((Mesh3d(b.mesh.clone()), MeshMaterial3d(mat), Transform::from_xyz(c.x, 0.0, c.y), NoFrustumCulling, FarChunk(k, b.span), Name::new("Дальняя земля")));
        if k.level >= shadow_levels {
            e.insert(NotShadowCaster);
        }
        b.entity = Some(e.id());
    }
    state.shown = show;
    // Запас построенных участков не бесконечный: дальние лишние выбрасываем.
    if state.built.len() > CACHE {
        let mut spare: Vec<(Key, f32)> = state.built.iter().filter(|(k, b)| b.entity.is_none() && !state.shown.contains(k)).map(|(k, _)| (*k, rect_distance(p, *k) / k.size())).collect();
        spare.sort_by(|a, b| b.1.total_cmp(&a.1));
        let extra = state.built.len() - CACHE;
        for (k, _) in spare.into_iter().take(extra) {
            if let Some(b) = state.built.remove(&k) {
                meshes.remove(&b.mesh);
            }
        }
    }
}

/// Участки за спиной не рисуем (отсечение камеры тут не помогает: её дальность — край
/// прорисовки, а дальняя земля на десятки километров дальше).
fn cull(eyes: Query<(&Camera, &Frustum), With<Camera3d>>, mut chunks: Query<(&FarChunk, &mut Visibility)>) {
    let Some((_, frustum)) = eyes.iter().find(|(c, _)| c.is_active) else { return };
    for (c, mut v) in &mut chunks {
        let want = if chunk_in_view(frustum, c.0, c.1) { Visibility::Inherited } else { Visibility::Hidden };
        if *v != want {
            *v = want;
        }
    }
}

/// Виден ли участок (рамка по его высотам) в кадре — без дальней плоскости камеры. Раньше
/// отсекали конусом по горизонтали, и при взгляде вниз с высоты пропадали участки по углам
/// кадра и за спиной: в земле была дыра с куполом неба.
fn chunk_in_view(frustum: &Frustum, k: Key, (lo, hi): (f32, f32)) -> bool {
    let (a, b) = (k.min(), k.min() + Vec2::splat(k.size()));
    // Запас снизу — на погружение под старую карту и морф к грубой сетке.
    let aabb = Aabb::from_min_max(Vec3::new(a.x, lo - 450.0, a.y), Vec3::new(b.x, hi + 60.0, b.y));
    frustum.intersects_obb(&aabb, &bevy::math::Affine3A::IDENTITY, true, false)
}


/// Нижняя и верхняя высота вершин меша (юбки участка — тоже).
fn height_span(m: &Mesh) -> (f32, f32) {
    let Some(bevy::mesh::VertexAttributeValues::Float32x3(p)) = m.attribute(Mesh::ATTRIBUTE_POSITION) else { return (-1.0e4, 1.0e4) };
    p.iter().fold((f32::MAX, f32::MIN), |(lo, hi), v| (lo.min(v[1]), hi.max(v[1])))
}

/// `MRPG_FAR=0` выключает дальнюю землю (сравнить с прежней панорамой).
pub fn far_disabled() -> bool {
    static OFF: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *OFF.get_or_init(|| std::env::var("MRPG_FAR").is_ok_and(|v| v == "0"))
}

/// Включена ли дальняя земля в настройках («Горы до горизонта»; см. `sync_setting`).
static FAR_ON: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

fn sync_setting(settings: Res<crate::settings::Settings>) {
    FAR_ON.store(settings.far_land, std::sync::atomic::Ordering::Relaxed);
}

/// Включена ли дальняя земля на этом уровне.
pub fn far_active() -> bool {
    crate::level::active() == crate::level::LevelKind::Chersonesus && !far_disabled() && FAR_ON.load(std::sync::atomic::Ordering::Relaxed)
}

/// Откуда светит низкое солнце утром и вечером (world_clock: +X — восток, −Z — север;
/// летом восход и закат — чуть севернее востока и запада). По ним считается, закрыт ли
/// склон от солнца горами; днём солнце высоко, и тень дают сами склоны.
const SUN_WEST: Vec2 = Vec2::new(-0.971, -0.239);
const SUN_EAST: Vec2 = Vec2::new(0.971, -0.239);
/// Узлов сетки горизонта на сторону участка (между ними — по билинейной).
const HZ_GRID: usize = 9;

/// Угол горизонта (рад) из точки `p` высоты `y` в сторону `dir`: насколько высоко над ней
/// встают горы. Шаги растут от шага сетки до ~25 км.
pub fn horizon(p: Vec2, y: f32, dir: Vec2, s: f32) -> f32 {
    let mut best = -0.08f32;
    let mut t = (s * 2.0).max(6.0);
    while t < 25000.0 {
        let q = p + dir * t;
        let h = crate::level::height_lod(q.x, q.y, t * 0.08).max(crate::level::WATER_Y);
        best = best.max(((h - y) / t).atan());
        t *= 1.4;
    }
    best
}

/// Высота дальней земли. Дно открытого моря (дальше карты глубин воды) поднято под самую
/// воду: вдали его рисуют гладью (surface.wesl), а вода там непрозрачна. Ближе дно — настоящее:
/// сквозь воду у берега видно отмели, как на самой карте.
fn far_height(x: f32, z: f32, s: f32) -> f32 {
    let h = crate::level::height_lod(x, z, s);
    let r = map_rect();
    let out = (r.x - x).max(x - r.y).max(r.z - z).max(z - r.w);
    // Пока море — в карте глубин воды (water.rs, до 3,6 км), дно настоящее.
    let t = ((out - 2300.0) / 400.0).clamp(0.0, 1.0);
    let k = t * t * (3.0 - 2.0 * t);
    h + (h.max(crate::level::WATER_Y - 2.0) - h) * k
}

/// Затенённость складки рельефа вокруг точки (0..1 — доля от 1,25): насколько земля вокруг
/// выше неё (кулуар, лощина — темнее) или ниже (гребень — чуть светлее), в двух масштабах.
fn cavity(p: Vec2, y: f32, s: f32) -> f32 {
    let mut c = 0.0;
    for r in [(s * 4.0).max(30.0), (s * 16.0).max(120.0)] {
        let mut m = 0.0;
        for k in 0..8 {
            let a = k as f32 * std::f32::consts::FRAC_PI_4 + 0.3;
            let q = p + Vec2::new(a.cos(), a.sin()) * r;
            m += crate::level::height_lod(q.x, q.y, r * 0.25).max(crate::level::WATER_Y);
        }
        c += (m / 8.0 - y) / r;
    }
    let shade = 1.0 - 0.55 * (c * 1.4).clamp(0.0, 1.0) + 0.15 * (-c * 1.4).clamp(0.0, 1.0);
    shade / 1.25
}

/// Меш участка: сетка (CELLS+1)² узлов по аналитической высоте, нормали по соседям и «юбка»
/// по краю (стенка вниз): на стыке участков разной подробности не видно щелей.
fn chunk_mesh(k: Key, split: f32) -> Mesh {
    let n = CELLS + 1;
    let s = k.spacing();
    let o = k.min();
    let c = k.center();
    // Высоты с каймой в один узел — для нормалей на краю.
    let w = n + 2;
    let mut h = vec![0.0f32; w * w];
    for j in 0..w {
        for i in 0..w {
            let x = o.x + (i as f32 - 1.0) * s;
            let z = o.y + (j as f32 - 1.0) * s;
            // Дно моря — под самой водой: вдали его рисуют гладью (surface.wesl), а вблизи
            // за краем карты вода открытого моря непрозрачна.
            h[j * w + i] = far_height(x, z, s);
        }
    }
    let at = |i: usize, j: usize| h[(j + 1) * w + (i + 1)];
    // Горизонт к вечернему и утреннему солнцу — на редкой сетке: по нему склоны и подножия
    // уходят в тень гор раньше вершин (surface.wesl).
    let g = (CELLS / (HZ_GRID - 1)) as f32;
    let mut hz = vec![Vec2::ZERO; HZ_GRID * HZ_GRID];
    let mut cav = vec![1.0f32; HZ_GRID * HZ_GRID];
    for gj in 0..HZ_GRID {
        for gi in 0..HZ_GRID {
            let (i, j) = ((gi as f32 * g) as usize, (gj as f32 * g) as usize);
            let p = Vec2::new(o.x + i as f32 * s, o.y + j as f32 * s);
            let y = at(i, j) + 1.0;
            hz[gj * HZ_GRID + gi] = Vec2::new(horizon(p, y, SUN_WEST, s), horizon(p, y, SUN_EAST, s));
            cav[gj * HZ_GRID + gi] = cavity(p, y - 1.0, s);
        }
    }
    let hz_at = |i: usize, j: usize| {
        let (fx, fz) = (i as f32 / g, j as f32 / g);
        let (gi, gj) = ((fx as usize).min(HZ_GRID - 2), (fz as usize).min(HZ_GRID - 2));
        let (tx, tz) = (fx - gi as f32, fz - gj as f32);
        let a = hz[gj * HZ_GRID + gi].lerp(hz[gj * HZ_GRID + gi + 1], tx);
        let b = hz[(gj + 1) * HZ_GRID + gi].lerp(hz[(gj + 1) * HZ_GRID + gi + 1], tx);
        a.lerp(b, tz)
    };
    let cav_at = |i: usize, j: usize| {
        let (fx, fz) = (i as f32 / g, j as f32 / g);
        let (gi, gj) = ((fx as usize).min(HZ_GRID - 2), (fz as usize).min(HZ_GRID - 2));
        let (tx, tz) = (fx - gi as f32, fz - gj as f32);
        let l = |a: f32, b: f32, t: f32| a + (b - a) * t;
        let a = l(cav[gj * HZ_GRID + gi], cav[gj * HZ_GRID + gi + 1], tx);
        let b = l(cav[(gj + 1) * HZ_GRID + gi], cav[(gj + 1) * HZ_GRID + gi + 1], tx);
        l(a, b, tz)
    };
    // Морф к участку на уровень грубее (как в CDLOD): у дальнего края своей дальности узлы
    // плавно встают на его сетку (чётные — на его высоты, нечётные — на его рёбра), и на стыке
    // с грубым соседом нет ни щели, ни стенки «юбки» с растянутой текстурой.
    let half = CELLS / 2;
    let mut ch = vec![0.0f32; (half + 1) * (half + 1)];
    for cj in 0..=half {
        for ci in 0..=half {
            let (x, z) = (o.x + (ci * 2) as f32 * s, o.y + (cj * 2) as f32 * s);
            ch[cj * (half + 1) + ci] = far_height(x, z, s * 2.0);
        }
    }
    let cat = |ci: usize, cj: usize| ch[cj * (half + 1) + ci];
    let coarse = |i: usize, j: usize| -> f32 {
        let (ci, cj) = (i / 2, j / 2);
        match (i % 2, j % 2) {
            (0, 0) => cat(ci, cj),
            (1, 0) => 0.5 * (cat(ci, cj) + cat(ci + 1, cj)),
            (0, 1) => 0.5 * (cat(ci, cj) + cat(ci, cj + 1)),
            _ => {
                // Середина клетки — на её диагонали (выбор диагонали — как у грубого участка).
                let (a, b, c2, d) = (cat(ci, cj), cat(ci + 1, cj), cat(ci + 1, cj + 1), cat(ci, cj + 1));
                if (a - c2).abs() <= (b - d).abs() { 0.5 * (a + c2) } else { 0.5 * (b + d) }
            }
        }
    };
    let mut col = Vec::with_capacity(n * n + 4 * n);
    let mut uv_b = Vec::with_capacity(n * n + 4 * n);
    let mut pos = Vec::with_capacity(n * n + 4 * n);
    let mut nrm = Vec::with_capacity(n * n + 4 * n);
    let mut uv = Vec::with_capacity(n * n + 4 * n);
    for j in 0..n {
        for i in 0..n {
            let x = o.x + i as f32 * s;
            let z = o.y + j as f32 * s;
            let y = at(i, j);
            let (l, r) = (h[(j + 1) * w + i], h[(j + 1) * w + i + 2]);
            let (d, u) = (h[j * w + i + 1], h[(j + 2) * w + i + 1]);
            let nn = Vec3::new(l - r, 2.0 * s, d - u).normalize();
            pos.push([x - c.x, y, z - c.y]);
            nrm.push(nn.to_array());
            // UV: x — густота леса (её же берёт лес вокруг игрока), y — шаг сетки.
            let slope = 1.0 - nn.y;
            // В дробной части y — затенённость складок (кулуары темнее, гребни светлее).
            uv.push([crate::level::mountains::forest(x, z, y, slope), s + cav_at(i, j) * 0.98]);
            // Цвет вершины шейдер берёт только здесь: x — насколько сдвинуть узел к сетке
            // грубого участка, y — во сколько сторон участка камера делит участки (SPLIT).
            col.push([coarse(i, j) - y, split, 0.0, 1.0]);
            // Второй UV: углы горизонта / 4 (x меньше 0,5 — шейдер берёт из uv_b.x ещё и
            // номер варианта текстуры, у земли он должен остаться нулём).
            let hv = hz_at(i, j) * 0.25;
            uv_b.push([hv.x, hv.y]);
        }
    }
    let mut idx: Vec<u32> = Vec::with_capacity(CELLS * CELLS * 6 + 4 * CELLS * 6);
    let id = |i: usize, j: usize| (j * n + i) as u32;
    for j in 0..CELLS {
        for i in 0..CELLS {
            let (a, b, cc, d) = (id(i, j), id(i + 1, j), id(i + 1, j + 1), id(i, j + 1));
            // Диагональ — между ближайшими по высоте углами (меньше «пилы» на склонах).
            if (at(i, j) - at(i + 1, j + 1)).abs() <= (at(i + 1, j) - at(i, j + 1)).abs() {
                idx.extend_from_slice(&[a, cc, b, a, d, cc]);
            } else {
                idx.extend_from_slice(&[a, d, b, b, d, cc]);
            }
        }
    }
    // Юбка: по каждому краю — копия узлов ниже на пару шагов сетки.
    let drop = s * 2.0 + 4.0;
    let edges: [Vec<(usize, usize)>; 4] = [
        (0..n).map(|i| (i, 0)).collect(),
        (0..n).map(|j| (CELLS, j)).collect(),
        (0..n).rev().map(|i| (i, CELLS)).collect(),
        (0..n).rev().map(|j| (0, j)).collect(),
    ];
    // Нормаль юбки — наружу по горизонтали: шейдер красит её скалой с боковой проекцией (с
    // нормалью верха это был луг, растянутый по стенке полосами).
    let outs = [[0.0, 0.0, -1.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [-1.0, 0.0, 0.0f32]];
    for (edge, out_n) in edges.into_iter().zip(outs) {
        let base = pos.len() as u32;
        for &(i, j) in &edge {
            let v = id(i, j) as usize;
            let p = pos[v];
            pos.push([p[0], p[1] - drop, p[2]]);
            nrm.push(out_n);
            uv.push(uv[v]);
            uv_b.push(uv_b[v]);
            col.push(col[v]);
        }
        for t in 0..edge.len() - 1 {
            let (a, b) = (id(edge[t].0, edge[t].1), id(edge[t + 1].0, edge[t + 1].1));
            let (a2, b2) = (base + t as u32, base + t as u32 + 1);
            // Видна с обеих сторон (с какой — зависит от того, ниже сосед или выше).
            idx.extend_from_slice(&[a, a2, b, b, a2, b2, a, b, a2, b, b2, a2]);
        }
    }
    Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD)
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, pos)
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, nrm)
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uv)
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_1, uv_b)
        .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, col)
        .with_inserted_indices(Indices::U32(idx))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Участки покрывают землю вокруг камеры без дыр: каждая точка в пределах дальности
    /// попадает ровно в один участок (или в старую карту ближе купола).
    #[test]
    fn selection_covers_without_overlap() {
        for eye in [Vec3::new(0.0, 30.0, 0.0), Vec3::new(-204.0, 50.0, 509.0), Vec3::new(7000.0, 4000.0, 9000.0)] {
            let mut keys = Vec::new();
            select(eye, 900.0, (FAR_RADIUS, SPLIT), &mut keys);
            assert!(keys.len() > 20 && keys.len() < 1500, "участков {}", keys.len());
            for a in 0..keys.len() {
                for b in a + 1..keys.len() {
                    assert!(!keys[a].overlaps(keys[b]), "{:?} и {:?} пересекаются", keys[a], keys[b]);
                }
            }
            let rect = map_rect();
            for (dx, dz) in [(0.0, 1500.0), (3000.0, 9000.0), (-12000.0, 15000.0), (100.0, -2000.0)] {
                let q = Vec2::new(eye.x + dx, eye.z + dz);
                let inside = q.x > rect.x && q.x < rect.y && q.y > rect.z && q.y < rect.w && q.distance(Vec2::new(eye.x, eye.z)) < 800.0;
                let n = keys.iter().filter(|k| {
                    let (a, b) = (k.min(), k.min() + Vec2::splat(k.size()));
                    q.x >= a.x && q.x < b.x && q.y >= a.y && q.y < b.y
                }).count();
                assert!(inside || n == 1, "точка {q:?} в {n} участках");
            }
        }
    }

    /// Взгляд вниз с высоты не теряет участков по углам кадра и за спиной.
    #[test]
    fn looking_down_keeps_chunks_behind() {
        let proj = PerspectiveProjection { fov: 60f32.to_radians(), aspect_ratio: 16.0 / 9.0, far: 350.0, ..default() };
        let eye = Transform::from_xyz(400.0, 450.0, 600.0).looking_at(Vec3::new(400.0, 0.0, 450.0), Vec3::Y);
        let frustum = bevy::camera::CameraProjection::compute_frustum(&proj, &GlobalTransform::from(eye));
        // Угол кадра снизу: чуть за спиной и сбоку, в 300 м от камеры по горизонтали.
        let leaf = |x: f32, z: f32| Key { level: 0, ix: ((x - ORIGIN.x) / LEAF).floor() as i32, iz: ((z - ORIGIN.y) / LEAF).floor() as i32 };
        let k = leaf(660.0, 650.0);
        assert!(chunk_in_view(&frustum, k, (0.0, 20.0)));
        // Далеко за спиной — нет.
        let back = leaf(400.0, 1600.0);
        assert!(!chunk_in_view(&frustum, back, (0.0, 20.0)));
    }

    /// Меш участка конечен (NaN в вершине прячет весь меш).
    #[test]
    fn chunk_mesh_is_finite() {
        for k in [Key { level: 0, ix: 512, iz: 520 }, Key { level: 4, ix: 33, iz: 34 }, Key { level: 9, ix: 1, iz: 1 }] {
            let m = chunk_mesh(k, SPLIT);
            let Some(bevy::mesh::VertexAttributeValues::Float32x3(p)) = m.attribute(Mesh::ATTRIBUTE_POSITION) else { panic!() };
            assert!(p.iter().all(|v| v.iter().all(|c| c.is_finite())));
        }
    }
}

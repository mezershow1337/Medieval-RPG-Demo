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
use bevy::math::Vec3A;
use bevy::mesh::{Indices, PrimitiveTopology, VertexAttributeValues};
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
    /// Рамка того, что рисуется (для отсева закрытого на видеокарте).
    drawn: Aabb,
}

#[derive(Resource, Default)]
struct FarTerrain {
    built: HashMap<Key, Built>,
    tasks: HashMap<Key, Task<Mesh>>,
    /// Показанные участки, построенные по прежнему куполу неба: стоят, пока не готова замена.
    stale: HashSet<Key>,
    shown: HashSet<Key>,
    photo: Option<Handle<SurfaceMaterial>>,
    plain: Option<Handle<SurfaceMaterial>>,
    /// Где была камера при последнем выборе участков.
    eye: Vec3,
    dome: f32,
    /// С каким SPLIT и куполом неба (упрощение внутри карты, `tolerance`) построены участки.
    split: f32,
    mesh_dome: f32,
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
        PENDING.store(0, std::sync::atomic::Ordering::Relaxed);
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
        state.eye = Vec3::splat(f32::MAX);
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
        state.stale.clear();
        state.split = split;
        state.mesh_dome = dome;
        state.eye = Vec3::splat(f32::MAX);
    }
    // Упрощение участков внутри карты рассчитано на купол неба (`tolerance`): сменился — они
    // перестраиваются, а пока стоят прежние (не показанные — сразу долой).
    if (state.mesh_dome - dome).abs() > 0.5 {
        let inside: Vec<Key> = state.built.keys().copied().filter(|k| inside_map(*k)).collect();
        for k in inside {
            if state.built[&k].entity.is_some() {
                state.stale.insert(k);
            } else if let Some(b) = state.built.remove(&k) {
                meshes.remove(&b.mesh);
            }
        }
        state.tasks.retain(|k, _| !inside_map(*k));
        state.mesh_dome = dome;
        state.eye = Vec3::splat(f32::MAX);
    }

    // Готовые участки забираем.
    let ready: Vec<(Key, Mesh)> = state.tasks.iter_mut().filter_map(|(k, t)| block_on(future::poll_once(t)).map(|m| (*k, m))).collect();
    let mut done = Vec::new();
    for (k, m) in ready {
        state.tasks.remove(&k);
        let (span, drawn) = (height_span(&m), drawn_box(&m, k.spacing()));
        let h = meshes.add(m);
        // Замена участку по прежнему куполу: старый меш долой, новый ставится ниже в этом же кадре.
        if let Some(old) = state.built.insert(k, Built { mesh: h, entity: None, span, drawn }) {
            if let Some(e) = old.entity {
                commands.entity(e).despawn();
            }
            meshes.remove(&old.mesh);
        }
        state.stale.remove(&k);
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
    let mut missing: Vec<Key> =
        want.iter().copied().filter(|k| (!state.built.contains_key(k) || state.stale.contains(k)) && !state.tasks.contains_key(k)).collect();
    missing.sort_by(|a, b| (rect_distance(p, *a) / a.size()).total_cmp(&(rect_distance(p, *b) / b.size())));
    let pool = AsyncComputeTaskPool::get();
    for k in missing.into_iter().take(MAX_TASKS.saturating_sub(state.tasks.len())) {
        state.tasks.insert(k, pool.spawn(async move { chunk_mesh(k, split, dome) }));
    }
    // Что показывать: готовые нужные, а вместо ещё не готовых — то, что уже стояло на их месте.
    let mut show: HashSet<Key> = want.iter().copied().filter(|k| state.built.contains_key(k)).collect();
    let pending: Vec<Key> = want.iter().copied().filter(|k| !state.built.contains_key(k)).collect();
    let stale = want.iter().filter(|k| state.stale.contains(k)).count();
    PENDING.store(pending.len() + stale, std::sync::atomic::Ordering::Relaxed);
    if !pending.is_empty() {
        debug!("дальняя земля: нужно {}, не построено {}, строится {}, построено {}", want.len(), pending.len(), state.tasks.len(), state.built.len());
    }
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
        let mut e = commands.spawn((
            Mesh3d(b.mesh.clone()),
            MeshMaterial3d(mat),
            Transform::from_xyz(c.x, 0.0, c.y),
            // Краем кадра не режется (`cull`), а закрытое — по рамке и расстоянию (bevy_shaders.rs).
            NoFrustumCulling,
            b.drawn,
            FarChunk(k, b.span),
            Name::new("Дальняя земля"),
        ));
        if k.level >= shadow_levels {
            e.insert(NotShadowCaster);
        }
        b.entity = Some(e.id());
    }
    state.shown = show;
    // Запас построенных участков не бесконечный: дальние лишние выбрасываем. Нужные сейчас — нет,
    // даже если пока не показаны (ждут, пока достроятся соседи под одним старым участком): иначе
    // их выбрасывало и строило заново по кругу, и на их месте так и стоял старый участок.
    if state.built.len() > CACHE {
        let wanted: HashSet<Key> = want.iter().copied().collect();
        let mut spare: Vec<(Key, f32)> = state
            .built
            .iter()
            .filter(|(k, b)| b.entity.is_none() && !state.shown.contains(k) && !wanted.contains(k))
            .map(|(k, _)| (*k, rect_distance(p, *k) / k.size()))
            .collect();
        spare.sort_by(|a, b| b.1.total_cmp(&a.1));
        let extra = state.built.len() - CACHE;
        for (k, _) in spare.into_iter().take(extra) {
            if let Some(b) = state.built.remove(&k) {
                meshes.remove(&b.mesh);
            }
            state.stale.remove(&k);
        }
    }
}

/// Сколько нужных участков для нынешнего места камеры ещё не построено.
static PENDING: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Достраиваются ли участки для нынешнего места камеры: пока да, на их месте стоят прежние
/// (другой подробности) или дыра — снимки ждут (`client::shot_tour`).
pub fn building() -> bool {
    PENDING.load(std::sync::atomic::Ordering::Relaxed) > 0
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


/// Участок для проверки видимости (`level::view_census`): имя, сдвиг меша и его постройка — меш,
/// каким его рисует surface_vertex.wesl, и его рамка.
#[cfg(test)]
pub type ViewChunk = (String, Vec3, Box<dyn Fn() -> (Mesh, Aabb) + Send + Sync>);

/// Участки, которые рисовались бы из `eye` (высокие настройки).
#[cfg(test)]
pub fn view_chunks(eye: Vec3, dome: f32) -> Vec<ViewChunk> {
    let mut keys = Vec::new();
    select(eye, dome, (FAR_RADIUS, SPLIT), &mut keys);
    let chunk = |k: Key| -> ViewChunk {
        let c = k.center();
        let at = Vec3::new(c.x, 0.0, c.y);
        let build = move || {
            let mut m = chunk_mesh(k, SPLIT, dome);
            let drawn = drawn_box(&m, k.spacing());
            let Some(VertexAttributeValues::Float32x4(col)) = m.remove_attribute(Mesh::ATTRIBUTE_COLOR) else { panic!("нет сдвига узлов") };
            let Some(VertexAttributeValues::Float32x3(pos)) = m.attribute_mut(Mesh::ATTRIBUTE_POSITION) else { panic!("нет узлов") };
            let r = map_rect();
            for (p, c) in pos.iter_mut().zip(&col) {
                let w = Vec3::from(*p) + at;
                let d = w.distance(eye);
                let range = c[1] * k.spacing() * 128.0;
                let t = ((d / range - 0.6) / 0.25).clamp(0.0, 1.0);
                p[1] += c[0] * t * t * (3.0 - 2.0 * t);
                if w.x > r.x - 3.0 && w.x < r.y + 3.0 && w.z > r.z - 3.0 && w.z < r.w + 3.0 && d < dome + 3.0 {
                    p[1] -= 0.3 + 0.15 * k.spacing();
                }
            }
            (m, drawn)
        };
        (format!("уровень {}", k.level), at, Box::new(build))
    };
    keys.into_iter().map(chunk).collect()
}

/// Спрятана ли точка дальней земли под старой картой (ближе купола неба), как `far_hidden` в
/// surface_vertex.wesl.
#[cfg(test)]
pub fn sunk(w: Vec3, eye: Vec3, dome: f32) -> bool {
    let r = map_rect();
    w.x > r.x && w.x < r.y && w.z > r.z && w.z < r.w && w.distance(eye) < dome
}

/// Нижняя и верхняя высота вершин меша (юбки участка — тоже).
fn height_span(m: &Mesh) -> (f32, f32) {
    let Some(VertexAttributeValues::Float32x3(p)) = m.attribute(Mesh::ATTRIBUTE_POSITION) else { return (-1.0e4, 1.0e4) };
    p.iter().fold((f32::MAX, f32::MIN), |(lo, hi), v| (lo.min(v[1]), hi.max(v[1])))
}

/// Рамка участка в осях меша: высоты узлов вместе с их сдвигом к грубой сетке (x цвета вершины) и
/// опусканием у края старой карты (surface_vertex.wesl). Ушедшее глубоко под старую карту не в
/// счёт: его закрывает её земля.
fn drawn_box(m: &Mesh, cell: f32) -> Aabb {
    let (Some(VertexAttributeValues::Float32x3(pos)), Some(VertexAttributeValues::Float32x4(col))) = (m.attribute(Mesh::ATTRIBUTE_POSITION), m.attribute(Mesh::ATTRIBUTE_COLOR)) else {
        return Aabb { center: Vec3A::ZERO, half_extents: Vec3A::INFINITY };
    };
    let (lo, hi) = pos.iter().zip(col).fold((Vec3::MAX, Vec3::MIN), |(lo, hi), (p, c)| {
        let p = Vec3::from(*p);
        (lo.min(p + Vec3::Y * c[0].min(0.0)), hi.max(p + Vec3::Y * c[0].max(0.0)))
    });
    Aabb::from_min_max(lo - Vec3::Y * (0.3 + 0.15 * cell), hi)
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
/// по краю (стенка вниз): на стыке участков разной подробности не видно щелей. Вдали ровные
/// места упрощаются (`simplify_grid`).
fn chunk_mesh(k: Key, split: f32, dome: f32) -> Mesh {
    chunk_mesh_with(k, split, simplify_on().then(|| tolerance(k, split, dome)).flatten())
}

/// Меш участка; `tol` — допуск упрощения (`tolerance`), `None` — полная сетка.
fn chunk_mesh_with(k: Key, split: f32, tol: Option<f32>) -> Mesh {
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
    let mut idx: Vec<u32> = Vec::with_capacity(CELLS * CELLS * 6 + 4 * CELLS * 12);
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
    // Вдали сетка через каждую CELLS-ю долю участка у горизонта ложится по нескольку
    // треугольников на точку экрана (особенно гладь моря и степь, видные почти вскользь), и
    // видеокарта красит каждую точку много раз. Ровные места упрощаем так, что и с самого
    // близкого расстояния, с которого видна земля участка, отличие меньше полпикселя
    // (`tolerance`, `simplify_grid`).
    let simplified = tol.and_then(|e| simplify_grid(&Grid { pos: &pos, nrm: &nrm, uv: &uv, uv_b: &uv_b, col: &col }, &idx, e));
    let compact = simplified.is_some();
    if let Some(simple) = simplified {
        idx = simple;
    }
    // Юбка: по каждому краю — копия узлов ниже на пару шагов сетки (узлы края упрощение не
    // убирает).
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
    if compact {
        // Только оставшиеся узлы, в порядке первого использования после перестановки
        // треугольников под кэш вершин видеокарты.
        let reordered = meshopt::optimize_vertex_cache(&idx, pos.len());
        let mut remap = vec![u32::MAX; pos.len()];
        let mut order: Vec<u32> = Vec::new();
        idx = reordered
            .iter()
            .map(|&v| {
                let r = &mut remap[v as usize];
                if *r == u32::MAX {
                    *r = order.len() as u32;
                    order.push(v);
                }
                *r
            })
            .collect();
        pos = take(&pos, &order);
        nrm = take(&nrm, &order);
        uv = take(&uv, &order);
        uv_b = take(&uv_b, &order);
        col = take(&col, &order);
    }
    Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD)
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, pos)
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, nrm)
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uv)
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_1, uv_b)
        .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, col)
        .with_inserted_indices(Indices::U32(idx))
}

/// Угол точки экрана (рад), по которому считается допуск упрощения: как у 4K с обзором 80° или
/// 1440p с обзором 55°. У 1080p с обзором 80° точка вдвое крупнее (0,00155), так что там
/// отличие и вовсе меньше четверти пикселя.
const PX_REF: f32 = 0.0008;
/// Допуски упрощения, кроме высоты. Нормаль (рад): от неё освещение, а у низкого солнца N·L
/// около 0,1 — 0,004 рад дают не больше 4 % яркости. Её вертикальная составляющая — отдельно и
/// строже: по крутизне шейдер резко (smoothstep шириной 0,1–0,3) меняет траву, голую землю,
/// скалу и снег, и с допуском 2° на склонах проступали пятна скалы в снегу. Ещё — густота леса,
/// затенённость складок (доля от 1) и углы горизонта (в единицах второго UV — угол / 4).
const NORMAL_TOL: f32 = 0.004;
const SLOPE_TOL: f32 = 0.001;
const FOREST_TOL: f32 = 0.02;
const CAVITY_TOL: f32 = 0.01;
const HORIZON_TOL: f32 = 0.001;

/// `MRPG_FAR_SIMPLIFY=0` — участки дальней земли без упрощения (сравнить картинку и замеры).
fn simplify_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !std::env::var("MRPG_FAR_SIMPLIFY").is_ok_and(|v| v.trim() == "0"))
}

/// Допуск высоты упрощённого участка, м, — полпикселя ([`crate::detail_lod::MAX_PX`]) при точке
/// [`PX_REF`] с самого близкого расстояния, с которого видна земля участка:
/// - участок уровня выше нулевого не делится, пока камера не ближе `split` его сторон
///   (`select`), а по прямой точка участка может быть ближе, если камера высоко над землёй под
///   собой, — берём вдвое ближе (камера до 0,87 этого расстояния над землёй);
/// - внутри старой карты дальняя земля видна только за куполом неба `dome` (ближе её отбрасывает
///   шейдер, `far_hidden` в surface.wesl), так что там упрощается и нулевой уровень.
///
/// `None` — не упрощать: нулевой уровень вне карты (камера бывает над ним вплотную) и участки
/// на краю карты (там узлы прячутся под её землю по одному, surface_vertex.wesl).
fn tolerance(k: Key, split: f32, dome: f32) -> Option<f32> {
    let lod = if k.level > 0 { 0.5 * split * k.size() } else { 0.0 };
    let near = if inside_map(k) {
        lod.max(dome - 3.0)
    } else if near_map(k) {
        0.0
    } else {
        lod
    };
    (near > 0.0).then(|| crate::detail_lod::MAX_PX * PX_REF * near)
}

/// Участок целиком внутри старой карты (с запасом: у края шейдер её землю не прячет).
fn inside_map(k: Key) -> bool {
    let r = map_rect();
    let (a, b) = (k.min(), k.min() + Vec2::splat(k.size()));
    a.x > r.x + 8.0 && b.x < r.y - 8.0 && a.y > r.z + 8.0 && b.y < r.w - 8.0
}

/// Задевает ли участок старую карту (с запасом на края, где узлы прячутся под её землю).
fn near_map(k: Key) -> bool {
    let r = map_rect();
    let m = 3.0 * k.spacing() + 8.0;
    let (a, b) = (k.min(), k.min() + Vec2::splat(k.size()));
    a.x < r.y + m && b.x > r.x - m && a.y < r.w + m && b.y > r.z - m
}

/// Узлы полной сетки участка и их атрибуты (как в меше).
struct Grid<'a> {
    pos: &'a [[f32; 3]],
    nrm: &'a [[f32; 3]],
    uv: &'a [[f32; 2]],
    uv_b: &'a [[f32; 2]],
    col: &'a [[f32; 4]],
}

impl Grid<'_> {
    /// Значения узла, которые видеокарта интерполирует по треугольнику: высота, нормаль, сдвиг
    /// морфа, густота леса, затенённость складок, углы горизонта.
    fn attrs(&self, v: u32) -> [f32; 9] {
        let v = v as usize;
        let (p, n) = (self.pos[v], self.nrm[v]);
        [p[1], n[0], n[1], n[2], self.col[v][0], self.uv[v][0], self.uv[v][1].fract(), self.uv_b[v][0], self.uv_b[v][1]]
    }
}

/// Значения в точке `q` (в шагах сетки от угла участка), интерполированные по тому из
/// треугольников `tris`, в который она попала; `None` — ни в один.
fn sample(g: &Grid, tris: &[[u32; 3]], q: Vec2) -> Option<[f32; 9]> {
    let n = CELLS + 1;
    let at = |v: u32| Vec2::new((v as usize % n) as f32, (v as usize / n) as f32);
    tris.iter().find_map(|t| {
        let (a, b, c) = (at(t[0]), at(t[1]), at(t[2]));
        let det = (b - a).perp_dot(c - a);
        let wb = (q - a).perp_dot(c - a) / det;
        let wc = (b - a).perp_dot(q - a) / det;
        let wa = 1.0 - wb - wc;
        (det.abs() > 1e-6 && wa >= -1e-4 && wb >= -1e-4 && wc >= -1e-4).then(|| {
            let (va, vb, vc) = (g.attrs(t[0]), g.attrs(t[1]), g.attrs(t[2]));
            std::array::from_fn(|k| wa * va[k] + wb * vb[k] + wc * vc[k])
        })
    })
}

/// Значения упрощённой сетки `got` отличаются от полной `want` не больше допусков: высота и
/// сдвиг морфа — `e` м, нормаль, лес, складки и горизонт — константы выше.
fn close(got: &[f32; 9], want: &[f32; 9], e: f32) -> bool {
    let (ng, nw) = (Vec3::new(got[1], got[2], got[3]).normalize_or_zero(), Vec3::new(want[1], want[2], want[3]).normalize_or_zero());
    (got[0] - want[0]).abs() <= e
        && ng.distance(nw) <= NORMAL_TOL
        && (ng.y - nw.y).abs() <= SLOPE_TOL
        && (got[4] - want[4]).abs() <= e
        && (got[5] - want[5]).abs() <= FOREST_TOL
        && (got[6] - want[6]).abs() <= CAVITY_TOL
        && (got[7] - want[7]).abs() <= HORIZON_TOL
        && (got[8] - want[8]).abs() <= HORIZON_TOL
}

/// Значения полной сетки (треугольники `full`) в точке `q`: в узле — его, между узлами — по
/// треугольнику клетки.
fn full_at(g: &Grid, full: &[u32], q: Vec2) -> Option<[f32; 9]> {
    let (i, j) = ((q.x as usize).min(CELLS - 1), (q.y as usize).min(CELLS - 1));
    let c = (j * CELLS + i) * 6;
    sample(g, &[[full[c], full[c + 1], full[c + 2]], [full[c + 3], full[c + 4], full[c + 5]]], q)
}

/// Укладываются ли треугольники `tris` блока 2×2 клетки с углом в узле (x, z) в допуски. Обе
/// сетки на блоке кусочно-линейны, так что их разность линейна на кусках общего разбиения и
/// больше всего в его вершинах: в узлах блока и там, где рёбра `tris` пересекают рёбра клеток
/// полной сетки (стороны и диагонали) — там и проверяем.
fn block_fits(g: &Grid, full: &[u32], tris: &[[u32; 3]], x: usize, z: usize, e: f32) -> bool {
    let n = CELLS + 1;
    let at = |v: u32| Vec2::new((v as usize % n) as f32, (v as usize / n) as f32);
    let mut cells: Vec<(Vec2, Vec2)> = Vec::with_capacity(16);
    for k in 0..3 {
        for m in 0..2 {
            let (u, v) = ((x + m) as f32, (z + k) as f32);
            cells.push((Vec2::new(u, v), Vec2::new(u + 1.0, v)));
            let (u, v) = ((x + k) as f32, (z + m) as f32);
            cells.push((Vec2::new(u, v), Vec2::new(u, v + 1.0)));
        }
    }
    for (ci, cj) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
        let c = ((z + cj) * CELLS + x + ci) * 6;
        let t = &full[c..c + 6];
        // Клетка — [a, cc, b, a, d, cc] (диагональ a–cc) или [a, d, b, b, d, cc] (b–d).
        let tl = ((z + cj + 1) * n + x + ci + 1) as u32;
        cells.push(if t[1] == tl { (at(t[0]), at(t[1])) } else { (at(t[2]), at(t[1])) });
    }
    let fits = |q: Vec2| match (sample(g, tris, q), full_at(g, full, q)) {
        (Some(got), Some(want)) => close(&got, &want, e),
        _ => false,
    };
    if !(0..9).all(|k| fits(Vec2::new((x + k % 3) as f32, (z + k / 3) as f32))) {
        return false;
    }
    // Пересечения внутри рёбер (на концах — узлы, они уже проверены).
    let inner = |t: f32| t > 1e-4 && t < 1.0 - 1e-4;
    tris.iter().all(|t| {
        (0..3).all(|k| {
            let (p, r) = (at(t[k]), at(t[(k + 1) % 3]) - at(t[k]));
            cells.iter().all(|&(q, q2)| {
                let s = q2 - q;
                let den = r.perp_dot(s);
                let (u, w) = ((q - p).perp_dot(s) / den, (q - p).perp_dot(r) / den);
                den.abs() < 1e-6 || !inner(u) || !inner(w) || fits(p + r * u)
            })
        })
    })
}

/// Упрощённая сетка участка (номера узлов полной `full`), если она хотя бы на 10 % меньше.
///
/// Блок 2×2 клетки, где плоскость по его четырём углам укладывается в допуски
/// (`block_fits`), рисуется двумя треугольниками вместо восьми. Узлы сторон блока на краю
/// участка и рядом с подробным соседом сохраняются, так что щелей нет ни внутри участка, ни с
/// соседними участками: в щель была бы видна юбка, а она скалой — тёмные точки на снегу. Такой
/// блок — веер из сохранённого узла стороны, а если он не в допусках — веер из середины блока;
/// не годится и он — блок остаётся подробным (и так до устойчивого состояния).
///
/// Крупнее двух клеток треугольники не делаем: вдали глубина сжимается по каждой вершине
/// (`far_clip` в surface_vertex.wesl), и середина большого треугольника выходит к камере
/// (на радиус × угол² / 8) — дно моря пробивало бы воду над ним.
fn simplify_grid(g: &Grid, full: &[u32], e: f32) -> Option<Vec<u32>> {
    const B: usize = CELLS / 2;
    let n = CELLS + 1;
    let id = |i: usize, j: usize| (j * n + i) as u32;
    // Углы блока и узлы на серединах его сторон: юг, восток, север, запад.
    let corners = |bi: usize, bj: usize| {
        let (x, z) = (bi * 2, bj * 2);
        [id(x, z), id(x + 2, z), id(x + 2, z + 2), id(x, z + 2)]
    };
    let sides = |bi: usize, bj: usize| {
        let (x, z) = (bi * 2, bj * 2);
        [id(x + 1, z), id(x + 2, z + 1), id(x + 1, z + 2), id(x, z + 1)]
    };
    // Два треугольника по диагонали через углы 0 и 2 (`diag`) или 1 и 3.
    let two = |bi: usize, bj: usize, diag: bool| {
        let c = corners(bi, bj);
        if diag {
            vec![[c[0], c[2], c[1]], [c[0], c[3], c[2]]]
        } else {
            vec![[c[0], c[3], c[1]], [c[1], c[3], c[2]]]
        }
    };
    // Обход блока по углам и сохранённым узлам сторон (`keep`).
    let ring = |bi: usize, bj: usize, keep: [bool; 4]| {
        let (c, s) = (corners(bi, bj), sides(bi, bj));
        let mut r = Vec::with_capacity(8);
        for k in 0..4 {
            r.push(c[k]);
            if keep[k] {
                r.push(s[k]);
            }
        }
        r
    };
    // Веер из середины блока.
    let fan = |bi: usize, bj: usize, keep: [bool; 4]| {
        let r = ring(bi, bj, keep);
        let m = id(bi * 2 + 1, bj * 2 + 1);
        (0..r.len()).map(|t| [m, r[(t + 1) % r.len()], r[t]]).collect::<Vec<_>>()
    };
    // Веер из первого сохранённого узла стороны: треугольников на два меньше.
    let poly = |bi: usize, bj: usize, keep: [bool; 4]| {
        let r = ring(bi, bj, keep);
        let a = (0..4).find(|&k| keep[k]).map_or(0, |k| r.iter().position(|&v| v == sides(bi, bj)[k]).unwrap_or(0));
        (1..r.len() - 1).map(|t| [r[a], r[(a + t + 1) % r.len()], r[(a + t) % r.len()]]).collect::<Vec<_>>()
    };
    // Диагональ — сначала как у участка на уровень грубее: к его сетке узлы приходят морфом.
    let coarse = |v: u32| g.pos[v as usize][1] + g.col[v as usize][0];
    let diag: Vec<Option<bool>> = (0..B * B)
        .map(|b| {
            let (bi, bj) = (b % B, b / B);
            let c = corners(bi, bj);
            let first = (coarse(c[0]) - coarse(c[2])).abs() <= (coarse(c[1]) - coarse(c[3])).abs();
            [first, !first].into_iter().find(|&d| block_fits(g, full, &two(bi, bj, d), bi * 2, bj * 2, e))
        })
        .collect();
    let mut merged: Vec<bool> = diag.iter().map(Option::is_some).collect();
    // Узел стороны `s` нужен: за ней край участка или подробный блок.
    let keep = |merged: &[bool], bi: usize, bj: usize| -> [bool; 4] {
        std::array::from_fn(|s| {
            let (i, j) = match s {
                0 => (bi as isize, bj as isize - 1),
                1 => (bi as isize + 1, bj as isize),
                2 => (bi as isize, bj as isize + 1),
                _ => (bi as isize - 1, bj as isize),
            };
            !(0..B as isize).contains(&i) || !(0..B as isize).contains(&j) || !merged[j as usize * B + i as usize]
        })
    };
    #[derive(Clone, Copy, PartialEq)]
    enum Form {
        Two,
        Poly,
        Fan,
        Full,
    }
    // Вид каждого упрощённого блока при его сохранённых узлах — запоминается: от прохода к
    // проходу они меняются лишь у соседей блоков, ставших подробными.
    let mut memo: Vec<Option<([bool; 4], Form)>> = vec![None; B * B];
    let mut fan_ok: Vec<Option<bool>> = vec![None; B * B];
    loop {
        let mut changed = false;
        for b in 0..B * B {
            let (bi, bj) = (b % B, b / B);
            if !merged[b] {
                continue;
            }
            let k = keep(&merged, bi, bj);
            if memo[b].is_some_and(|(mk, _)| mk == k) {
                continue;
            }
            let form = match k.iter().filter(|&&x| x).count() {
                0 => Form::Two,
                4 => Form::Full,
                _ if block_fits(g, full, &poly(bi, bj, k), bi * 2, bj * 2, e) => Form::Poly,
                // В веере из середины значения в узлах сторон те же, что у двух треугольников
                // (между углами), а сохранённые узлы точны, — так что он годится при любых
                // сохранённых, если годится со всеми.
                _ if *fan_ok[b].get_or_insert_with(|| block_fits(g, full, &fan(bi, bj, [true; 4]), bi * 2, bj * 2, e)) => Form::Fan,
                _ => Form::Full,
            };
            memo[b] = Some((k, form));
            if form == Form::Full {
                merged[b] = false;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    let mut out = Vec::with_capacity(full.len());
    for b in 0..B * B {
        let (bi, bj) = (b % B, b / B);
        let tris = match memo[b].filter(|_| merged[b]) {
            Some((_, Form::Two)) => two(bi, bj, diag[b].unwrap_or(true)),
            Some((k, Form::Poly)) => poly(bi, bj, k),
            Some((k, Form::Fan)) => fan(bi, bj, k),
            // Подробный блок: клетки полной сетки.
            _ => {
                for (ci, cj) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    let c = ((bj * 2 + cj) * CELLS + bi * 2 + ci) * 6;
                    out.extend_from_slice(&full[c..c + 6]);
                }
                continue;
            }
        };
        out.extend(tris.into_iter().flatten());
    }
    (out.len() * 10 <= full.len() * 9).then_some(out)
}

/// Значения `a` для узлов `order`.
fn take<T: Copy>(a: &[T], order: &[u32]) -> Vec<T> {
    order.iter().map(|&i| a[i as usize]).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Купол неба при средних настройках (дальность 350 м).
    const DOME: f32 = 315.0;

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
            let m = chunk_mesh(k, SPLIT, DOME);
            let Some(bevy::mesh::VertexAttributeValues::Float32x3(p)) = m.attribute(Mesh::ATTRIBUTE_POSITION) else { panic!() };
            assert!(p.iter().all(|v| v.iter().all(|c| c.is_finite())));
        }
    }

    /// Участок уровня `level`, накрывающий точку мира (x, z).
    fn key_at(level: u8, x: f32, z: f32) -> Key {
        let size = LEAF * (1u32 << level) as f32;
        Key { level, ix: ((x - ORIGIN.x) / size).floor() as i32, iz: ((z - ORIGIN.y) / size).floor() as i32 }
    }

    /// Полная сетка участка (узлы и треугольники без юбки).
    struct Full {
        pos: Vec<[f32; 3]>,
        nrm: Vec<[f32; 3]>,
        uv: Vec<[f32; 2]>,
        uv_b: Vec<[f32; 2]>,
        col: Vec<[f32; 4]>,
        idx: Vec<u32>,
    }

    impl Full {
        fn new(k: Key) -> Self {
            use bevy::mesh::VertexAttributeValues as V;
            let m = chunk_mesh_with(k, SPLIT, None);
            let nodes = (CELLS + 1) * (CELLS + 1);
            let f3 = |a| match m.attribute(a) {
                Some(V::Float32x3(v)) => v[..nodes].to_vec(),
                _ => panic!(),
            };
            let f2 = |a| match m.attribute(a) {
                Some(V::Float32x2(v)) => v[..nodes].to_vec(),
                _ => panic!(),
            };
            let Some(V::Float32x4(col)) = m.attribute(Mesh::ATTRIBUTE_COLOR) else { panic!() };
            let Some(Indices::U32(idx)) = m.indices() else { panic!() };
            Full {
                pos: f3(Mesh::ATTRIBUTE_POSITION),
                nrm: f3(Mesh::ATTRIBUTE_NORMAL),
                uv: f2(Mesh::ATTRIBUTE_UV_0),
                uv_b: f2(Mesh::ATTRIBUTE_UV_1),
                col: col[..nodes].to_vec(),
                idx: idx[..CELLS * CELLS * 6].to_vec(),
            }
        }
        fn grid(&self) -> Grid<'_> {
            Grid { pos: &self.pos, nrm: &self.nrm, uv: &self.uv, uv_b: &self.uv_b, col: &self.col }
        }
    }

    /// Укладывается ли сетка `simple` в допуски по всей площади участка: в узлах полной сетки
    /// `full`, серединах её клеток и рёбер значения по треугольнику упрощённой близки к полной.
    /// Точка, не накрытая ни одним треугольником, — нет.
    fn within(g: &Grid, full: &[u32], simple: &[u32], e: f32) -> bool {
        let (n, m) = (CELLS + 1, 2 * CELLS + 1);
        let at = |v: u32| Vec2::new((v as usize % n) as f32, (v as usize / n) as f32);
        let mut seen = vec![false; m * m];
        for t in simple.chunks_exact(3) {
            let (a, b, c) = (at(t[0]), at(t[1]), at(t[2]));
            let (lo, hi) = (a.min(b).min(c) * 2.0, a.max(b).max(c) * 2.0);
            for j in lo.y as usize..=hi.y as usize {
                for i in lo.x as usize..=hi.x as usize {
                    let q = Vec2::new(i as f32, j as f32) * 0.5;
                    let Some(got) = sample(g, &[[t[0], t[1], t[2]]], q) else { continue };
                    match full_at(g, full, q) {
                        Some(want) if close(&got, &want, e) => seen[j * m + i] = true,
                        _ => return false,
                    }
                }
            }
        }
        seen.iter().all(|&x| x)
    }

    /// Все узлы края участка остались: стык с соседними участками — как у полной сетки (щель
    /// показала бы юбку).
    fn keeps_border(simple: &[u32]) -> bool {
        let n = CELLS + 1;
        let mut used = vec![false; n * n];
        for &v in simple {
            used[v as usize] = true;
        }
        (0..n).all(|k| used[k] && used[(n - 1) * n + k] && used[k * n] && used[k * n + n - 1])
    }

    /// Ни один узел упрощённой сетки не лежит внутри чужого ребра (Т-стык — щель с небом).
    fn no_t_junctions(simple: &[u32]) -> bool {
        let n = CELLS + 1;
        let mut used = vec![false; n * n];
        for &v in simple {
            used[v as usize] = true;
        }
        let at = |v: u32| ((v as usize % n) as i32, (v as usize / n) as i32);
        let gcd = |mut a: i32, mut b: i32| {
            while b != 0 {
                (a, b) = (b, a % b);
            }
            a
        };
        simple.chunks_exact(3).all(|t| {
            (0..3).all(|k| {
                let (a, b) = (at(t[k]), at(t[(k + 1) % 3]));
                let (dx, dz) = (b.0 - a.0, b.1 - a.1);
                let steps = gcd(dx.abs(), dz.abs());
                (1..steps).all(|s| !used[((a.1 + dz / steps * s) * n as i32 + a.0 + dx / steps * s) as usize])
            })
        })
    }

    /// Проверка допусков отличает грубую замену от точной: полная сетка проходит, два
    /// треугольника на весь участок со склонами — нет.
    #[test]
    fn within_rejects_coarse_replacement() {
        let k = key_at(3, 2000.0, 9000.0);
        let full = Full::new(k);
        let e = tolerance(k, SPLIT, DOME).unwrap();
        assert!(within(&full.grid(), &full.idx, &full.idx, e));
        let n = (CELLS + 1) as u32;
        let corners = [0, CELLS as u32, n * n - 1, n * (n - 1)];
        let two = [corners[0], corners[2], corners[1], corners[0], corners[3], corners[2]];
        assert!(!within(&full.grid(), &full.idx, &two, e));
    }

    /// Упрощённые участки вдали и внутри карты за куполом — в допусках, без Т-стыков и со всеми
    /// узлами края, а гладь открытого моря упрощается почти вчетверо. Нулевой уровень вне карты и участки на её краю не
    /// упрощаются.
    #[test]
    fn far_chunks_simplify_within_tolerance() {
        assert_eq!(tolerance(key_at(0, 300.0, -1400.0), SPLIT, DOME), None, "нулевой уровень вне карты");
        assert_eq!(tolerance(key_at(1, 905.0, 0.0), SPLIT, DOME), None, "на краю карты");
        let mut sea_gain = 0.0;
        let keys = [
            (key_at(4, 300.0, -14000.0), true),
            (key_at(2, -2500.0, -4000.0), false),
            (key_at(5, 9000.0, 16000.0), false),
            (key_at(3, 2000.0, 9000.0), false),
            // Внутри карты: город и склон над ним.
            (key_at(0, -150.0, 150.0), false),
            (key_at(0, 500.0, 2200.0), false),
            (key_at(1, -600.0, 1800.0), false),
        ];
        for (k, sea) in keys {
            let e = tolerance(k, SPLIT, DOME).unwrap_or_else(|| panic!("{k:?} не упрощается"));
            let full = Full::new(k);
            let tris = full.idx.len() / 3;
            if let Some(simple) = simplify_grid(&full.grid(), &full.idx, e) {
                assert!(within(&full.grid(), &full.idx, &simple, e), "{k:?} не в допусках");
                assert!(no_t_junctions(&simple), "{k:?}: Т-стык");
                assert!(keeps_border(&simple), "{k:?}: пропал узел края");
                assert!(simple.len() < full.idx.len());
                if sea {
                    sea_gain = tris as f32 / (simple.len() / 3) as f32;
                }
            }
            // Меш участка с упрощением конечен и не больше полного.
            let m = chunk_mesh_with(k, SPLIT, Some(e));
            assert!(m.indices().unwrap().len() <= chunk_mesh_with(k, SPLIT, None).indices().unwrap().len());
        }
        // Блоки 2×2 клетки: гладь — почти вчетверо (два треугольника вместо восьми, у края
        // участка — три).
        assert!(sea_gain > 3.5, "гладь моря упростилась только в {sea_gain} раз");
    }

    /// Сколько треугольников дальней земли в кадре общего вида города (bench: overview) без
    /// упрощения и с ним; все упрощённые участки в кадре — в допусках и без Т-стыков.
    /// `cargo test --release far_overview_stats -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn far_overview_stats() {
        let agora = crate::level::place_pos("agora").unwrap_or_default();
        let eye = agora + Vec3::new(90.0, 70.0, 90.0);
        // Купол — как у средних (дальность 350 м) и высоких (600 м) настроек; второй кадр — с
        // агоры на горы (bench: mountains).
        let views = [(eye, agora, 315.0), (eye, agora, 540.0), (agora + Vec3::new(-8.0, 1.7, 6.0), agora + Vec3::new(10.0, 1.5, -6.0), 315.0)];
        for (eye, at, dome) in views {
            let cam = Transform::from_translation(eye).looking_at(at, Vec3::Y);
            let proj = PerspectiveProjection { fov: 80f32.to_radians(), aspect_ratio: 16.0 / 9.0, far: dome / 0.9, ..default() };
            let frustum = bevy::camera::CameraProjection::compute_frustum(&proj, &GlobalTransform::from(cam));
            let mut keys = Vec::new();
            select(eye, dome, (FAR_RADIUS, SPLIT), &mut keys);
            let (mut full_t, mut simple_t, mut shown) = (0usize, 0usize, 0usize);
            let mut by_level = [(0usize, 0usize); LEVELS as usize + 1];
            for k in keys {
                let simple = chunk_mesh_with(k, SPLIT, tolerance(k, SPLIT, dome));
                if !chunk_in_view(&frustum, k, height_span(&simple)) {
                    continue;
                }
                let full = chunk_mesh_with(k, SPLIT, None).indices().unwrap().len() / 3;
                let s = simple.indices().unwrap().len() / 3;
                if let Some(e) = tolerance(k, SPLIT, dome) {
                    let f = Full::new(k);
                    if let Some(t) = simplify_grid(&f.grid(), &f.idx, e) {
                        assert!(within(&f.grid(), &f.idx, &t, e) && no_t_junctions(&t) && keeps_border(&t), "{k:?}");
                    }
                }
                shown += 1;
                full_t += full;
                simple_t += s;
                by_level[k.level as usize].0 += full;
                by_level[k.level as usize].1 += s;
            }
            println!("{eye:?} купол {dome}: участков в кадре {shown}, треугольников {full_t} → {simple_t} ({:.1}×)", full_t as f32 / simple_t.max(1) as f32);
            for (l, (f, s)) in by_level.iter().enumerate().filter(|(_, (f, _))| *f > 0) {
                println!("  уровень {l}: {f} → {s}");
            }
        }
        // Время постройки всех выбранных участков без упрощения и с ним (в одном потоке).
        let mut keys = Vec::new();
        select(eye, 315.0, (FAR_RADIUS, SPLIT), &mut keys);
        for simplify in [false, true] {
            let t = std::time::Instant::now();
            for &k in &keys {
                std::hint::black_box(chunk_mesh_with(k, SPLIT, if simplify { tolerance(k, SPLIT, DOME) } else { None }));
            }
            println!("постройка {} участков, упрощение {simplify}: {:.2} с", keys.len(), t.elapsed().as_secs_f32());
        }
    }
}

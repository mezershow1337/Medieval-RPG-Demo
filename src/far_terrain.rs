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
const SPLIT: f32 = 2.3;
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
        let far_corner = (a - p).abs().max((b - p).abs()).length();
        if inside && far_corner < dome - 40.0 {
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

struct Built {
    mesh: Handle<Mesh>,
    entity: Option<Entity>,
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
}

/// Метка участка дальней земли (для отсечения по направлению взгляда).
#[derive(Component)]
struct FarChunk(Key);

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
    5.4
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

    // Готовые участки забираем.
    let ready: Vec<(Key, Mesh)> = state.tasks.iter_mut().filter_map(|(k, t)| block_on(future::poll_once(t)).map(|m| (*k, m))).collect();
    let mut done = Vec::new();
    for (k, m) in ready {
        state.tasks.remove(&k);
        let h = meshes.add(m);
        state.built.insert(k, Built { mesh: h, entity: None });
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
        state.tasks.insert(k, pool.spawn(async move { chunk_mesh(k) }));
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
        let mut e = commands.spawn((Mesh3d(b.mesh.clone()), MeshMaterial3d(mat), Transform::from_xyz(c.x, 0.0, c.y), NoFrustumCulling, FarChunk(k), Name::new("Дальняя земля")));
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
fn cull(eyes: Query<(&GlobalTransform, &Camera, &Projection), With<Camera3d>>, mut chunks: Query<(&FarChunk, &mut Visibility)>) {
    let Some((t, _, proj)) = eyes.iter().find(|(_, c, _)| c.is_active) else { return };
    let fov = match proj {
        Projection::Perspective(p) => p.fov * p.aspect_ratio.max(1.0),
        _ => std::f32::consts::PI,
    };
    let eye = t.translation();
    let fwd = t.forward().as_vec3();
    let f2 = Vec2::new(fwd.x, fwd.z);
    let flat = f2.length();
    // Смотрим почти отвесно вниз или вверх — рисуем всё.
    let cos_half = if flat < 0.3 { -1.0 } else { (fov * 0.5 + 0.35).min(std::f32::consts::PI).cos() };
    let f2 = f2 / flat.max(1e-4);
    for (c, mut v) in &mut chunks {
        let k = c.0;
        let to = k.center() - Vec2::new(eye.x, eye.z);
        let r = k.size() * std::f32::consts::FRAC_1_SQRT_2;
        let d = to.length();
        let vis = d < r * 1.05 || {
            // Конус взгляда, расширенный на угловой радиус участка.
            let ang = (to.dot(f2) / d).clamp(-1.0, 1.0).acos() - (r / d).min(1.0).asin();
            ang.cos() >= cos_half || ang <= 0.0
        };
        let want = if vis { Visibility::Inherited } else { Visibility::Hidden };
        if *v != want {
            *v = want;
        }
    }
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

/// Меш участка: сетка (CELLS+1)² узлов по аналитической высоте, нормали по соседям и «юбка»
/// по краю (стенка вниз): на стыке участков разной подробности не видно щелей.
fn chunk_mesh(k: Key) -> Mesh {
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
            h[j * w + i] = crate::level::height_lod(x, z, s).max(crate::level::WATER_Y - 2.0);
        }
    }
    let at = |i: usize, j: usize| h[(j + 1) * w + (i + 1)];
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
            uv.push([crate::level::mountains::forest(x, z, y, slope), s]);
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
    for edge in edges {
        let base = pos.len() as u32;
        for &(i, j) in &edge {
            let v = id(i, j) as usize;
            let p = pos[v];
            pos.push([p[0], p[1] - drop, p[2]]);
            nrm.push(nrm[v]);
            uv.push(uv[v]);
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

    /// Меш участка конечен (NaN в вершине прячет весь меш).
    #[test]
    fn chunk_mesh_is_finite() {
        for k in [Key { level: 0, ix: 512, iz: 520 }, Key { level: 4, ix: 33, iz: 34 }, Key { level: 9, ix: 1, iz: 1 }] {
            let m = chunk_mesh(k);
            let Some(bevy::mesh::VertexAttributeValues::Float32x3(p)) = m.attribute(Mesh::ATTRIBUTE_POSITION) else { panic!() };
            assert!(p.iter().all(|v| v.iter().all(|c| c.is_finite())));
        }
    }
}

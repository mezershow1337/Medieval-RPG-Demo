//! Упрощённые ступени людей для дали. Для каждой детали человека (тело, голова, кисти, одежда,
//! доспех, волосы, борода) при загрузке в фоне строятся упрощённые копии с допусками
//! [`ERRORS`] (на столько метров поверхность может отойти от исходной), и человек показывает ту,
//! чей допуск у ближней к камере точки меньше полпикселя ([`crate::detail_lod::MAX_PX`]), — так
//! же, как мелочь уровня. Подмена на экране не видна, а видеокарта не рисует треугольники мельче
//! пикселя: у человека в 30 м их было 44 тыс. на сорок пикселей роста, в каждом проходе (кадр,
//! предпроход, каскады теней), и каждую вершину ещё сгибал скелет и меняли цели формы.
//!
//! Упрощение (meshoptimizer) держит в допуске не только поверхность в покое, но и всё, что
//! меняет её у живого человека:
//! - нормали и развёртку (узор ткани и лицо не плывут);
//! - позы: смещения вершин в двух крайних позах (сидя, с согнутыми руками и шеей; руки и ноги
//!   в стороны, с поворотом корпуса и головы) — сгибы локтей, колен и плеч остаются гладкими;
//! - цели формы (телосложение, черты лица).
//!
//! Швы развёртки и края ткани (подол, рукава) не сдвигаются. Остающиеся вершины — исходные,
//! со своими весами костей и смещениями целей формы, а нормали у них подобраны заново
//! (`fit_normals`): свет на копии ложится как на исходной сетке, хотя треугольников меньше.
//! Насколько строго что держать, подобрано по снимкам: человек с копией отличается от такого же с
//! исходной сеткой меньше, чем сама исходная сетка — от своего точного изображения (без ряби от
//! треугольников мельче пикселя).
//!
//! Пряди волос и бород и пальцы тоньше допуска: их держит не расстояние до поверхности, а сверка
//! силуэтов ([`crate::coverage`]) — копия должна закрывать на экране столько же и там же.
//!
//! Ткань в моделях лежит двумя слоями (лицо и изнанка); в игре — одним, видимым с обеих сторон
//! ([`one_layer`]): картинка та же, а вершин и треугольников вдвое меньше на всех ступенях.
//!
//! Копии уходят в видеокарту порциями (см. `gpu_upload`), и человек переходит на копию, только
//! когда она уже там: иначе деталь пропала бы на кадр.
//!
//! `MRPG_PEOPLE_LOD=0` — без ступеней (для сравнения FPS), `MRPG_PEOPLE_LOD_FORCE=k` — у всех
//! людей ступень `k` на любом расстоянии (огрехи упрощения видны вблизи, если они есть).

use bevy::asset::RenderAssetUsages;
use bevy::mesh::morph::MorphAttributes;
use bevy::mesh::{Indices, PrimitiveTopology, VertexAttributeValues};
use bevy::prelude::*;
use bevy::tasks::{AsyncComputeTaskPool, Task, block_on};
use std::collections::{HashMap, VecDeque};

use crate::detail_lod::MAX_PX;
use crate::rig::{BONES, Bone};

/// Допуски ступеней, м. Первые вдвое грубее друг друга, а с 8 мм — в √2 раза: копии там уже
/// лёгкие, памяти на промежуточные уходит мало, а толпа большей частью стоит именно там, и каждому
/// достаётся копия ближе к его расстоянию. Полмиллиметра и миллиметр — для тех, кто стоит вплотную
/// (на 1080 строках — с 1,7 и 2,4 м): у исходной головы 36 тысяч треугольников, у кистей — 28, и
/// уже в двух метрах почти каждый мельче пикселя, а таких соседей в толпе несколько сразу.
pub const ERRORS: [f32; 13] = [0.0005, 0.001, 0.002, 0.004, 0.008, 0.0113, 0.016, 0.0226, 0.032, 0.0453, 0.064, 0.0905, 0.128];
/// Ступень, на которой видны копии с допуском `e` (одним из [`ERRORS`]).
pub const fn level_of(e: f32) -> u8 {
    let mut k = 0;
    while ERRORS[k] < e {
        k += 1;
    }
    k as u8 + 1
}
/// Детали, видные только вблизи (сглаженные `.lod0`, верхние слои волос), — ближе 15,5 м, где на
/// 1080 строках нужны допуски до 8 мм: им хватает первых столько ступеней.
const FINE_LEVELS: usize = 6;
/// Детали, видные только вдали (у которых есть сглаженная `.lod0`), — дальше 12,5 м, где
/// допуски до 4 мм меньше полпикселя только при разрешении выше 1080 строк: у них ступени — с
/// 8 мм (копии 4 мм заняли бы 30 МБ видеопамяти ради полосы в пару метров).
const FAR_FIRST: usize = 4;
/// Середина человека над корнем скелета (корень — у ступней).
pub const CENTER: Vec3 = Vec3::new(0.0, 0.95, 0.0);
/// Полвысоты человека с запасом на поднятые руки: ближняя к камере точка ближе середины на
/// столько.
const RADIUS: f32 = 1.1;
/// Запас при переходе на более грубую ступень, м. Обратно — ровно на краю, так что отличие на
/// экране не больше полпикселя всегда, а у края ступень не скачет туда-сюда.
const HYST: f32 = 0.5;
/// Площадь копии может быть меньше или больше исходной на столько (сглаженные изгибы и складки).
/// Меньше — возможно, схлопнулось тонкое (пряди, пальцы, плавники): решит сверка силуэтов. Больше —
/// треугольники сложились гармошкой (тонкий ремень): такая копия не годится.
const AREA_LOSS: f32 = 0.1;
/// Копия с другой площадью должна закрывать на экране не меньше такой доли того, что закрывала
/// исходная, а закрытая доля отдельных точек — отличаться не больше (среднеквадратично). Граница —
/// по снимкам: с такими прядями и кистями человек отличается от своего точного изображения не
/// больше, чем с исходными. Со ступеней грубее [`SPECK`] — вторая пара.
const ENOUGH: [(f32, f32); 2] = [(0.89, 0.14), (0.84, 0.2)];
/// Отсюда (дальше 60 м, где человек меньше двадцати точек ростом) прядь и кисть — доли точки, м.
const SPECK: f32 = 0.04;
/// Копия нужна, только если она легче предыдущей хотя бы настолько.
const MIN_GAIN: f32 = 0.85;
/// С какой долей допуска ступени упрощаем: meshoptimizer меряет ошибку в среднем по площади, и в
/// отдельных местах она больше. Первые ступени видны ближе всего и ограничены больше развёрткой и
/// нормалями, чем формой, — им запас нужен меньше.
const SHARE: [f32; ERRORS.len()] = [0.85, 0.85, 0.85, 0.85, 0.7, 0.7, 0.7, 0.7, 0.7, 0.7, 0.7, 0.7, 0.7];
/// Нормали: допустимое отличие (длина разности единичных векторов). Свет держат не они, а
/// подобранные нормали (`fit_normals`); это — чтобы не пропадали складки и рёбра.
const NORMAL_DEV: f32 = 0.4;
/// Насколько строже сдвига поверхности держим смещения вершин в крайних позах: с запасом, потому что
/// у худого и здоровяка сгиб свой, а в эти смещения входит только обычное сложение.
const POSE_WEIGHT: f32 = 1.2;
/// То же для целей формы: у худого и у здоровяка вес цели — единица, и копия должна подходить им так
/// же, как остальным. У самого мелкого допуска — ещё и запас: изгибы целей там короче треугольников
/// ступени.
fn morph_weight(e: f32) -> f32 {
    if e < 0.0005 { 2.0 } else { 1.0 }
}
/// Радиус изгибов тела, по которому оценивается размер треугольников ступени (запястье,
/// пальцы, ухо — меньше; плечо, бедро, корпус — больше), м.
const CURVE: f32 = 0.05;
/// Не больше стольких чисел на вершину (предел meshoptimizer).
const MAX_ATTRS: usize = 32;
/// Сколько пачек деталей упрощается одновременно (фоновые потоки; остальные ждут очереди).
const TASKS: usize = 2;
/// Пачка — детали, пока у них вместе не больше стольких вершин (на время упрощения меши пачки
/// копируются в фоновый поток).
const BATCH_VERTICES: usize = 60_000;

/// Что за деталь: с какими допусками пробовать упростить её ступени.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    /// Тело, одежда, доспех, вещи: видно, где проходит поверхность.
    Solid,
    /// Кисти и перчатки: у пальцев край каждого издали не виден.
    Hands,
    /// Пряди волос и бород — узкие ленты, что видны только вместе.
    Strands,
}

impl Shape {
    /// Вид детали человека по имени детали в glb и имени материала примитива.
    pub fn of(part: &str, material: &str) -> Self {
        if material.ends_with(".drape") {
            Shape::Strands
        } else if part.starts_with("body.hands") || part.starts_with("gloves") {
            Shape::Hands
        } else {
            Shape::Solid
        }
    }

    /// Во сколько раз больше допуска ступени `level` может быть допуск копии: от грубого к точному,
    /// берётся первый, с которым копия похожа на исходную. Вблизи — осторожнее.
    fn tries(self, level: usize) -> &'static [f32] {
        const ALL: [f32; 6] = [2.8, 2.0, 1.4, 1.0, 0.7, 0.5];
        let e = ERRORS[level];
        let from = match self {
            Shape::Strands if e > 0.01 => 0,
            Shape::Strands if e > 0.005 => 1,
            Shape::Strands if e > 0.0015 => 2,
            Shape::Hands if e > 0.005 => 2,
            _ => 3,
        };
        &ALL[from..]
    }
}

/// Копии ещё строятся (обход для снимков и замеров ждёт, пока не будут готовы).
static BUILDING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Строятся ли сейчас упрощённые копии людей.
pub fn building() -> bool {
    BUILDING.load(std::sync::atomic::Ordering::Relaxed)
}

/// Все люди — с исходными мешами, пока стоит (обход `MRPG_TOUR_AB`: снимок без копий в том же
/// кадре мира).
static OFF: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Показать всех людей с исходными мешами (`true`) или вернуть ступени.
pub fn set_off(off: bool) {
    OFF.store(off, std::sync::atomic::Ordering::Relaxed);
}

/// Ступени включены (по умолчанию да).
pub fn enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("MRPG_PEOPLE_LOD").map_or(true, |v| v != "0"))
}

/// `MRPG_PEOPLE_LOD_FORCE`: у всех людей одна ступень (для проверки).
fn forced() -> Option<u8> {
    static FORCED: std::sync::OnceLock<Option<u8>> = std::sync::OnceLock::new();
    *FORCED.get_or_init(|| std::env::var("MRPG_PEOPLE_LOD_FORCE").ok().and_then(|v| v.trim().parse().ok()))
}

/// С какого расстояния до середины человека (м) допуск `e` меньше [`MAX_PX`] пикселя у ближней
/// точки, если пиксель кадра виден под углом `px` (рад).
fn start(e: f32, px: f32) -> f32 {
    e / (MAX_PX * px) + RADIUS
}

/// Ступень человека на расстоянии `d` (м, до середины) с учётом прежней `prev`: сколько первых
/// допусков из [`ERRORS`] уже меньше полпикселя. Грубее — только отойдя за край на [`HYST`].
pub fn level_for(d: f32, px: f32, prev: u8) -> u8 {
    if OFF.load(std::sync::atomic::Ordering::Relaxed) {
        return 0;
    }
    if let Some(f) = forced() {
        return f.min(ERRORS.len() as u8);
    }
    if !(px.is_finite() && px > 0.0) {
        return 0;
    }
    let mut level = 0;
    for (i, &e) in ERRORS.iter().enumerate() {
        let edge = start(e, px) + if (i as u8) < prev { 0.0 } else { HYST };
        if d < edge {
            break;
        }
        level = i as u8 + 1;
    }
    level
}

/// Исходный меш детали человека; в `Mesh3d` — меш ступени, что видна сейчас.
#[derive(Component, Clone, Debug)]
pub struct PartBase(pub Handle<Mesh>);

/// Готовые упрощённые копии деталей людей (уже в видеокарте).
#[derive(Resource, Default)]
pub struct PersonSteps {
    /// Исходный меш → (номер допуска в [`ERRORS`], копия) по возрастанию допуска.
    steps: HashMap<AssetId<Mesh>, Vec<(u8, Handle<Mesh>)>>,
    /// Растёт, когда появляются новые копии: люди пересчитывают меши.
    generation: u32,
}

impl PersonSteps {
    pub fn generation(&self) -> u32 {
        self.generation
    }

    /// Меш детали на ступени `level`: самая грубая готовая копия с допуском из первых `level`,
    /// иначе исходный.
    pub fn mesh_for<'a>(&'a self, base: &'a Handle<Mesh>, level: u8) -> &'a Handle<Mesh> {
        self.steps.get(&base.id()).and_then(|s| s.iter().rev().find(|(k, _)| *k < level)).map_or(base, |(_, h)| h)
    }

    fn insert(&mut self, base: AssetId<Mesh>, level: u8, mesh: Handle<Mesh>) {
        let list = self.steps.entry(base).or_default();
        let at = list.partition_point(|(k, _)| *k < level);
        list.insert(at, (level, mesh));
        self.generation = self.generation.wrapping_add(1);
    }
}

pub struct PersonLodPlugin;

impl Plugin for PersonLodPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<PersonSteps>().init_resource::<Builder>().add_systems(Update, build_steps);
    }

    fn finish(&self, app: &mut App) {
        // Смещения целей формы всех мешей Bevy складывает в общие буферы-«плиты» (до 512 МБ) и
        // отдаёт шейдеру плиту целиком. Где видеокарта позволяет привязать меньше (128 МБ —
        // программный рендер и часть драйверов), плиту крупнее предела не нарисовать — а с
        // копиями людей целей формы становится больше 128 МБ. Плиты — не крупнее предела:
        // остальное ляжет в следующую.
        let Some(render_app) = app.get_sub_app_mut(bevy::render::RenderApp) else { return };
        let Some(limit) = render_app.world().get_resource::<bevy::render::renderer::RenderDevice>().map(|d| d.limits().max_storage_buffer_binding_size as u64) else { return };
        if let Some(mut settings) = render_app.world_mut().get_resource_mut::<bevy::render::mesh::allocator::MeshAllocatorSettings>() {
            let max = &mut settings.slab_allocator_settings.max_slab_size;
            if *max > limit {
                info!("Плиты мешей: не больше {} МБ (предел привязки буфера у видеокарты)", limit >> 20);
                *max = limit;
            }
        }
    }
}

/// Копия, что ждёт выгрузки в видеокарту.
struct Pending {
    base: AssetId<Mesh>,
    level: u8,
    mesh: Handle<Mesh>,
    /// Сколько кадров копия уже отдана видеокарте.
    frames: u8,
}

/// Готовая деталь: (исходный меш, его треугольников, копии (номер допуска, меш, треугольников)).
type Built = (AssetId<Mesh>, usize, Vec<(u8, Mesh, usize)>);

#[derive(Resource, Default)]
struct Builder {
    started: bool,
    done: bool,
    /// Детали в очереди: (меш, виден ли вблизи, виден ли вдали, что за деталь).
    queue: VecDeque<(Handle<Mesh>, bool, bool, Shape)>,
    running: Vec<Task<Vec<(bool, Built)>>>,
    pending: Vec<Pending>,
    /// Треугольники всех деталей по ступеням: [видные вдали, только вблизи] × [исходные, ступени].
    tris: [[usize; ERRORS.len() + 1]; 2],
    copies: usize,
    bytes: u64,
    since: Option<std::time::Instant>,
}

fn build_steps(models: Option<Res<crate::rig::CharacterModels>>, mut builder: ResMut<Builder>, mut meshes: ResMut<Assets<Mesh>>, mut steps: ResMut<PersonSteps>) {
    if builder.done {
        return;
    }
    let Some(models) = models else { return };
    let b = &mut *builder;
    if !b.started {
        b.started = true;
        BUILDING.store(true, std::sync::atomic::Ordering::Relaxed);
        b.since = Some(std::time::Instant::now());
        b.queue = models.person_meshes().into();
    }
    // Готовые детали: копии — в ассеты (их выгрузку в видеокарту распределит `gpu_upload`).
    let mut i = 0;
    while i < b.running.len() {
        if !b.running[i].is_finished() {
            i += 1;
            continue;
        }
        for (fine, (base, base_tris, copies)) in block_on(b.running.swap_remove(i)) {
            let row = &mut b.tris[fine as usize];
            row[0] += base_tris;
            for level in 0..ERRORS.len() {
                row[level + 1] += copies.iter().rev().find(|c| (c.0 as usize) <= level).map_or(base_tris, |c| c.2);
            }
            for (level, mesh, _) in copies {
                b.bytes += crate::gpu_upload::mesh_upload_bytes(&mesh).unwrap_or(0);
                b.copies += 1;
                b.pending.push(Pending { base, level, mesh: meshes.add(mesh), frames: 0 });
            }
        }
    }
    // Новые — пачками в фоновые потоки, не больше [`TASKS`] пачек сразу: копии мешей живут, пока
    // их упрощают, а кадр (на медленной видеокарте — секунды) не ждёт каждую деталь отдельно.
    while b.running.len() < TASKS && !b.queue.is_empty() {
        let mut batch = Vec::new();
        let mut vertices = 0;
        while vertices < BATCH_VERTICES {
            let Some((handle, near, far, shape)) = b.queue.pop_front() else { break };
            let Some(mesh) = meshes.get(&handle) else { continue };
            let skinned = mesh.try_attributes().is_ok_and(|mut a| a.any(|(attr, _)| attr.id == Mesh::ATTRIBUTE_JOINT_INDEX.id));
            if !skinned {
                continue;
            }
            let levels = match (near, far) {
                (true, true) => 0..ERRORS.len(),
                (true, false) => 0..FINE_LEVELS,
                (false, true) => FAR_FIRST..ERRORS.len(),
                (false, false) => continue,
            };
            vertices += mesh.count_vertices();
            batch.push((handle.id(), !far, levels, shape, mesh.clone()));
        }
        if batch.is_empty() {
            continue;
        }
        b.running.push(AsyncComputeTaskPool::get().spawn(async move {
            batch
                .into_iter()
                .map(|(base, near_only, levels, shape, mesh)| {
                    let tris = mesh.indices().map_or(0, |i| i.len() / 3);
                    (near_only, (base, tris, build(&mesh, levels, shape, &human_poses())))
                })
                .collect()
        }));
    }
    // Копии, которые видеокарта получила хотя бы три кадра назад, — людям.
    b.pending.retain_mut(|p| {
        if meshes.get(&p.mesh).is_some_and(|m| m.asset_usage.contains(RenderAssetUsages::RENDER_WORLD)) {
            p.frames += 1;
        }
        if p.frames < 3 {
            return true;
        }
        steps.insert(p.base, p.level, p.mesh.clone());
        false
    });
    if b.queue.is_empty() && b.running.is_empty() && b.pending.is_empty() {
        b.done = true;
        BUILDING.store(false, std::sync::atomic::Ordering::Relaxed);
        let secs = b.since.map_or(0.0, |s| s.elapsed().as_secs_f32());
        let k = |row: &[usize]| row.iter().map(|t| format!("{}", t / 1000)).collect::<Vec<_>>().join(" → ");
        info!(
            "Ступени людей готовы за {secs:.1} с: {} копий, {:.1} МБ. Тыс. треугольников (исходные → допуск {:?} м): видные вдали {}; только вблизи {}",
            b.copies,
            b.bytes as f64 / 1e6,
            ERRORS,
            k(&b.tris[0]),
            k(&b.tris[1][..=FINE_LEVELS])
        );
    }
}

/// Упрощённые копии меша `mesh` для допусков с номерами `levels` из [`ERRORS`]: (номер
/// допуска, копия, треугольников). `poses` — крайние позы скелета (матрицы костей, как их считает
/// скиннинг), в которых копия тоже должна лежать на поверхности. Копия, что вышла не легче предыдущей
/// на [`MIN_GAIN`], пропускается.
pub fn build(mesh: &Mesh, levels: std::ops::Range<usize>, shape: Shape, poses: &[Vec<Mat4>]) -> Vec<(u8, Mesh, usize)> {
    let Some(src) = Source::new(mesh, poses) else { return Vec::new() };
    let mut out = Vec::new();
    let mut last = src.idx.len() / 3;
    // Что уже упрощено: (допуск, треугольники). У соседних ступеней часть допусков — почти те же.
    let mut done: Vec<(f32, Vec<u32>)> = Vec::new();
    for k in levels {
        let mut views = None;
        for x in shape.tries(k) {
            let e = x * SHARE[k] * ERRORS[k];
            let at = done.iter().position(|(d, _)| (d / e - 1.0).abs() < 0.05).unwrap_or_else(|| {
                done.push((e, src.simplify(e)));
                done.len() - 1
            });
            let idx = &done[at].1;
            let tris = idx.len() / 3;
            if tris == 0 {
                continue;
            }
            if tris as f32 > MIN_GAIN * last as f32 {
                break;
            }
            let share = area(&src.pos, idx) / src.area;
            if share > 1.0 + AREA_LOSS {
                continue;
            }
            // Поверхность цела — её место держит сам допуск; иначе (или допуск больше обычного) —
            // сверяем силуэты с той точкой экрана, с какой ступень появляется.
            if *x > 1.0 || share < 1.0 - AREA_LOSS {
                let views = views.get_or_insert_with(|| crate::coverage::Silhouettes::new(&src.pos, &src.idx, ERRORS[k] / MAX_PX));
                let like = views.compare(idx);
                let (cover, spread) = ENOUGH[(ERRORS[k] > SPECK) as usize];
                if like.cover < cover || like.spread > spread {
                    continue;
                }
            }
            last = tris;
            let nrm = crate::fit_normals::fit(&src.pos, &src.nrm, &src.idx, idx, 3.0 * e + 0.002);
            out.push((k as u8, compact(mesh, idx, Some(nrm)), tris));
            break;
        }
    }
    out
}

/// Часть меша `mesh`: треугольники, у которых хоть одна вершина держится на костях `bones`.
/// У руки от первого лица остальные кости сжаты в точку (`rig::rig_view_arm`): что висит только
/// на них — на экране точка, а вершины считались в каждом проходе (целая туника на рукав).
/// `None` — на этих костях ничего нет.
pub fn on_bones(mesh: &Mesh, bones: &[Bone]) -> Option<Mesh> {
    let attr = |a| mesh.try_attribute(a).ok();
    let (Some(VertexAttributeValues::Uint16x4(joints)), Some(VertexAttributeValues::Float32x4(weights))) = (attr(Mesh::ATTRIBUTE_JOINT_INDEX), attr(Mesh::ATTRIBUTE_JOINT_WEIGHT)) else {
        return Some(mesh.clone());
    };
    let on: Vec<bool> = joints.iter().zip(weights).map(|(j, w)| (0..4).any(|i| w[i] > 0.0 && bones.iter().any(|b| *b as u16 == j[i]))).collect();
    let idx: Vec<u32> = mesh.indices()?.iter().map(|i| i as u32).collect();
    let kept: Vec<u32> = idx.chunks_exact(3).filter(|t| t.iter().any(|&v| on[v as usize])).flatten().copied().collect();
    (!kept.is_empty()).then(|| compact(mesh, &kept, None))
}

/// Матрицы костей человека в крайних позах ([`sample_poses`]).
pub fn human_poses() -> [Vec<Mat4>; 2] {
    sample_poses().map(|p| crate::rig::skin_matrices(&p).to_vec())
}

/// Две крайние позы для упрощения: сидя, с согнутыми руками и шеей; руки и ноги в стороны, с
/// поворотом корпуса и головы. Сгибы — под прямым углом и больше (больше, чем в игре бывает
/// сразу в одном суставе).
pub fn sample_poses() -> [[Quat; BONES]; 2] {
    use Bone::*;
    let x = Quat::from_rotation_x;
    let y = Quat::from_rotation_y;
    let z = Quat::from_rotation_z;
    let mut a = [Quat::IDENTITY; BONES];
    // Человек смотрит в −Z: сгиб вперёд (бедро, плечо, локоть) — поворот вокруг X на плюс,
    // колено — на минус.
    a[Torso as usize] = x(-0.5);
    a[Head as usize] = x(-0.5);
    for (upper, fore, hand) in [(UpperArmR, ForearmR, HandR), (UpperArmL, ForearmL, HandL)] {
        a[upper as usize] = x(1.5);
        a[fore as usize] = x(1.9);
        a[hand as usize] = x(-0.8);
    }
    for (thigh, shin, foot) in [(ThighR, ShinR, FootR), (ThighL, ShinL, FootL)] {
        a[thigh as usize] = x(1.6);
        a[shin as usize] = x(-1.8);
        a[foot as usize] = x(0.6);
    }
    let mut b = [Quat::IDENTITY; BONES];
    b[Torso as usize] = y(0.6) * z(0.35);
    b[Head as usize] = y(0.9) * z(0.3);
    for (s, upper, fore, hand) in [(1.0, UpperArmR, ForearmR, HandR), (-1.0, UpperArmL, ForearmL, HandL)] {
        b[upper as usize] = z(1.5 * s) * y(0.8 * s);
        b[fore as usize] = y(1.2 * s) * x(0.8);
        b[hand as usize] = z(0.8 * s);
    }
    for (s, thigh, shin, foot) in [(1.0, ThighR, ShinR, FootR), (-1.0, ThighL, ShinL, FootL)] {
        b[thigh as usize] = z(0.8 * s) * x(-0.6);
        b[shin as usize] = x(-0.9);
        b[foot as usize] = x(-0.5) * z(0.3 * s);
    }
    [a, b]
}

/// Что за число в атрибутах вершины для meshoptimizer (от этого — его вес).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Normal,
    Uv,
    Pose,
    Morph,
}

/// Меш, подготовленный к упрощению: положения, треугольники и атрибуты вершин.
struct Source {
    pos: Vec<[f32; 3]>,
    nrm: Vec<[f32; 3]>,
    /// Все треугольники меша.
    idx: Vec<u32>,
    /// Площадь всех треугольников, м².
    area: f32,
    /// По `kinds.len()` чисел на вершину.
    attrs: Vec<f32>,
    kinds: Vec<Kind>,
    /// Сколько единиц развёртки приходится на метр поверхности (четверть рёбер — плотнее).
    uv_density: f32,
}

/// Связные куски сетки `idx` (по общим вершинам треугольников): у каждой вершины — номер первой
/// вершины её куска.
pub fn pieces(vertices: usize, idx: &[u32]) -> Vec<u32> {
    fn root(up: &mut [u32], mut x: u32) -> u32 {
        while up[x as usize] != x {
            up[x as usize] = up[up[x as usize] as usize];
            x = up[x as usize];
        }
        x
    }
    let mut up: Vec<u32> = (0..vertices as u32).collect();
    for t in idx.chunks_exact(3) {
        for &v in &t[1..] {
            let (a, b) = (root(&mut up, t[0]), root(&mut up, v));
            up[a.max(b) as usize] = a.min(b);
        }
    }
    (0..vertices as u32).map(|v| root(&mut up, v)).collect()
}

/// Ткань (туника, штаны, подол, бармица) в моделях лежит двумя слоями: изнанка — те же точки с
/// обратными нормалями, но свои вершины и треугольники. Если меш такой целиком, возвращает один
/// лицевой слой: с материалом, видимым с обеих сторон, картинка та же (шейдер у скелетных мешей
/// светит изнанку как второй слой, см. `pbr.wesl`), а вершин и треугольников — половина.
pub fn one_layer(mesh: &Mesh) -> Option<Mesh> {
    let attr = |a| mesh.try_attribute(a).ok();
    let Some(VertexAttributeValues::Float32x3(pos)) = attr(Mesh::ATTRIBUTE_POSITION) else { return None };
    let Some(VertexAttributeValues::Float32x3(nrm)) = attr(Mesh::ATTRIBUTE_NORMAL) else { return None };
    let Some(VertexAttributeValues::Uint16x4(joints)) = attr(Mesh::ATTRIBUTE_JOINT_INDEX) else { return None };
    let Some(VertexAttributeValues::Float32x4(weights)) = attr(Mesh::ATTRIBUTE_JOINT_WEIGHT) else { return None };
    let uv = match attr(Mesh::ATTRIBUTE_UV_0) {
        Some(VertexAttributeValues::Float32x2(v)) => Some(v),
        _ => None,
    };
    let n = pos.len();
    let idx: Vec<u32> = mesh.indices()?.iter().map(|i| i as u32).collect();
    let morphs = mesh.get_morph_targets().filter(|m| m.len() % n == 0).unwrap_or(&[]);
    let piece = pieces(n, &idx);
    // Пара вершины: в той же точке, с обратной нормалью, из другого куска, с теми же развёрткой,
    // костями и целями формы.
    let mut at: HashMap<[u32; 3], Vec<u32>> = HashMap::with_capacity(n);
    for v in 0..n {
        at.entry(pos[v].map(f32::to_bits)).or_default().push(v as u32);
    }
    let mirrored = |v: usize, w: usize| {
        piece[v] != piece[w]
            && Vec3::from(nrm[v]).distance(-Vec3::from(nrm[w])) < 1e-3
            && uv.is_none_or(|uv| uv[v] == uv[w])
            && (joints[v], weights[v]) == (joints[w], weights[w])
            && (0..morphs.len() / n).all(|t| morphs[t * n + v].position == morphs[t * n + w].position)
    };
    let twin: Vec<Option<u32>> = (0..n).map(|v| at[&pos[v].map(f32::to_bits)].iter().copied().find(|&w| mirrored(v, w as usize))).collect();
    // Лицо — тот из двух кусков, что идёт первым. Без пары хоть у одного треугольника меш остаётся
    // как есть: с обеих сторон стали бы видны и куски, у которых изнанки не было.
    let mut front = Vec::with_capacity(idx.len() / 2);
    for t in idx.chunks_exact(3) {
        let twins = [twin[t[0] as usize]?, twin[t[1] as usize]?, twin[t[2] as usize]?];
        if t.iter().zip(twins).all(|(&v, w)| piece[v as usize] < piece[w as usize]) {
            front.extend_from_slice(t);
        }
    }
    (front.len() * 2 == idx.len()).then(|| {
        let mut out = compact(mesh, &front, None);
        out.asset_usage = mesh.asset_usage;
        out
    })
}

/// Площадь треугольников `idx`, м².
pub fn area(pos: &[[f32; 3]], idx: &[u32]) -> f32 {
    idx.chunks_exact(3)
        .map(|t| {
            let [a, b, c] = [t[0], t[1], t[2]].map(|v| Vec3::from(pos[v as usize]));
            (b - a).cross(c - a).length() * 0.5
        })
        .sum()
}

impl Source {
    fn new(mesh: &Mesh, poses: &[Vec<Mat4>]) -> Option<Self> {
        if mesh.primitive_topology() != PrimitiveTopology::TriangleList {
            return None;
        }
        let Some(VertexAttributeValues::Float32x3(pos)) = mesh.attribute(Mesh::ATTRIBUTE_POSITION) else { return None };
        let Some(VertexAttributeValues::Float32x3(nrm)) = mesh.attribute(Mesh::ATTRIBUTE_NORMAL) else { return None };
        let n = pos.len();
        let idx: Vec<u32> = mesh.indices()?.iter().map(|i| i as u32).collect();
        if n == 0 || idx.len() < 3 {
            return None;
        }
        let uv = match mesh.attribute(Mesh::ATTRIBUTE_UV_0) {
            Some(VertexAttributeValues::Float32x2(v)) => Some(v),
            _ => None,
        };
        let skin = match (mesh.attribute(Mesh::ATTRIBUTE_JOINT_INDEX), mesh.attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT)) {
            (Some(VertexAttributeValues::Uint16x4(j)), Some(VertexAttributeValues::Float32x4(w))) => Some((j, w)),
            _ => None,
        };
        let morphs = mesh.get_morph_targets().filter(|m| !m.is_empty() && m.len() % n == 0);

        #[cfg(test)]
        let drop = std::env::var("MRPG_PLOD_DROP").unwrap_or_default();
        #[cfg(test)]
        let (uv, skin, morphs) = (uv.filter(|_| !drop.contains("uv")), skin.filter(|_| !drop.contains("pose")), morphs.filter(|_| !drop.contains("morph")));
        let mut kinds = vec![Kind::Normal; 3];
        if uv.is_some() {
            kinds.extend([Kind::Uv; 2]);
        }
        if skin.is_some() {
            kinds.extend(vec![Kind::Pose; 3 * poses.len()]);
        }
        // Цели формы: смещение целиком (3 числа), если умещается; иначе — вдоль нормали и
        // поперёк неё (у головы, волос и бород их по 9–10).
        let targets = morphs.map_or(0, |m| m.len() / n);
        let room = MAX_ATTRS - kinds.len();
        let per = if 3 * targets <= room {
            3
        } else if 2 * targets <= room {
            2
        } else {
            1
        };
        let targets = targets.min(room / per);
        kinds.extend(std::iter::repeat_n(Kind::Morph, targets * per));

        let mut attrs = Vec::with_capacity(n * kinds.len());
        for v in 0..n {
            let p = Vec3::from(pos[v]);
            let nv = Vec3::from(nrm[v]);
            attrs.extend_from_slice(&nrm[v]);
            if let Some(uv) = uv {
                attrs.extend_from_slice(&uv[v]);
            }
            if let Some((j, w)) = skin {
                for m in poses {
                    let (mut at, mut total) = (Vec3::ZERO, 0.0);
                    for k in 0..4 {
                        if w[v][k] > 0.0 {
                            at += w[v][k] * m[j[v][k] as usize % m.len()].transform_point3(p);
                            total += w[v][k];
                        }
                    }
                    let d = if total > 0.0 { at / total - p } else { Vec3::ZERO };
                    attrs.extend_from_slice(&d.to_array());
                }
            }
            if let Some(m) = morphs {
                for t in 0..targets {
                    let d = m[t * n + v].position;
                    match per {
                        3 => attrs.extend_from_slice(&d.to_array()),
                        2 => {
                            let along = d.dot(nv);
                            attrs.extend_from_slice(&[along, (d - along * nv).length()]);
                        }
                        _ => attrs.push(d.length()),
                    }
                }
            }
        }

        let uv_density = uv.map_or(1.0, |uv| {
            let mut r: Vec<f32> = idx
                .chunks_exact(3)
                .flat_map(|t| [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])])
                .filter_map(|(a, b)| {
                    let l = Vec3::from(pos[a as usize]).distance(Vec3::from(pos[b as usize]));
                    (l > 1e-5).then(|| Vec2::from(uv[a as usize]).distance(Vec2::from(uv[b as usize])) / l)
                })
                .collect();
            if r.is_empty() {
                return 1.0;
            }
            let k = r.len() * 3 / 4;
            *r.select_nth_unstable_by(k, f32::total_cmp).1
        });
        Some(Source { pos: pos.clone(), nrm: nrm.clone(), area: area(pos, &idx), idx, attrs, kinds, uv_density: uv_density.max(1e-3) })
    }

    /// Треугольники упрощённой копии с допуском `e` м (номера исходных вершин).
    fn simplify(&self, e: f32) -> Vec<u32> {
        // meshoptimizer считает отклонение атрибута (умноженное на вес) по площади, на которой
        // оно набралось: у области размером `l` ошибка — как у сдвига поверхности на
        // вес × отклонение × `l`. Чтобы отклонение атрибута на его допуск стоило столько же,
        // сколько сдвиг на `e`, вес = e / (допуск × l), где `l` — размер треугольников, до
        // которых упрощение доходит на изгибах радиусом [`CURVE`]. Допуск смещений в позах и
        // целей формы — сам `e`, развёртки — `e` метров поверхности.
        let l = (8.0 * CURVE * e).sqrt();
        let weights: Vec<f32> = self
            .kinds
            .iter()
            .map(|k| match k {
                Kind::Normal => e / (NORMAL_DEV * l),
                Kind::Uv => 1.0 / (self.uv_density * l),
                Kind::Pose => POSE_WEIGHT / l,
                Kind::Morph => morph_weight(e) / l,
            })
            .collect();
        let locks = vec![meshopt::SimplifyVertex::None; self.pos.len()];
        assert!(self.kinds.len() <= MAX_ATTRS);
        meshopt::simplify_with_attributes_and_locks_decoder(
            &self.idx,
            &self.pos,
            &self.attrs,
            &weights,
            self.kinds.len() * std::mem::size_of::<f32>(),
            &locks,
            0,
            e,
            meshopt::SimplifyOptions::ErrorAbsolute | meshopt::SimplifyOptions::Sparse,
            None,
        )
    }
}

/// Меш из треугольников `idx` (номера вершин `base`): только нужные вершины, в порядке первого
/// использования после перестановки треугольников под кэш вершин видеокарты; все атрибуты и
/// цели формы — исходные, кроме нормалей, если даны другие (`nrm`, по вершинам `base`).
fn compact(base: &Mesh, idx: &[u32], nrm: Option<Vec<[f32; 3]>>) -> Mesh {
    let n = base.count_vertices();
    let idx = meshopt::optimize_vertex_cache(idx, n);
    let mut remap = vec![u32::MAX; n];
    let mut order: Vec<u32> = Vec::new();
    let idx: Vec<u32> = idx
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
    let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD);
    for (attr, values) in base.attributes() {
        mesh.insert_attribute(attr.clone(), pick(values, &order));
    }
    if let Some(nrm) = nrm {
        mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, pick(&VertexAttributeValues::Float32x3(nrm), &order));
    }
    mesh.insert_indices(if order.len() < u16::MAX as usize { Indices::U16(idx.iter().map(|&i| i as u16).collect()) } else { Indices::U32(idx) });
    if let Some(m) = base.get_morph_targets().filter(|m| m.len() % n == 0) {
        let targets = m.len() / n;
        let picked: Vec<MorphAttributes> = (0..targets).flat_map(|t| order.iter().map(move |&v| m[t * n + v as usize])).collect();
        mesh.set_morph_targets(picked);
        if let Some(names) = base.morph_target_names() {
            mesh.set_morph_target_names(names.to_vec());
        }
    }
    mesh
}

/// Значения атрибута для вершин `order`.
fn pick(values: &VertexAttributeValues, order: &[u32]) -> VertexAttributeValues {
    use VertexAttributeValues as V;
    macro_rules! pick {
        ($($v:ident),* $(,)?) => {
            match values {
                $(V::$v(a) => V::$v(order.iter().map(|&i| a[i as usize]).collect()),)*
            }
        };
    }
    pick!(
        Uint8, Uint8x2, Uint8x4, Sint8, Sint8x2, Sint8x4, Unorm8, Unorm8x2, Unorm8x4, Snorm8, Snorm8x2, Snorm8x4, Uint16, Uint16x2, Uint16x4, Sint16, Sint16x2, Sint16x4, Unorm16, Unorm16x2,
        Unorm16x4, Snorm16, Snorm16x2, Snorm16x4, Float16, Float16x2, Float16x4, Float32, Float32x2, Float32x3, Float32x4, Uint32, Uint32x2, Uint32x3, Uint32x4, Sint32, Sint32x2, Sint32x3, Sint32x4,
        Float64, Float64x2, Float64x3, Float64x4, Unorm10_10_10_2, Unorm8x4Bgra,
    )
}

/// Расстояние от точки до треугольника.
#[cfg(test)]
pub fn to_triangle(p: Vec3, a: Vec3, b: Vec3, c: Vec3) -> f32 {
    let n = (b - a).cross(c - a);
    if n.length_squared() > 1e-14 {
        let n = n.normalize();
        let q = p - n * (p - a).dot(n);
        let inside = [(a, b), (b, c), (c, a)].iter().all(|&(u, v)| (v - u).cross(q - u).dot(n) >= 0.0);
        if inside {
            return (p - q).length();
        }
    }
    let seg = |u: Vec3, v: Vec3| {
        let t = ((p - u).dot(v - u) / (v - u).length_squared().max(1e-14)).clamp(0.0, 1.0);
        p.distance(u + (v - u) * t)
    };
    seg(a, b).min(seg(b, c)).min(seg(c, a))
}

#[cfg(test)]
pub mod stats {
    use super::*;

    /// Меши людей из glb, как в игре (ткань — одним слоем): (деталь, материал, меш).
    pub fn person_meshes(path: &str) -> Vec<(String, String, Mesh)> {
        person_meshes_raw(path).into_iter().map(|(name, mat, mesh, _)| (name, mat, mesh)).collect()
    }

    /// То же и сколько индексов у меша было в файле.
    pub fn person_meshes_raw(path: &str) -> Vec<(String, String, Mesh, usize)> {
        use bevy::gltf::gltf;
        let bytes = std::fs::read(path).unwrap();
        let doc = gltf::Gltf::from_slice(&bytes).unwrap();
        let blob = doc.blob.clone().unwrap();
        let mut out = Vec::new();
        for m in doc.meshes() {
            for p in m.primitives() {
                let r = p.reader(|_| Some(&blob[..]));
                let Some(joints) = r.read_joints(0) else { continue };
                let pos: Vec<[f32; 3]> = r.read_positions().unwrap().collect();
                let n = pos.len();
                let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default())
                    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, pos)
                    .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, r.read_normals().unwrap().collect::<Vec<_>>())
                    .with_inserted_attribute(Mesh::ATTRIBUTE_JOINT_INDEX, VertexAttributeValues::Uint16x4(joints.into_u16().collect()))
                    .with_inserted_attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT, r.read_weights(0).unwrap().into_f32().collect::<Vec<_>>())
                    .with_inserted_indices(Indices::U32(r.read_indices().unwrap().into_u32().collect()));
                if let Some(uv) = r.read_tex_coords(0) {
                    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uv.into_f32().collect::<Vec<_>>());
                }
                if let Some(t) = r.read_tangents() {
                    mesh.insert_attribute(Mesh::ATTRIBUTE_TANGENT, t.collect::<Vec<_>>());
                }
                let mut morphs = Vec::new();
                for (ps, ns, ts) in r.read_morph_targets() {
                    let ps: Vec<[f32; 3]> = ps.map_or(vec![[0.0; 3]; n], |i| i.collect());
                    let ns: Vec<[f32; 3]> = ns.map_or(vec![[0.0; 3]; n], |i| i.collect());
                    let ts: Vec<[f32; 3]> = ts.map_or(vec![[0.0; 3]; n], |i| i.collect());
                    morphs.extend((0..n).map(|v| MorphAttributes::new(ps[v].into(), ns[v].into(), ts[v].into())));
                }
                if !morphs.is_empty() {
                    mesh.set_morph_targets(morphs);
                }
                let mat = p.material().name().unwrap_or("").to_string();
                let whole = mesh.indices().unwrap().len();
                crate::mesh_order::order(&mut mesh);
                let mesh = one_layer(&mesh).unwrap_or(mesh);
                out.push((m.name().unwrap_or("").to_string(), mat, mesh, whole));
            }
        }
        out
    }

    /// Сколько треугольников у ступеней настоящих деталей и сколько времени уходит на упрощение:
    /// `cargo test --release person_lod::stats -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn print_step_stats() {
        let filter = std::env::var("MRPG_STATS_FILTER").unwrap_or_default();
        let mut total = [0usize; ERRORS.len() + 1];
        let (mut bytes, mut morph) = (0u64, 0u64);
        let mut by_level = [0u64; ERRORS.len()];
        let t0 = std::time::Instant::now();
        for path in ["assets/models/humans.glb", "assets/models/armor.glb", "assets/models/hair.glb"] {
            let meshes = person_meshes(path);
            let names: std::collections::HashSet<String> = meshes.iter().map(|m| m.0.clone()).collect();
            for (name, mat, mesh) in meshes.iter() {
                if !name.contains(filter.as_str()) {
                    continue;
                }
                // Как в игре (`CharacterModels::person_meshes`): вблизи — `.lod0` и детали без неё,
                // вдали — всё, кроме `.lod0` и верхних слоёв волос.
                let fine = name.ends_with(".lod0");
                let near = !names.contains(&format!("{name}.lod0"));
                let far = !fine && crate::crowd_lod::PartLod::of(name, mat) != crate::crowd_lod::PartLod::Shell;
                let levels = match (near, far) {
                    (true, true) => 0..ERRORS.len(),
                    (true, false) => 0..FINE_LEVELS,
                    _ => FAR_FIRST..ERRORS.len(),
                };
                let tris = mesh.indices().unwrap().len() / 3;
                let t = std::time::Instant::now();
                let steps = build(mesh, levels, Shape::of(name, mat), &human_poses());
                let ms = t.elapsed().as_secs_f32() * 1000.0;
                let at = |level: usize| steps.iter().rev().find(|c| (c.0 as usize) <= level).map_or(tris, |c| c.2);
                total[0] += tris;
                for (l, t) in total.iter_mut().skip(1).enumerate() {
                    *t += at(l);
                }
                let row: Vec<String> = (0..ERRORS.len()).map(|l| at(l).to_string()).collect();
                let mesh_area = |m: &Mesh| {
                    let Some(VertexAttributeValues::Float32x3(p)) = m.attribute(Mesh::ATTRIBUTE_POSITION) else { return 0.0 };
                    area(p, &m.indices().unwrap().iter().map(|i| i as u32).collect::<Vec<_>>())
                };
                for c in &steps {
                    bytes += crate::gpu_upload::mesh_upload_bytes(&c.1).unwrap_or(0);
                    by_level[c.0 as usize] += crate::gpu_upload::mesh_upload_bytes(&c.1).unwrap_or(0);
                    morph += c.1.get_morph_targets().map_or(0, |m| std::mem::size_of_val(m) as u64);
                }
                let a0 = mesh_area(mesh);
                let areas: Vec<String> = steps.iter().map(|c| format!("{:.0}", 100.0 * mesh_area(&c.1) / a0)).collect();
                eprintln!("{name:24} {mat:22} {tris:6} → {} ({ms:.0} мс; площадь {}%)", row.join(" "), areas.join(" "));
            }
        }
        eprintln!("ВСЕГО {} → {:?} за {:.1} с; копии {:.1} МБ, из них цели формы {:.1} МБ", total[0], &total[1..], t0.elapsed().as_secs_f32(), bytes as f64 / 1e6, morph as f64 / 1e6);
        eprintln!("МБ по ступеням: {:?}", by_level.map(|b| (b as f64 / 1e5).round() / 10.0));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::TAU;

    /// Угол пикселя: 1080 строк, вертикальный обзор 80°.
    fn px_1080() -> f32 {
        2.0 * 40f32.to_radians().tan() / 1080.0
    }

    /// Ступень видна только там, где её допуск у ближней точки человека не больше полпикселя;
    /// ступени идут по порядку; у края запас против мигания.
    #[test]
    fn levels_keep_error_below_half_pixel() {
        let px = px_1080();
        let mut level = 0;
        for d in (0..4000).map(|i| i as f32 * 0.1) {
            let next = level_for(d, px, level);
            assert!(next >= level, "на {d} м ступень {next} после {level}");
            level = next;
            if level > 0 {
                let e = ERRORS[level as usize - 1];
                assert!(e / (d - RADIUS) <= MAX_PX * px * 1.0001, "ступень {level} на {d} м");
            }
        }
        assert_eq!(level as usize, ERRORS.len());
        // 1080 строк, обзор 80°: 1 мм — с ~2,4 м, 4 мм — с ~6 м, 16 мм — с ~22 м.
        let first = |l: u8| (0..40000).map(|i| i as f32 * 0.01).find(|&d| level_for(d, px, 0) >= l).unwrap();
        for (e, at) in [(0.001, 2.4), (0.004, 6.25), (0.016, 21.7)] {
            assert_eq!(ERRORS[level_of(e) as usize - 1], e);
            assert!((first(level_of(e)) - (at + HYST)).abs() < 0.2, "{e} м с {} м", first(level_of(e)));
        }
        // У края: идущий к камере держит ступень до самого края, уходящий берёт её с запасом.
        let edge = start(ERRORS[3], px);
        assert_eq!(level_for(edge + 0.2, px, 3), 3);
        assert_eq!(level_for(edge + 0.2, px, 4), 4);
        assert_eq!(level_for(edge - 0.01, px, 4), 3);
        // Без камеры с перспективой — исходные меши.
        assert_eq!(level_for(500.0, f32::INFINITY, 0), 0);
    }

    #[test]
    fn mesh_for_picks_coarsest_ready_step() {
        let base: Handle<Mesh> = Handle::default();
        let a: Handle<Mesh> = Handle::Uuid(bevy::asset::uuid::Uuid::from_u128(1), default());
        let b: Handle<Mesh> = Handle::Uuid(bevy::asset::uuid::Uuid::from_u128(2), default());
        let mut steps = PersonSteps::default();
        steps.insert(base.id(), 3, b.clone());
        steps.insert(base.id(), 1, a.clone());
        assert_eq!(steps.generation(), 2);
        assert_eq!(steps.mesh_for(&base, 0), &base);
        assert_eq!(steps.mesh_for(&base, 1), &base);
        assert_eq!(steps.mesh_for(&base, 2), &a);
        assert_eq!(steps.mesh_for(&base, 4), &b);
        assert_eq!(steps.mesh_for(&base, 7), &b);
        let other: Handle<Mesh> = Handle::Uuid(bevy::asset::uuid::Uuid::from_u128(3), default());
        assert_eq!(steps.mesh_for(&other, 7), &other);
    }

    /// Правая рука от плеча до запястья: трубка радиусом 4,5 см, плотная сетка, шов развёртки,
    /// вес плеча и предплечья смешивается у локтя; цели формы — «полнее» и «худее».
    fn arm() -> (Mesh, Vec3) {
        let (shoulder, elbow) = (crate::rig::rest_position(Bone::UpperArmR as usize), crate::rig::rest_position(Bone::ForearmR as usize));
        let wrist = elbow - Vec3::Y * 0.264;
        let (around, rings) = (48usize, 60usize);
        let r = 0.045;
        let (mut pos, mut nrm, mut uv, mut joints, mut weights) = (vec![], vec![], vec![], vec![], vec![]);
        let (mut heavy, mut thin) = (vec![], vec![]);
        for i in 0..=rings {
            let t = i as f32 / rings as f32;
            let y = shoulder.y + (wrist.y - shoulder.y) * t;
            // Смешивание весов у локтя на ±5 см (плавная ступенька).
            let s = ((elbow.y + 0.05 - y) / 0.1).clamp(0.0, 1.0);
            let w = s * s * (3.0 - 2.0 * s);
            for j in 0..=around {
                let a = j as f32 / around as f32 * TAU;
                let n = Vec3::new(a.cos(), 0.0, a.sin());
                pos.push((Vec3::new(shoulder.x, y, elbow.z) + n * r).to_array());
                nrm.push(n.to_array());
                uv.push([j as f32 / around as f32 * 0.3, t * 0.5]);
                joints.push([Bone::UpperArmR as u16, Bone::ForearmR as u16, 0, 0]);
                weights.push([1.0 - w, w, 0.0, 0.0]);
                // Полнее — сильнее в середине плеча, худее — равномерно.
                let bulge = (t * std::f32::consts::PI).sin();
                heavy.push(MorphAttributes::new(n * 0.012 * bulge, Vec3::ZERO, Vec3::ZERO));
                thin.push(MorphAttributes::new(-n * 0.006, Vec3::ZERO, Vec3::ZERO));
            }
        }
        let mut idx = vec![];
        let row = around as u32 + 1;
        for i in 0..rings as u32 {
            for j in 0..around as u32 {
                let (a, b, c, d) = (i * row + j, i * row + j + 1, (i + 1) * row + j, (i + 1) * row + j + 1);
                idx.extend_from_slice(&[a, c, b, b, c, d]);
            }
        }
        let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default())
            .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, pos)
            .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, nrm)
            .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uv)
            .with_inserted_attribute(Mesh::ATTRIBUTE_JOINT_INDEX, VertexAttributeValues::Uint16x4(joints))
            .with_inserted_attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT, weights)
            .with_inserted_indices(Indices::U32(idx));
        mesh.set_morph_targets(heavy.into_iter().chain(thin).collect());
        mesh.set_morph_target_names(vec!["heavy".into(), "thin".into()]);
        (mesh, elbow)
    }

    /// Вершины меша `mesh` с весами целей формы `morph` в позе `pose` (матрицы скина).
    fn deformed(mesh: &Mesh, pose: &[Mat4; BONES], morph: [f32; 2]) -> Vec<Vec3> {
        let Some(VertexAttributeValues::Float32x3(pos)) = mesh.attribute(Mesh::ATTRIBUTE_POSITION) else { panic!() };
        let Some(VertexAttributeValues::Uint16x4(j)) = mesh.attribute(Mesh::ATTRIBUTE_JOINT_INDEX) else { panic!() };
        let Some(VertexAttributeValues::Float32x4(w)) = mesh.attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT) else { panic!() };
        let m = mesh.get_morph_targets().unwrap();
        let n = pos.len();
        (0..n)
            .map(|v| {
                let p = Vec3::from(pos[v]) + morph[0] * m[v].position + morph[1] * m[n + v].position;
                (0..4).map(|k| w[v][k] * pose[j[v][k] as usize].transform_point3(p)).sum()
            })
            .collect()
    }

    fn triangles(mesh: &Mesh) -> Vec<u32> {
        mesh.indices().unwrap().iter().map(|i| i as u32).collect()
    }

    /// Насколько дальше всего исходные вершины от поверхности копии (обе — в позе и форме).
    fn deviation(full: &[Vec3], simple: &[Vec3], tris: &[u32]) -> f32 {
        full.iter()
            .map(|&p| tris.chunks_exact(3).map(|t| to_triangle(p, simple[t[0] as usize], simple[t[1] as usize], simple[t[2] as usize])).fold(f32::INFINITY, f32::min))
            .fold(0.0, f32::max)
    }

    /// Второй слой: те же точки, обратные нормали и обход, `shift` — отличие в весах костей.
    fn with_back(mesh: &Mesh, shift: f32) -> Mesh {
        let twice = |v: &VertexAttributeValues| {
            let n = v.len() as u32;
            pick(v, &(0..n).chain(0..n).collect::<Vec<_>>())
        };
        let mut out = Mesh::new(PrimitiveTopology::TriangleList, mesh.asset_usage);
        for (attr, values) in mesh.attributes() {
            out.insert_attribute(attr.clone(), twice(values));
        }
        let n = mesh.count_vertices();
        let Some(VertexAttributeValues::Float32x3(nrm)) = out.attribute_mut(Mesh::ATTRIBUTE_NORMAL) else { panic!() };
        nrm[n..].iter_mut().for_each(|v| *v = v.map(|x| -x));
        let Some(VertexAttributeValues::Float32x4(w)) = out.attribute_mut(Mesh::ATTRIBUTE_JOINT_WEIGHT) else { panic!() };
        w[n..].iter_mut().for_each(|w| w[0] += shift);
        let idx = triangles(mesh);
        out.insert_indices(Indices::U32(idx.iter().copied().chain(idx.chunks_exact(3).flat_map(|t| [t[0], t[2], t[1]].map(|v| v + n as u32))).collect()));
        let m = mesh.get_morph_targets().unwrap();
        out.set_morph_targets(m.chunks_exact(n).flat_map(|t| t.iter().chain(t)).copied().collect());
        out
    }

    /// От двухслойной ткани остаётся лицо со всеми атрибутами; что не двойная ткань целиком — не
    /// трогаем: у неё с двух сторон стало бы видно то, чего раньше не было.
    #[test]
    fn cloth_keeps_its_front_layer() {
        let (front, _) = arm();
        let one = one_layer(&with_back(&front, 0.0)).unwrap();
        assert_eq!((one.count_vertices(), triangles(&one).len()), (front.count_vertices(), triangles(&front).len()));
        assert_eq!(one.asset_usage, front.asset_usage);
        assert_eq!(one.get_morph_targets().unwrap().len(), front.get_morph_targets().unwrap().len());
        let normals = |m: &Mesh| {
            let (Some(VertexAttributeValues::Float32x3(p)), Some(VertexAttributeValues::Float32x3(n))) = (m.attribute(Mesh::ATTRIBUTE_POSITION), m.attribute(Mesh::ATTRIBUTE_NORMAL)) else { panic!() };
            let axis = crate::rig::rest_position(Bone::UpperArmR as usize);
            // Наружу от оси рукава.
            p.iter().zip(n).filter(|(p, n)| (Vec3::from(**p) - axis).with_y(0.0).dot(Vec3::from(**n)) > 0.0).count()
        };
        assert_eq!(normals(&one), front.count_vertices());
        assert!(one_layer(&front).is_none());
        assert!(one_layer(&with_back(&front, 0.1)).is_none());
        // Настоящие модели: вся ткань — одним слоем, и второго у неё не осталось.
        let mut cloth = std::collections::HashSet::new();
        for path in ["assets/models/humans.glb", "assets/models/armor.glb", "assets/models/hair.glb"] {
            for (name, mat, mesh, whole) in stats::person_meshes_raw(path) {
                let tris = triangles(&mesh).len();
                assert!(tris == whole || tris * 2 == whole, "{name} {mat}: {tris} из {whole}");
                if tris < whole {
                    cloth.insert(name);
                    assert!(one_layer(&mesh).is_none());
                }
            }
        }
        for name in ["tunic.byz", "tunic.byz.lod0", "tunic.court", "trousers", "wraps.lod0", "mail", "gambeson"] {
            assert!(cloth.contains(name), "{name} — в два слоя");
        }
        assert!(!cloth.contains("body.head") && !cloth.contains("chlamys"));
    }

    /// Копии легче исходной, их вершины — исходные со всеми атрибутами (кроме подобранных нормалей)
    /// и целями формы, а поверхность в покое не дальше допуска при любом телосложении. В крайних
    /// позах (локоть согнут круче прямого угла) у самого сгиба — до 1,3 допуска: это 0,65 пикселя
    /// там, где ступень только сменилась.
    #[test]
    fn steps_stay_within_error_in_poses_and_shapes() {
        let (mesh, _) = arm();
        let full_tris = triangles(&mesh).len() / 3;
        let steps = build(&mesh, 0..ERRORS.len(), Shape::Solid, &human_poses());
        assert!(!steps.is_empty());
        let Some(VertexAttributeValues::Float32x3(pos)) = mesh.attribute(Mesh::ATTRIBUTE_POSITION) else { panic!() };
        let poses = [[Mat4::IDENTITY; BONES]].into_iter().chain(sample_poses().map(|p| crate::rig::skin_matrices(&p))).collect::<Vec<_>>();
        let mut last = full_tris;
        let mut worst = [0.0f32; 2];
        for (k, copy, tris) in &steps {
            let e = ERRORS[*k as usize];
            assert_eq!(*tris, triangles(copy).len() / 3);
            assert!(*tris < last, "допуск {e}: {tris} треугольников, у прежней {last}");
            last = *tris;
            // Вершины копии — исходные: те же положение, развёртка, веса и цели формы.
            let Some(VertexAttributeValues::Float32x3(cpos)) = copy.attribute(Mesh::ATTRIBUTE_POSITION) else { panic!() };
            let cm = copy.get_morph_targets().unwrap();
            assert_eq!(cm.len(), cpos.len() * 2);
            assert_eq!(copy.morph_target_names().unwrap(), ["heavy", "thin"]);
            let m = mesh.get_morph_targets().unwrap();
            for (i, p) in cpos.iter().enumerate() {
                let v = pos.iter().position(|q| q == p).unwrap();
                assert_eq!(cm[i], m[v]);
                assert_eq!(cm[cpos.len() + i], m[pos.len() + v]);
            }
            for attr in [Mesh::ATTRIBUTE_NORMAL, Mesh::ATTRIBUTE_UV_0, Mesh::ATTRIBUTE_JOINT_INDEX, Mesh::ATTRIBUTE_JOINT_WEIGHT] {
                assert_eq!(copy.attribute(attr).unwrap().len(), cpos.len());
            }
            let ctris = triangles(copy);
            for (pi, pose) in poses.iter().enumerate() {
                for morph in [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]] {
                    let dev = deviation(&deformed(&mesh, pose, morph), &deformed(copy, pose, morph), &ctris);
                    println!("допуск {e} м, поза {pi}, форма {morph:?}: {:.2} допуска, треугольников {tris} из {full_tris}", dev / e);
                    worst[pi.min(1)] = worst[pi.min(1)].max(dev / e);
                }
            }
        }
        assert!(worst[0] <= 1.05 && worst[1] <= 1.3, "отклонение в покое и в крайних позах, в допусках: {worst:?}");
        // Грубые ступени заметно легче: трубка в 4,5 см — почти без колец.
        assert!(last * 10 < full_tris, "самая грубая копия: {last} из {full_tris}");
    }
}

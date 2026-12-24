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
//! для буфера глубины ложится в тонкий слой у самого купола (`graphics::FAR_LAYER`; порядок
//! дальних склонов при этом сохраняется). Внутри старой карты и ближе купола землю рисует сама карта — там дальние
//! участки прячутся (вершины уходят под землю, остаток режет фрагментный шейдер).
//!
//! Меш участка держит только форму: ровные места сложены из крупных треугольников, мелкие стоят
//! там, где без них склон сдвинулся бы на экране заметнее полпикселя ([`simplify`]). Всё, от чего
//! зависит цвет (нормаль, лес, складки, горизонт к низкому солнцу), лежит по узлам полной сетки в
//! двух общих картинках ([`FarMaps`]): точка берёт те же числа, что и раньше с вершин.
//!
//! Красят горы не участки, а лист во весь экран ([`by_screen`]). Вдали треугольник — одна-две точки
//! экрана, а видеокарта считает цвет четвёрками точек на каждый треугольник, и каждая точка гор
//! красилась по два-четыре раза. Теперь участок за куполом неба оставляет в предпроходе только
//! глубину, а цвет считается потом, раз на точку: по глубине — место на земле, по карте клеток —
//! какой там участок, по его картинкам — всё остальное (`far_point` в surface.wesl). Участки, видные
//! и ближе купола (игрок у края старой карты и за ним), красят себя сами, как раньше.

use crate::graphics::{FarDraw, SurfaceMaterial};
use crate::level::Mat;
use bevy::asset::RenderAssetUsages;
use bevy::camera::primitives::{Aabb, Frustum};
use bevy::camera::visibility::NoFrustumCulling;
use bevy::image::{ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
use bevy::light::{NotShadowCaster, NotShadowReceiver};
use bevy::math::Vec3A;
use bevy::mesh::{Indices, PrimitiveTopology, VertexAttributeValues};
use bevy::prelude::*;
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::{Extent3d, Origin3d, TexelCopyBufferLayout, TexelCopyTextureInfo, TextureAspect, TextureDimension, TextureFormat};
use bevy::render::renderer::RenderQueue;
use bevy::render::texture::GpuImage;
use bevy::render::{ExtractSchedule, MainWorld, Render, RenderApp, RenderSystems};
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
/// Сколько участков строится одновременно (при 60 кадрах в секунду: за долгий кадр их успевает
/// построиться больше).
const MAX_TASKS: usize = 6;
/// Сколько построенных участков держим про запас (вернулся — не строим заново).
const CACHE: usize = 900;

/// Узлов сетки на сторону участка — и точек на сторону его клетки в картинках [`FarMaps`].
const TILE: usize = CELLS + 1;
/// Клеток в ряду картинки: всего их 1600, а участков бывает не больше полутора тысяч
/// (тест `selection_covers_without_overlap`).
const TILES_SIDE: usize = 40;
/// Сторона картинки, точек.
const ATLAS: usize = TILE * TILES_SIDE;

/// Клеток мира (по [`LEAF`] м) на сторону карты [`FarMaps::cells`].
const WORLD_CELLS: u32 = 1 << LEVELS;
/// Число клетки, где участка нет ([`cell_code`]).
const CELL_EMPTY: u16 = 0x7fff;
/// Разряды места участка в картинках — и его уровня за ними.
const TILE_BITS: u32 = 11;
/// Участок красит себя сам.
const CELL_BY_MESH: u16 = 0x8000;

/// Что записано в клетках мира под участком: его место в картинках, уровень и красит ли он себя
/// сам (читает `far_point` в surface.wesl).
fn cell_code(tile: usize, level: u8, by_mesh: bool) -> u16 {
    tile as u16 | (level as u16) << TILE_BITS | if by_mesh { CELL_BY_MESH } else { 0 }
}

pub struct FarTerrainPlugin;

impl Plugin for FarTerrainPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<TileQueue>().add_systems(Update, (sync_setting, drive, cull).chain());
        let Some(render) = app.get_sub_app_mut(RenderApp) else { return };
        render
            .init_resource::<TileQueue>()
            .add_systems(ExtractSchedule, extract_tiles)
            .add_systems(Render, write_tiles.in_set(RenderSystems::PrepareResources));
    }
}

/// Картинки, из которых дальняя земля берёт всё, что не форма (surface.wesl, `far_unpack`): точка —
/// узел полной сетки участка, у каждого участка своя клетка [`TILE`]×[`TILE`].
#[derive(Resource, Clone)]
struct FarMaps {
    /// Нормаль: x и z.
    normal: Handle<Image>,
    /// Густота леса, затенённость складок, угол горизонта на западе и на востоке ([`horizon_byte`]).
    data: Handle<Image>,
    /// Какой участок показан в каждой клетке мира ([`cell_code`], младший байт — первый).
    cells: Handle<Image>,
}

impl FarMaps {
    fn new(images: &mut Assets<Image>) -> Self {
        let mut add = |format| {
            // Пустая: клетки заливает `write_tiles`, перед тем как участок нарисуется.
            let size = Extent3d { width: ATLAS as u32, height: ATLAS as u32, depth_or_array_layers: 1 };
            let mut image = Image::new_uninit(size, TextureDimension::D2, format, RenderAssetUsages::RENDER_WORLD);
            image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
                address_mode_u: ImageAddressMode::ClampToEdge,
                address_mode_v: ImageAddressMode::ClampToEdge,
                mag_filter: ImageFilterMode::Linear,
                min_filter: ImageFilterMode::Linear,
                ..default()
            });
            images.add(image)
        };
        let (normal, data) = (add(TextureFormat::Rg16Float), add(TextureFormat::Rgba8Unorm));
        let size = Extent3d { width: WORLD_CELLS, height: WORLD_CELLS, depth_or_array_layers: 1 };
        let empty = Image::new_fill(size, TextureDimension::D2, &CELL_EMPTY.to_le_bytes(), TextureFormat::Rg8Unorm, RenderAssetUsages::RENDER_WORLD);
        FarMaps { normal, data, cells: images.add(empty) }
    }
}

/// Клетка картинок одного участка: по четыре байта на узел в каждой.
struct TileMaps {
    normal: Vec<u8>,
    data: Vec<u8>,
}

/// Клетки готовых участков на пути в видеокарту.
#[derive(Resource, Default)]
struct TileQueue {
    maps: Option<FarMaps>,
    tiles: Vec<(usize, TileMaps)>,
    /// Что записать в клетки мира под участками, по порядку.
    cells: Vec<(Key, u16)>,
}

/// Забирает готовые клетки вместе с их участками (в том же кадре): пока прежний кадр рисуется,
/// клетка ещё может быть занята участком, который в новом уже убран.
fn extract_tiles(mut main: ResMut<MainWorld>, mut queue: ResMut<TileQueue>) {
    let Some(mut ready) = main.get_resource_mut::<TileQueue>() else { return };
    if queue.maps.is_none() {
        queue.maps = ready.maps.clone();
    }
    queue.tiles.append(&mut ready.tiles);
    queue.cells.append(&mut ready.cells);
}

fn write_tiles(mut queue: ResMut<TileQueue>, images: Res<RenderAssets<GpuImage>>, render_queue: Res<RenderQueue>) {
    if queue.tiles.is_empty() && queue.cells.is_empty() {
        return;
    }
    let Some((normal, data, cells)) = queue.maps.as_ref().and_then(|m| Some((images.get(&m.normal)?, images.get(&m.data)?, images.get(&m.cells)?))) else {
        return;
    };
    // Квадрат картинки со стороной `side` точек от угла `at`.
    let write = |image: &GpuImage, at: [u32; 2], side: u32, bytes: &[u8]| {
        render_queue.write_texture(
            TexelCopyTextureInfo { texture: &image.texture, mip_level: 0, origin: Origin3d { x: at[0], y: at[1], z: 0 }, aspect: TextureAspect::All },
            bytes,
            TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(bytes.len() as u32 / side), rows_per_image: None },
            Extent3d { width: side, height: side, depth_or_array_layers: 1 },
        );
    };
    for (tile, maps) in std::mem::take(&mut queue.tiles) {
        let at = tile_corner(tile).map(|v| v as u32);
        write(normal, at, TILE as u32, &maps.normal);
        write(data, at, TILE as u32, &maps.data);
    }
    for (k, code) in std::mem::take(&mut queue.cells) {
        let side = 1u32 << k.level;
        write(cells, [k.ix as u32 * side, k.iz as u32 * side], side, &code.to_le_bytes().repeat((side * side) as usize));
    }
}

/// Угол клетки `tile` в картинках, точек.
fn tile_corner(tile: usize) -> [usize; 2] {
    [tile % TILES_SIDE * TILE, tile / TILES_SIDE * TILE]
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
    /// Клетка участка в картинках [`FarMaps`].
    tile: usize,
    entity: Option<Entity>,
    /// Его красит лист во весь экран (`FarDraw::Depth`), а не он сам.
    by_screen: bool,
    /// Нижняя и верхняя высота участка (для отсечения за краем кадра).
    span: (f32, f32),
    /// Рамка того, что рисуется (для отсева закрытого на видеокарте).
    drawn: Aabb,
}

#[derive(Resource, Default)]
struct FarTerrain {
    built: HashMap<Key, Built>,
    /// Строящиеся участки и клетки картинок под них.
    tasks: HashMap<Key, (Task<Chunk>, usize)>,
    /// Свободные клетки картинок.
    free: Vec<usize>,
    /// Показанные участки, построенные по прежним куполу неба и точке экрана: стоят, пока не
    /// готова замена.
    stale: HashSet<Key>,
    shown: HashSet<Key>,
    materials: Option<FarMaterials>,
    /// Листы во весь экран и пробные треугольники ([`spawn_screens`]), если горы красят они.
    screens: Vec<Entity>,
    /// Что записать в клетки мира ([`TileQueue::cells`]).
    cells: Vec<(Key, u16)>,
    /// Где была камера при последнем выборе участков.
    eye: Vec3,
    dome: f32,
    /// С каким SPLIT, куполом неба и точкой экрана построены участки и красит ли горы лист во весь
    /// экран ([`Simple::new`]).
    split: f32,
    mesh_dome: f32,
    mesh_px: f32,
    mesh_screen: bool,
}

impl FarTerrain {
    /// Убирает построенный участок совсем.
    fn forget(&mut self, k: Key, meshes: &mut Assets<Mesh>, commands: &mut Commands) {
        self.stale.remove(&k);
        let Some(b) = self.built.remove(&k) else { return };
        if let Some(e) = b.entity {
            commands.entity(e).despawn();
            self.cells.push((k, CELL_EMPTY));
        }
        meshes.remove(&b.mesh);
        self.free.push(b.tile);
    }

    /// Бросает строящиеся участки, для которых `drop`.
    fn abandon(&mut self, drop: impl Fn(Key) -> bool) {
        let free = &mut self.free;
        self.tasks.retain(|k, (_, tile)| {
            let gone = drop(*k);
            if gone {
                free.push(*tile);
            }
            !gone
        });
    }

    /// Участки, для которых `old`, построены по прежним настройкам: показанные стоят до замены,
    /// остальные сразу долой.
    fn outdate(&mut self, old: impl Fn(Key) -> bool, meshes: &mut Assets<Mesh>, commands: &mut Commands) {
        let keys: Vec<Key> = self.built.keys().copied().filter(|k| old(*k)).collect();
        for k in keys {
            if self.built[&k].entity.is_some() {
                self.stale.insert(k);
            } else {
                self.forget(k, meshes, commands);
            }
        }
        self.abandon(old);
        self.eye = Vec3::splat(f32::MAX);
    }
}

/// Материалы дальней земли; у каждого вида — вблизи (с фото) и вдали (без фото).
struct FarMaterials {
    /// Участки, которые красят себя сами.
    mesh: [Handle<SurfaceMaterial>; 2],
    /// Участки, которые оставляют только глубину.
    depth: Handle<SurfaceMaterial>,
    /// Листы во весь экран.
    screen: [Handle<SurfaceMaterial>; 2],
}

impl FarMaterials {
    fn new(dome: f32, maps: &FarMaps, mats: &mut Assets<SurfaceMaterial>) -> Self {
        let mut add = |mode, far_draw| {
            let mut m = material(mode, dome, maps);
            m.extension.far_draw = far_draw;
            mats.add(m)
        };
        FarMaterials {
            mesh: [1.0, 2.0].map(|mode| add(mode, FarDraw::Mesh)),
            depth: add(1.0, FarDraw::Depth),
            screen: [1.0, 2.0].map(|mode| add(mode, FarDraw::Screen)),
        }
    }

    fn set_dome(&self, dome: f32, mats: &mut Assets<SurfaceMaterial>) {
        for h in self.mesh.iter().chain([&self.depth]).chain(&self.screen) {
            if let Some(mut m) = mats.get_mut(h) {
                m.extension.far.y = dome;
            }
        }
    }
}

/// Красит ли горы за куполом неба лист во весь экран. Место на земле он узнаёт из глубины
/// предпрохода, а тот есть со сглаживанием TAA (эффекты от средних). `MRPG_FAR_SCREEN=0` — нет, как
/// раньше (для замеров «до/после»).
fn by_screen(settings: &crate::settings::Settings, dome: f32) -> bool {
    static OFF: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let off = *OFF.get_or_init(|| std::env::var("MRPG_FAR_SCREEN").is_ok_and(|v| v.trim() == "0"));
    !off && !SCREEN_OFF.load(std::sync::atomic::Ordering::Relaxed) && settings.effects >= 1 && dome >= SCREEN_DOME
}

static SCREEN_OFF: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Горы красят себя сами, как раньше, — для снимка сравнения (`MRPG_TOUR_AB=far`).
pub fn set_screen_off(off: bool) {
    SCREEN_OFF.store(off, std::sync::atomic::Ordering::Relaxed);
}

/// Ближе этого купола неба лист не годится: шейдер у него без того, что видно только вблизи (кочки
/// и камни луга, `far_alpine` в surface.wesl).
const SCREEN_DOME: f32 = 170.0;

/// Насколько дальше купола неба должен быть участок, чтобы его красил лист, м: который красит уже — и
/// прочие.
const SLACK: [f32; 2] = [6.0, 24.0];

/// Всё, что видно от участка, — за куполом неба: ближе его закрывает своя земля старой карты, или
/// он весь дальше купола (на `slack` м).
fn beyond_dome(k: Key, eye: Vec2, dome: f32, slack: f32) -> bool {
    inside_map(k) || rect_distance(eye, k) > dome + slack
}

/// Листы во весь экран: с фото и без. И пробные треугольники без площади — с материалами участков,
/// которые красят себя сами: из города таких не видно, и видеокарта собирала бы их шейдеры, только
/// когда игрок подойдёт к краю карты, а земля там на это время пропадала бы.
fn spawn_screens(m: &FarMaterials, meshes: &mut Assets<Mesh>, commands: &mut Commands) -> Vec<Entity> {
    let triangle = |pos: [[f32; 3]; 3]| {
        Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD)
            .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, pos.to_vec())
            .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0, 1.0, 0.0]; 3])
            .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, vec![[0.0, 2.0]; 3])
            .with_inserted_attribute(Mesh::ATTRIBUTE_UV_1, vec![[0.0f32; 2]; 3])
            .with_inserted_indices(Indices::U32(vec![0, 1, 2]))
    };
    let sheet = meshes.add(triangle([[-1.0, -1.0, 0.0], [3.0, -1.0, 0.0], [-1.0, 3.0, 0.0]]));
    let probe = meshes.add(triangle([[0.0; 3]; 3]).with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, vec![[0.0, SPLIT, 0.0, 1.0]; 3]));
    let sheets = m.screen.iter().map(|h| (&sheet, h, "Дальняя земля: лист во весь экран"));
    let probes = m.mesh.iter().map(|h| (&probe, h, "Дальняя земля: проба шейдера"));
    sheets
        .chain(probes)
        .map(|(mesh, h, name)| {
            commands.spawn((Mesh3d(mesh.clone()), MeshMaterial3d(h.clone()), NoFrustumCulling, NotShadowCaster, NotShadowReceiver, Name::new(name))).id()
        })
        .collect()
}

/// Метка участка дальней земли (для отсечения по направлению взгляда). Краем кадра Bevy его не
/// режет ни у камеры, ни у света: у камеры это делает [`cull`], а в тенях (`fast_cascades`,
/// `fast_views`) участок проверяется по рамке, как все.
#[derive(Component)]
pub struct FarChunk(Key, (f32, f32));

/// Насколько подробно рисовать: (дальность, делить участок ближе стольких его сторон,
/// уровней с фото, уровней с тенью).
/// На низких эффектах (слабые видеокарты) — до 16 км, участков втрое меньше, фото
/// только под ногами и без теней от дальней земли.
fn detail(settings: &crate::settings::Settings) -> (f32, f32, u8, u8) {
    if settings.effects == 0 { (16000.0, 1.4, 1, 0) } else { (FAR_RADIUS, SPLIT, PHOTO_LEVELS, SHADOW_LEVELS + 1) }
}

/// Материал дальней земли: `mode` — 1 (вблизи, с фото) или 2 (вдали, без фото), `dome` — радиус
/// купола неба (ближе внутри старой карты землю рисует карта, дальше глубина поджата).
fn material(mode: f32, dome: f32, maps: &FarMaps) -> SurfaceMaterial {
    let mut m = crate::graphics::surface_material(Mat::Terrain);
    m.extension.far = Vec4::new(mode, dome, PHOTO_LEVELS as f32, m.extension.far.w);
    m.extension.far_rect = map_rect();
    m.extension.far_normal = Some(maps.normal.clone());
    m.extension.far_data = Some(maps.data.clone());
    m.extension.far_cells = Some(maps.cells.clone());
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
    mut images: ResMut<Assets<Image>>,
    mut queue: ResMut<TileQueue>,
    eyes: Query<(&GlobalTransform, &Camera), With<Camera3d>>,
    cameras: crate::detail_lod::Cameras,
    settings: Res<crate::settings::Settings>,
    time: Res<Time<Real>>,
) {
    if !far_active() {
        PENDING.store(0, std::sync::atomic::Ordering::Relaxed);
        // Выключили в настройках — убираем показанное (построенное остаётся в запасе).
        let state = &mut *state;
        for (k, b) in &mut state.built {
            if let Some(e) = b.entity.take() {
                commands.entity(e).despawn();
                state.cells.push((*k, CELL_EMPTY));
            }
        }
        for e in state.screens.drain(..) {
            commands.entity(e).despawn();
        }
        state.shown.clear();
        state.eye = Vec3::splat(f32::MAX);
        return;
    }
    let Some(eye) = crate::graphics::active_camera(&eyes).map(|c| c.translation()) else { return };
    let Some((_, px)) = crate::detail_lod::viewers(&cameras) else { return };
    let px = pixel_step(px);
    let dome = crate::graphics::sky_dome_radius(&settings);
    // Материалы — один раз; радиус купола меняется вместе с настройками.
    if let Some(materials) = &state.materials {
        if (state.dome - dome).abs() > 0.5 {
            materials.set_dome(dome, &mut mats);
            state.eye = Vec3::splat(f32::MAX);
            state.dome = dome;
        }
    } else {
        let maps = queue.maps.get_or_insert_with(|| FarMaps::new(&mut images));
        state.free = (0..TILES_SIDE * TILES_SIDE).rev().collect();
        state.materials = Some(FarMaterials::new(dome, maps, &mut mats));
        state.dome = dome;
    }
    // Кто красит горы — по настройкам.
    let screen = by_screen(&settings, dome);
    if screen == state.screens.is_empty() {
        for e in state.screens.drain(..) {
            commands.entity(e).despawn();
        }
        if screen {
            state.screens = spawn_screens(state.materials.as_ref().unwrap(), &mut meshes, &mut commands);
        }
        state.eye = Vec3::splat(f32::MAX);
    }
    let (radius, split, photo_levels, shadow_levels) = detail(&settings);
    // Морф участков рассчитан на свой SPLIT: сменился — строим заново.
    if (state.split - split).abs() > 1e-3 {
        let all: Vec<Key> = state.built.keys().copied().collect();
        for k in all {
            state.forget(k, &mut meshes, &mut commands);
        }
        state.abandon(|_| true);
        state.shown.clear();
        state.split = split;
        state.mesh_dome = dome;
        state.mesh_px = px;
        state.mesh_screen = screen;
        state.eye = Vec3::splat(f32::MAX);
    }
    // Упрощение рассчитано на точку экрана, на то, кто красит горы, а внутри карты и на купол неба:
    // сменились — участки перестраиваются, а пока стоят прежние.
    if state.mesh_px != px || state.mesh_screen != screen {
        state.outdate(|_| true, &mut meshes, &mut commands);
        state.mesh_px = px;
        state.mesh_screen = screen;
        state.mesh_dome = dome;
    } else if (state.mesh_dome - dome).abs() > 0.5 {
        state.outdate(inside_map, &mut meshes, &mut commands);
        state.mesh_dome = dome;
    }

    // Готовые участки забираем.
    let ready: Vec<(Key, Chunk)> = state.tasks.iter_mut().filter_map(|(k, (t, _))| block_on(future::poll_once(t)).map(|m| (*k, m))).collect();
    let built_now = !ready.is_empty();
    for (k, chunk) in ready {
        // Замена участку по прежним настройкам: старый меш долой, новый ставится ниже в этом же кадре.
        state.forget(k, &mut meshes, &mut commands);
        let Some((_, tile)) = state.tasks.remove(&k) else { continue };
        let (span, drawn) = (height_span(&chunk.mesh), drawn_box(&chunk.mesh, k.spacing()));
        queue.tiles.push((tile, chunk.maps));
        state.built.insert(k, Built { mesh: meshes.add(chunk.mesh), tile, entity: None, by_screen: false, span, drawn });
    }

    // Выбор участков — когда камера сдвинулась или что-то достроилось.
    if eye.distance(state.eye) < 3.0 && !built_now && state.tasks.is_empty() {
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
    let tasks = MAX_TASKS * (time.delta_secs() * 60.0).clamp(1.0, 12.0) as usize;
    for k in missing.into_iter().take(tasks.saturating_sub(state.tasks.len())) {
        // Клеток нет — место освободится ниже, когда из запаса уйдут лишние участки.
        let Some(tile) = state.free.pop() else { break };
        state.tasks.insert(k, (pool.spawn(async move { chunk(k, tile, split, Simple::new(k, split, dome, px, screen)) }), tile));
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
    let gone: Vec<Key> = state.shown.difference(&show).copied().collect();
    let FarTerrain { built, cells, materials, .. } = &mut *state;
    let materials = materials.as_ref().unwrap();
    for k in gone {
        if let Some(b) = built.get_mut(&k)
            && let Some(e) = b.entity.take()
        {
            commands.entity(e).despawn();
            cells.push((k, CELL_EMPTY));
        }
    }
    for &k in &show {
        let Some(b) = built.get_mut(&k) else { continue };
        // Участки выбираются заново не каждый кадр (камера сдвинулась на 3 м): запас — чтобы видное
        // от участка не оказалось ближе купола раньше, чем он начнёт красить себя сам. А новому и
        // уже красящему себя запас больше: на границе он не меняется туда-сюда.
        let on_screen = b.entity.is_some() && b.by_screen;
        let by_screen = screen && beyond_dome(k, p, dome, SLACK[usize::from(!on_screen)]);
        if b.entity.is_some() && b.by_screen == by_screen {
            continue;
        }
        b.by_screen = by_screen;
        cells.push((k, cell_code(b.tile, k.level, !by_screen)));
        let mat = MeshMaterial3d(if by_screen { &materials.depth } else { &materials.mesh[usize::from(k.level >= photo_levels)] }.clone());
        if let Some(e) = b.entity {
            commands.entity(e).insert(mat);
            continue;
        }
        let c = k.center();
        let mut e = commands.spawn((
            Mesh3d(b.mesh.clone()),
            mat,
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
    queue.cells.append(&mut state.cells);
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
            state.forget(k, &mut meshes, &mut commands);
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


/// Угол точки экрана в окне замеров: 1280×720 с обзором 80°.
#[cfg(test)]
const PX_720: f32 = 0.002_331;

/// Участок для проверки видимости (`level::view_census`).
#[cfg(test)]
pub struct ViewChunk {
    pub name: String,
    /// Сдвиг меша.
    pub at: Vec3,
    /// Его красит лист во весь экран: глубина у каждой точки своя (far_depth.wesl).
    pub by_screen: bool,
    /// Меш, каким его рисует surface_vertex.wesl, и его рамка.
    pub build: Box<dyn Fn() -> (Mesh, Aabb) + Send + Sync>,
}

/// Участки, которые рисовались бы из `eye` (высокие настройки); без `simple` — полной сеткой, без
/// `screen` — каждый красит себя сам.
#[cfg(test)]
pub fn view_chunks(eye: Vec3, dome: f32, simple: bool, screen: bool) -> Vec<ViewChunk> {
    let mut keys = Vec::new();
    select(eye, dome, (FAR_RADIUS, SPLIT), &mut keys);
    let chunk = |k: Key| -> ViewChunk {
        let c = k.center();
        let at = Vec3::new(c.x, 0.0, c.y);
        let build = move || {
            let mut m = chunk(k, 0, SPLIT, Simple::new(k, SPLIT, dome, pixel_step(PX_720), screen).filter(|_| simple)).mesh;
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
        let by_screen = screen && beyond_dome(k, Vec2::new(eye.x, eye.z), dome, SLACK[1]);
        ViewChunk { name: format!("уровень {} ({}, {})", k.level, k.ix, k.iz), at, by_screen, build: Box::new(build) }
    };
    keys.into_iter().map(chunk).collect()
}

/// Спрятана ли точка дальней земли под старой картой (ближе купола неба), как `far_hidden` в
/// far_land.wesl.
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
/// опусканием у края старой карты (far_land.wesl). Ушедшее глубоко под старую карту не в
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

/// Насколько ниже воды лежит дно открытого моря, м. Вода там непрозрачна, и дно нужно ровным
/// (меньше треугольников), но не под самой водой: у горизонта два метра по высоте — сотые доли
/// точки экрана, и дно проступало сквозь море точками.
const OPEN_SEA_DEPTH: f32 = 30.0;

/// Высота дальней земли. Дно открытого моря (дальше карты глубин воды) — ровное
/// ([`OPEN_SEA_DEPTH`]). Ближе дно — настоящее: сквозь воду у берега видно отмели, как на самой
/// карте.
fn far_height(x: f32, z: f32, s: f32) -> f32 {
    let h = crate::level::height_lod(x, z, s);
    let r = map_rect();
    let out = (r.x - x).max(x - r.y).max(r.z - z).max(z - r.w);
    // Пока море — в карте глубин воды (water.rs, до 3,6 км), дно настоящее.
    let t = ((out - 2300.0) / 400.0).clamp(0.0, 1.0);
    let k = t * t * (3.0 - 2.0 * t);
    h + (h.max(crate::level::WATER_Y - OPEN_SEA_DEPTH) - h) * k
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

/// Построенный участок: меш и его клетка картинок [`FarMaps`].
struct Chunk {
    mesh: Mesh,
    maps: TileMaps,
}

/// Номер узла сетки участка.
fn node(i: usize, j: usize) -> usize {
    j * TILE + i
}

/// Высоты узлов участка и на сколько каждый сдвигается к сетке участка на уровень грубее.
struct Heights {
    y: Vec<f32>,
    shift: Vec<f32>,
}

impl Heights {
    /// Диагональ клетки (i, j): `true` — из её угла (0, 0) в (1, 1). Она идёт между ближайшими по
    /// высоте углами: меньше «пилы» на склонах.
    fn diagonal(&self, i: usize, j: usize) -> bool {
        let y = |i, j| self.y[node(i, j)];
        (y(i, j) - y(i + 1, j + 1)).abs() <= (y(i + 1, j) - y(i, j + 1)).abs()
    }

    /// Высота и сдвиг полной сетки в середине клетки (i, j) — на её диагонали.
    fn middle(&self, i: usize, j: usize) -> [f32; 2] {
        let (a, b) = if self.diagonal(i, j) { (node(i, j), node(i + 1, j + 1)) } else { (node(i + 1, j), node(i, j + 1)) };
        [0.5 * (self.y[a] + self.y[b]), 0.5 * (self.shift[a] + self.shift[b])]
    }

    /// Два треугольника клетки (i, j) полной сетки.
    fn cell(&self, i: usize, j: usize) -> [u32; 6] {
        let (a, b, c, d) = (node(i, j) as u32, node(i + 1, j) as u32, node(i + 1, j + 1) as u32, node(i, j + 1) as u32);
        if self.diagonal(i, j) { [a, c, b, a, d, c] } else { [a, d, b, b, d, c] }
    }

    /// Все треугольники полной сетки.
    fn full(&self) -> Vec<u32> {
        (0..CELLS * CELLS).flat_map(|k| self.cell(k % CELLS, k / CELLS)).collect()
    }
}

/// Высоты участка: с каймой в один узел (для нормалей на краю) и узлов со сдвигом.
fn heights(k: Key) -> (Vec<f32>, Heights) {
    let n = TILE;
    let s = k.spacing();
    let o = k.min();
    let w = n + 2;
    let mut h = vec![0.0f32; w * w];
    for j in 0..w {
        for i in 0..w {
            let x = o.x + (i as f32 - 1.0) * s;
            let z = o.y + (j as f32 - 1.0) * s;
            h[j * w + i] = far_height(x, z, s);
        }
    }
    // Морф к участку на уровень грубее (как в CDLOD): у дальнего края своей дальности узлы
    // плавно встают на его сетку (чётные — на его высоты, нечётные — на его рёбра), и на стыке
    // с грубым соседом нет ни щели, ни стенки «юбки».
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
    let y: Vec<f32> = (0..n * n).map(|v| h[(v / n + 1) * w + v % n + 1]).collect();
    let shift = (0..n * n).map(|v| coarse(v % n, v / n) - y[v]).collect();
    (h, Heights { y, shift })
}

/// Участок: меш и карты; `tile` — его клетка картинок, `simple` — упрощение, `None` — полная сетка.
/// По краям меша «юбка» (стенка вниз): на стыке участков разной подробности не видно щелей.
fn chunk(k: Key, tile: usize, split: f32, simple: Option<Simple>) -> Chunk {
    let n = TILE;
    let s = k.spacing();
    let o = k.min();
    let c = k.center();
    let (h, grid) = heights(k);
    // Горизонт к вечернему и утреннему солнцу и складки рельефа — на редкой сетке: по горизонту
    // склоны и подножия уходят в тень гор раньше вершин (surface.wesl).
    let g = CELLS / (HZ_GRID - 1);
    let rough: Vec<Vec3> = (0..HZ_GRID * HZ_GRID)
        .map(|v| {
            let (i, j) = (v % HZ_GRID * g, v / HZ_GRID * g);
            let p = Vec2::new(o.x + i as f32 * s, o.y + j as f32 * s);
            let y = grid.y[node(i, j)];
            Vec3::new(cavity(p, y, s), horizon(p, y + 1.0, SUN_WEST, s), horizon(p, y + 1.0, SUN_EAST, s))
        })
        .collect();
    let rough_at = |i: usize, j: usize| {
        let (fx, fz) = (i as f32 / g as f32, j as f32 / g as f32);
        let (gi, gj) = ((fx as usize).min(HZ_GRID - 2), (fz as usize).min(HZ_GRID - 2));
        let (tx, tz) = (fx - gi as f32, fz - gj as f32);
        let v = gj * HZ_GRID + gi;
        rough[v].lerp(rough[v + 1], tx).lerp(rough[v + HZ_GRID].lerp(rough[v + HZ_GRID + 1], tx), tz)
    };
    let mut nrm = Vec::with_capacity(n * n);
    let mut maps = TileMaps { normal: Vec::with_capacity(n * n * 4), data: Vec::with_capacity(n * n * 4) };
    let w = n + 2;
    for j in 0..n {
        for i in 0..n {
            let (l, r) = (h[(j + 1) * w + i], h[(j + 1) * w + i + 2]);
            let (d, u) = (h[j * w + i + 1], h[(j + 2) * w + i + 1]);
            let nn = Vec3::new(l - r, 2.0 * s, d - u).normalize();
            nrm.push(nn.to_array());
            maps.normal.extend([nn.x, nn.z].into_iter().flat_map(|v| half(v).to_le_bytes()));
            // Густота леса (её же берёт лес вокруг игрока), складки рельефа, горизонт.
            let forest = crate::level::mountains::forest(o.x + i as f32 * s, o.y + j as f32 * s, grid.y[node(i, j)], 1.0 - nn.y);
            let r = rough_at(i, j);
            maps.data.extend([unorm(forest), unorm(r.x), horizon_byte(r.y), horizon_byte(r.z)]);
        }
    }
    // Вдали сетка через каждую CELLS-ю долю участка у горизонта ложится по нескольку
    // треугольников на точку экрана, и видеокарта красит каждую точку много раз. Остаются только
    // те узлы, без которых склон на экране сдвинулся бы (`simplify`).
    let mut idx = match simple {
        Some(simple) => simplify(&grid, simple),
        None => grid.full(),
    };
    let mut used = vec![false; n * n];
    for &v in &idx {
        used[v as usize] = true;
    }
    // Юбка: по каждому краю — копия его узлов ниже на пару шагов сетки. Наружу смотрит одна
    // сторона: щель между участками видна только из-за края ближнего, и в ней — стенка дальнего.
    // Нормаль и карты у неё те же, что у земли над ней: в щели тоньше точки она незаметна.
    let edges: [Vec<usize>; 4] =
        [(0..n).map(|i| node(i, 0)).collect(), (0..n).map(|j| node(CELLS, j)).collect(), (0..n).rev().map(|i| node(i, CELLS)).collect(), (0..n).rev().map(|j| node(0, j)).collect()];
    let mut skirt: Vec<usize> = Vec::new();
    for edge in &edges {
        let base = (n * n + skirt.len()) as u32;
        let kept: Vec<usize> = edge.iter().copied().filter(|&v| used[v]).collect();
        for (t, pair) in kept.windows(2).enumerate() {
            let (a, b, a2) = (pair[0] as u32, pair[1] as u32, base + t as u32);
            idx.extend_from_slice(&[a, b, a2, b, a2 + 1, a2]);
        }
        skirt.extend(kept);
    }
    // Только нужные вершины, в порядке первого использования после перестановки треугольников под
    // кэш вершин видеокарты.
    let total = n * n + skirt.len();
    let mut remap = vec![u32::MAX; total];
    let mut order: Vec<usize> = Vec::new();
    let idx: Vec<u32> = meshopt::optimize_vertex_cache(&idx, total)
        .into_iter()
        .map(|v| {
            let r = &mut remap[v as usize];
            if *r == u32::MAX {
                *r = order.len() as u32;
                order.push(v as usize);
            }
            *r
        })
        .collect();
    let drop = s * 2.0 + 4.0;
    let source = |v: usize| if v < n * n { (v, 0.0) } else { (skirt[v - n * n], drop) };
    let corner = tile_corner(tile);
    let pos: Vec<[f32; 3]> = order
        .iter()
        .map(|&v| {
            let (v, down) = source(v);
            [o.x + (v % n) as f32 * s - c.x, grid.y[v] - down, o.y + (v / n) as f32 * s - c.y]
        })
        .collect();
    let normals: Vec<[f32; 3]> = order.iter().map(|&v| nrm[source(v).0]).collect();
    // UV: y — шаг сетки; второй UV — место узла в картинках.
    let uv = vec![[0.0, s]; order.len()];
    let uv_b: Vec<[f32; 2]> = order
        .iter()
        .map(|&v| {
            let v = source(v).0;
            [(corner[0] + v % n) as f32 + 0.5, (corner[1] + v / n) as f32 + 0.5].map(|t| t / ATLAS as f32)
        })
        .collect();
    // Цвет вершины шейдер берёт только здесь: x — насколько сдвинуть узел к сетке грубого участка,
    // y — во сколько сторон участка камера делит участки (SPLIT).
    let col: Vec<[f32; 4]> = order.iter().map(|&v| [grid.shift[source(v).0], split, 0.0, 1.0]).collect();
    let mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD)
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, pos)
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uv)
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_1, uv_b)
        .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, col)
        .with_inserted_indices(Indices::U32(idx));
    Chunk { mesh, maps }
}

fn unorm(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// Число от −1 до 1 в формате половинной точности.
fn half(v: f32) -> u16 {
    let sign = if v < 0.0 { 0x8000 } else { 0 };
    let a = v.abs().min(1.0);
    // Мельче 2⁻¹⁴ — без порядка, шагом 2⁻²⁴.
    let bits = if a < 6.103_515_6e-5 { (a * 16_777_216.0).round() as u32 } else { ((a.to_bits() + (1 << 12)) >> 13) - ((127 - 15) << 10) };
    sign | bits as u16
}

/// Угол горизонта (рад) в байте картинки: от −0,1 до 1 (обратно — `far_unpack` в surface.wesl).
fn horizon_byte(angle: f32) -> u8 {
    unorm((angle + 0.1) / 1.1)
}

/// Самый длинный катет треугольника участка, который красит себя сам, клеток. Вдали глубина
/// сжимается по каждой вершине (`far_clip` в far_land.wesl), и середина большого треугольника
/// выходит к камере (на радиус × угол² / 8). С катетом в 2 клетки это не больше 5 % расстояния до
/// неё даже у ближнего края уровня — столько запаса у проверки «закрыт ли участок»
/// (`mrpg_away` в bevy_shaders.rs), и сам себя участок не закроет.
const MAX_LEG: usize = 2;

/// Упрощение участка ([`simplify`]).
#[derive(Clone, Copy)]
struct Simple {
    /// Насколько сетка может отойти от полной, м ([`tolerance`]).
    tol: f32,
    /// Самый длинный катет треугольника, клеток.
    leg: usize,
}

impl Simple {
    /// `screen` — горы красит лист во весь экран. Участок, который всегда красит он, пишет глубину
    /// каждой точки точно (far_depth.wesl), и его треугольники — любой величины.
    fn new(k: Key, split: f32, dome: f32, px: f32, screen: bool) -> Option<Self> {
        let always = inside_map(k) || nearest(k, split) > dome + SLACK[1];
        tolerance(k, split, dome, px).map(|tol| Simple { tol, leg: if screen && always { CELLS } else { MAX_LEG } })
    }
}

/// Ближе камеры к участку не бывает, м: участок уровня выше нулевого делится, когда камера ближе
/// `split` его сторон (`select`); десятая часть — запас на камеру высоко над землёй.
fn nearest(k: Key, split: f32) -> f32 {
    if k.level > 0 { 0.9 * split * k.size() } else { 0.0 }
}

/// Самый мелкий угол точки экрана (рад), под который упрощаются участки: 4K с обзором 80° — вдвое
/// крупнее.
const PX_MIN: f32 = 0.000_388_4;

/// Угол точки экрана вниз до ступени (по √2): окно чуть потянули — участки не перестраиваются.
/// Ступени ложатся на 4K, 1440p, 1080p и 720p с обзором 80°.
fn pixel_step(px: f32) -> f32 {
    let steps = ((px / PX_MIN).log2() * 2.0 + 0.01).floor().clamp(0.0, 12.0);
    PX_MIN * (steps * 0.5).exp2()
}

/// `MRPG_FAR_SIMPLIFY=0` — участки дальней земли без упрощения (сравнить картинку и замеры).
fn simplify_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !std::env::var("MRPG_FAR_SIMPLIFY").is_ok_and(|v| v.trim() == "0"))
}

/// Допуск упрощённого участка, м, — полпикселя ([`crate::detail_lod::MAX_PX`]) при точке экрана
/// `px` с самого близкого расстояния, с которого видна земля участка: [`nearest`], а внутри старой карты дальняя земля видна только за куполом неба `dome` (ближе её отбрасывает
///   шейдер, `far_hidden` в surface.wesl), так что там упрощается и нулевой уровень.
///
/// `None` — не упрощать: нулевой уровень вне карты (камера бывает над ним вплотную).
fn tolerance(k: Key, split: f32, dome: f32, px: f32) -> Option<f32> {
    if !simplify_on() {
        return None;
    }
    let near = if inside_map(k) { nearest(k, split).max(dome - 3.0) } else { nearest(k, split) };
    (near > 0.0).then(|| crate::detail_lod::MAX_PX * px * near)
}

/// Участок целиком внутри старой карты (с запасом: у края шейдер её землю не прячет).
fn inside_map(k: Key) -> bool {
    let r = map_rect();
    let (a, b) = (k.min(), k.min() + Vec2::splat(k.size()));
    a.x > r.x + 8.0 && b.x < r.y - 8.0 && a.y > r.z + 8.0 && b.y < r.w - 8.0
}

/// Прямоугольный треугольник сетки: концы гипотенузы и вершина прямого угла (узлы).
type Tri = [IVec2; 3];

/// Половины треугольника: разрез от прямого угла к середине гипотенузы.
fn halves([a, b, c]: Tri) -> [Tri; 2] {
    let m = (a + b) / 2;
    [[c, a, m], [b, c, m]]
}

/// Упрощённая сетка участка (номера узлов полной): ни одна точка не отходит от полной сетки больше
/// чем на допуск — ни на своём месте, ни сдвинувшись к сетке грубого участка.
///
/// Участок делится на прямоугольные треугольники с самым длинным катетом, и каждый — пополам, пока
/// не укладывается в допуск. Делятся сразу оба соседа по гипотенузе, поэтому узлов посреди чужой
/// стороны (щелей) внутри участка нет. Край упрощается сам по себе: расхождение с соседним
/// участком меньше точки экрана, и его закрывает юбка.
fn simplify(g: &Heights, Simple { tol, leg }: Simple) -> Vec<u32> {
    let id = |p: IVec2| node(p.x as usize, p.y as usize);
    // Самые крупные треугольники: участок пополам и дальше до нужного катета.
    let s = CELLS as i32;
    let mut levels: Vec<Vec<Tri>> = vec![vec![[IVec2::ZERO, IVec2::splat(s), IVec2::new(s, 0)], [IVec2::splat(s), IVec2::ZERO, IVec2::new(0, s)]]];
    while levels[0].len() < 2 * (CELLS / leg) * (CELLS / leg) {
        levels[0] = levels[0].iter().flat_map(|t| halves(*t)).collect();
    }
    // И мельче, до одной клетки.
    while levels.last().is_some_and(|l| l.len() < 2 * CELLS * CELLS) {
        levels.push(levels.last().unwrap().iter().flat_map(|t| halves(*t)).collect());
    }
    // Узлы — середины гипотенуз, без которых не обойтись: от мелких треугольников к крупным.
    let mut need = vec![false; TILE * TILE];
    for (l, tris) in levels.iter().enumerate().rev().skip(1) {
        let finest = l + 2 == levels.len();
        for &t in tris {
            let m = (t[0] + t[1]) / 2;
            let deeper = !finest && halves(t).iter().any(|h| need[id((h[0] + h[1]) / 2)]);
            if deeper || !fits(g, t, tol) {
                need[id(m)] = true;
            }
        }
    }
    let mut out = Vec::with_capacity(levels[0].len() * 6);
    // Половины клеток: если остались обе, диагональ — как у полной сетки.
    let mut cells: Vec<Option<Tri>> = vec![None; CELLS * CELLS];
    let mut stack = levels[0].clone();
    while let Some(t) = stack.pop() {
        let [a, b, c] = t;
        if (a - c).abs().element_sum() > 1 {
            if need[id((a + b) / 2)] {
                stack.extend(halves(t));
            } else {
                out.extend([a, b, c].map(|p| id(p) as u32));
            }
            continue;
        }
        let corner = a.min(b).min(c);
        let cell = &mut cells[corner.y as usize * CELLS + corner.x as usize];
        if cell.take().is_some() {
            out.extend(g.cell(corner.x as usize, corner.y as usize));
        } else {
            *cell = Some(t);
        }
    }
    out.extend(cells.into_iter().flatten().flat_map(|t| t.map(|p| id(p) as u32)));
    out
}

/// Отходит ли треугольник от полной сетки не больше чем на `e`. Разность кусочно-линейна, и больше
/// всего она в узлах полной сетки и там, где стороны треугольника пересекают её рёбра: стороны
/// идут по рёбрам или по диагоналям клеток, так что это узлы и середины клеток.
fn fits(g: &Heights, [a, b, c]: Tri, e: f32) -> bool {
    let id = |p: IVec2| node(p.x as usize, p.y as usize);
    let value = |p: IVec2| Vec2::new(g.y[id(p)], g.shift[id(p)]);
    let close = |got: Vec2, want: Vec2| {
        let d = got - want;
        d.x.abs() <= e && (d.x + d.y).abs() <= e
    };
    let (va, vb, vc) = (value(a), value(b), value(c));
    let (ab, ac) = (b - a, c - a);
    let det = ab.perp_dot(ac);
    for y in a.min(b).min(c).y..=a.max(b).max(c).y {
        for x in a.min(b).min(c).x..=a.max(b).max(c).x {
            let q = IVec2::new(x, y) - a;
            let (wb, wc) = (q.perp_dot(ac) * det.signum(), ab.perp_dot(q) * det.signum());
            if wb < 0 || wc < 0 || wb + wc > det.abs() {
                continue;
            }
            let (wb, wc) = (wb as f32 / det.abs() as f32, wc as f32 / det.abs() as f32);
            if !close(va * (1.0 - wb - wc) + vb * wb + vc * wc, value(a + q)) {
                return false;
            }
        }
    }
    [(a, b, va, vb), (b, c, vb, vc), (c, a, vc, va)].into_iter().all(|(p, r, vp, vr)| {
        let d = r - p;
        let n = d.x.abs();
        // Сторона по рёбрам сетки пересекает их только в узлах.
        d.x == 0
            || d.y == 0
            || (0..n).all(|k| {
                let (q, q2) = (p + d / n * k, p + d / n * (k + 1));
                let cell = q.min(q2);
                close(vp.lerp(vr, (k as f32 + 0.5) / n as f32), Vec2::from(g.middle(cell.x as usize, cell.y as usize)))
            })
    })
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

    /// Лист во весь экран (surface.wesl, `far_point`) ищет участок по тем же числам, по каким он
    /// записан, и число клетки у каждого места и уровня своё.
    #[test]
    fn screen_finds_chunks() {
        let src = include_str!("shaders/surface.wesl");
        let value = |name: &str| {
            let line = src.lines().find(|l| l.starts_with(&format!("const {name}:"))).unwrap_or_else(|| panic!("{name} в surface.wesl"));
            line.split('=').nth(1).unwrap().trim().trim_end_matches(';').to_string()
        };
        assert_eq!(value("FAR_ORIGIN"), format!("vec2<f32>({:?}, {:?})", ORIGIN.x, ORIGIN.y));
        assert_eq!(value("FAR_LEAF"), format!("{LEAF:?}"));
        assert_eq!(value("FAR_CELLS"), format!("{:?}", CELLS as f32));
        assert_eq!(value("FAR_TILE"), format!("{TILE}u"));
        assert_eq!(value("FAR_TILES_SIDE"), format!("{TILES_SIDE}u"));
        assert_eq!(value("FAR_ATLAS"), format!("{:?}", ATLAS as f32));
        assert_eq!(value("FAR_TILE_BITS"), format!("{TILE_BITS}u"));
        assert_eq!(value("FAR_BY_MESH"), format!("{CELL_BY_MESH:#x}u"));
        assert_eq!(value("FAR_EMPTY"), format!("{CELL_EMPTY:#x}u"));
        let level_bits: u32 = value("FAR_LEVEL_BITS").trim_end_matches('u').parse().unwrap();
        assert_eq!(TILE_BITS + level_bits, 15);
        for tile in [0, 1, TILES_SIDE * TILES_SIDE - 1] {
            for level in 0..=LEVELS {
                for by_mesh in [false, true] {
                    let code = cell_code(tile, level, by_mesh);
                    assert_ne!(code & CELL_EMPTY, CELL_EMPTY);
                    assert_eq!((code as usize & ((1 << TILE_BITS) - 1), (code >> TILE_BITS) as u8 & 15, code & CELL_BY_MESH != 0), (tile, level, by_mesh));
                }
            }
        }
        // Клетка мира под любой точкой участка — среди тех, что он записал.
        for k in [Key { level: 0, ix: 700, iz: 3 }, Key { level: 5, ix: 20, iz: 31 }] {
            let side = 1 << k.level;
            for t in [0.01, 0.5, 0.99] {
                let cell = ((k.min() + Vec2::splat(k.size() * t) - ORIGIN) / LEAF).floor().as_ivec2();
                assert!((k.ix * side..(k.ix + 1) * side).contains(&cell.x) && (k.iz * side..(k.iz + 1) * side).contains(&cell.y));
            }
        }
    }

    /// Глубины хватает, чтобы найти по ней место на земле: туда (far_depth.wesl) и обратно
    /// (`far_point`) в тех же числах точка уходит не дальше `FAR_BLUR` расстояния.
    #[test]
    fn depth_keeps_place() {
        let (near, ln) = (0.1f32, |s0: f32| (52800.0 / s0).max(2.0).ln());
        for dome in [180.0f32, 405.0, 900.0] {
            let s0 = dome * crate::graphics::FAR_LAYER.0;
            let step = dome * (crate::graphics::FAR_LAYER.1 - crate::graphics::FAR_LAYER.0) / ln(s0);
            for i in 0..4000 {
                let d = s0 * (50000.0 / s0).powf(i as f32 / 4000.0);
                // Косой луч: длиннее своей глубины вдоль взгляда.
                let slant = 1.0 + i as f32 % 97.0 / 97.0;
                let depth = near / (d / slant) * d / (s0 + step * (d / s0).ln());
                let r = near / depth * slant;
                let back = s0 * ((r.max(s0) - s0) / step).exp();
                assert!((back / d - 1.0).abs() < 0.0007, "купол {dome}: {d} м вернулись как {back}");
            }
        }
    }

    /// Участок, который красит лист во весь экран, виден только за куполом неба: ближе лист его не
    /// закрасит. Ближе купола его точки прячет своя земля карты (`far_hidden` в far_land.wesl).
    #[test]
    fn screen_chunks_stay_behind_dome() {
        let (dome, rect) = (405.0, map_rect());
        let mut both = [0usize; 2];
        for eye in [Vec3::new(0.0, 30.0, 0.0), Vec3::new(-870.0, 8.0, 400.0), Vec3::new(880.0, 60.0, 2950.0), Vec3::new(3000.0, 700.0, 6000.0)] {
            let mut keys = Vec::new();
            select(eye, dome, (FAR_RADIUS, SPLIT), &mut keys);
            for k in keys {
                let by_screen = beyond_dome(k, Vec2::new(eye.x, eye.z), dome, 6.0);
                both[usize::from(by_screen)] += 1;
                for v in 0..TILE * TILE * usize::from(by_screen) {
                    let q = k.min() + Vec2::new((v % TILE) as f32, (v / TILE) as f32) * k.spacing();
                    let hidden = q.x > rect.x + 3.0 && q.x < rect.y - 3.0 && q.y > rect.z + 3.0 && q.y < rect.w - 3.0;
                    assert!(hidden || q.distance(Vec2::new(eye.x, eye.z)) > dome + 5.0, "{k:?} из {eye}: {q}");
                }
            }
        }
        assert!(both[0] > 10 && both[1] > 500, "красят себя сами и листом: {both:?}");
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

    /// Участок конечен (NaN в вершине прячет весь меш), карт — по точке на узел.
    #[test]
    fn chunk_is_finite() {
        for k in [Key { level: 0, ix: 512, iz: 520 }, Key { level: 4, ix: 33, iz: 34 }, Key { level: 9, ix: 1, iz: 1 }] {
            let c = chunk(k, 7, SPLIT, Simple::new(k, SPLIT, DOME, PX_720, true));
            let Some(VertexAttributeValues::Float32x3(p)) = c.mesh.attribute(Mesh::ATTRIBUTE_POSITION) else { panic!() };
            assert!(p.iter().all(|v| v.iter().all(|c| c.is_finite())));
            assert_eq!((c.maps.normal.len(), c.maps.data.len()), (TILE * TILE * 4, TILE * TILE * 4));
            // Второй UV — внутри своей клетки, по центрам точек.
            let Some(VertexAttributeValues::Float32x2(uv)) = c.mesh.attribute(Mesh::ATTRIBUTE_UV_1) else { panic!() };
            let [x, _] = tile_corner(7).map(|v| v as f32);
            assert!(uv.iter().all(|t| t[0] * ATLAS as f32 > x + 0.49 && t[0] * (ATLAS as f32) < x + TILE as f32 - 0.49));
        }
    }

    /// Числа карт раскладываются обратно в те же, что положили.
    #[test]
    fn maps_keep_values() {
        for v in [0.0f32, 1.0, -1.0, 0.5, -0.333_33, 0.001, -2.0e-5, 0.707_1] {
            let h = half(v);
            let (e, m) = ((h >> 10 & 31) as i32, (h & 1023) as f32);
            let a = if e == 0 { m / 16_777_216.0 } else { (1.0 + m / 1024.0) * 2f32.powi(e - 15) };
            let back = if h >> 15 == 1 { -a } else { a };
            assert!((back - v).abs() <= v.abs() * 0.0005 + 1e-7, "{v} → {back}");
        }
        for v in [-0.08f32, 0.0, 0.3, 0.9] {
            assert!((horizon_byte(v) as f32 / 255.0 * 1.1 - 0.1 - v).abs() < 0.0023);
        }
        let shader = include_str!("shaders/surface.wesl");
        assert!(shader.contains("(data.zw * 1.1 - 0.1)"), "угол горизонта в шейдере раскладывается иначе");
    }

    /// Точка экрана округляется вниз не больше чем в √2 раз, а обычные экраны попадают на ступень.
    #[test]
    fn pixel_steps() {
        for i in 1..200 {
            let px = i as f32 * 2e-5 + PX_MIN;
            let s = pixel_step(px);
            assert!(s <= px * 1.004 && s * 1.43 > px, "{px} → {s}");
        }
        for (height, share) in [(2160.0f32, 0.98), (1440.0, 0.93), (1080.0, 0.98), (720.0, 0.93)] {
            let px = 2.0 * 40f32.to_radians().tan() / height;
            assert!(pixel_step(px) > px * share, "{height}: {px} → {}", pixel_step(px));
        }
    }

    /// Участок уровня `level`, накрывающий точку мира (x, z).
    fn key_at(level: u8, x: f32, z: f32) -> Key {
        let size = LEAF * (1u32 << level) as f32;
        Key { level, ix: ((x - ORIGIN.x) / size).floor() as i32, iz: ((z - ORIGIN.y) / size).floor() as i32 }
    }

    /// Наибольшее расхождение сетки `idx` с полной (на месте и сдвинувшись к грубой) в точках через
    /// четверть клетки; `None` — какая-то точка не накрыта или накрыта дважды.
    fn deviation(g: &Heights, idx: &[u32]) -> Option<f32> {
        const Q: usize = 4;
        let full = g.full();
        let value = |t: &[u32], q: Vec2| -> Option<Vec2> {
            let at = |v: u32| Vec2::new((v as usize % TILE) as f32, (v as usize / TILE) as f32);
            let val = |v: u32| Vec2::new(g.y[v as usize], g.shift[v as usize]);
            let (a, b, c) = (at(t[0]), at(t[1]), at(t[2]));
            let det = (b - a).perp_dot(c - a);
            let (wb, wc) = ((q - a).perp_dot(c - a) / det, (b - a).perp_dot(q - a) / det);
            (wb >= -1e-5 && wc >= -1e-5 && wb + wc <= 1.0 + 1e-5).then(|| val(t[0]) * (1.0 - wb - wc) + val(t[1]) * wb + val(t[2]) * wc)
        };
        let m = CELLS * Q + 1;
        let mut seen = vec![0u8; m * m];
        let mut worst = 0.0f32;
        for t in idx.chunks_exact(3) {
            let at = |v: u32| UVec2::new(v % TILE as u32, v / TILE as u32);
            let (lo, hi) = (at(t[0]).min(at(t[1])).min(at(t[2])) * Q as u32, at(t[0]).max(at(t[1])).max(at(t[2])) * Q as u32);
            for y in lo.y..=hi.y {
                for x in lo.x..=hi.x {
                    let q = Vec2::new(x as f32, y as f32) / Q as f32;
                    let Some(got) = value(t, q) else { continue };
                    let cell = (q.y as usize).min(CELLS - 1) * CELLS + (q.x as usize).min(CELLS - 1);
                    let want = full[cell * 6..cell * 6 + 6].chunks_exact(3).find_map(|t| value(t, q)).expect("полная сетка накрывает всё");
                    let d = got - want;
                    worst = worst.max(d.x.abs()).max((d.x + d.y).abs());
                    seen[y as usize * m + x as usize] += 1;
                }
            }
        }
        // Внутри треугольников каждая точка — один раз, на сторонах — по разу с каждой стороны.
        let area: f32 = idx
            .chunks_exact(3)
            .map(|t| {
                let at = |v: u32| Vec2::new((v as usize % TILE) as f32, (v as usize / TILE) as f32);
                // Лицом вверх: по кругу от x к z — против часовой, если смотреть сверху.
                (at(t[2]) - at(t[0])).perp_dot(at(t[1]) - at(t[0])) * 0.5
            })
            .sum();
        (seen.iter().all(|&n| n > 0) && (area - (CELLS * CELLS) as f32).abs() < 0.01).then_some(worst)
    }

    /// Ни один узел сетки не лежит внутри чужой стороны (Т-стык — щель с небом).
    fn no_t_junctions(idx: &[u32]) -> bool {
        let mut used = vec![false; TILE * TILE];
        for &v in idx {
            used[v as usize] = true;
        }
        let at = |v: u32| IVec2::new(v as i32 % TILE as i32, v as i32 / TILE as i32);
        idx.chunks_exact(3).all(|t| {
            (0..3).all(|k| {
                let (a, d) = (at(t[k]), at(t[(k + 1) % 3]) - at(t[k]));
                let steps = d.abs().max_element();
                // Стороны идут по рёбрам и диагоналям клеток, узлы на них — через шаг.
                d.x.abs().min(d.y.abs()) % steps == 0 && (1..steps).all(|s| !used[node((a + d / steps * s).x as usize, (a + d / steps * s).y as usize)])
            })
        })
    }

    /// Упрощённые участки — в допуске, без дыр и Т-стыков, а гладь открытого моря складывается из
    /// самых крупных треугольников. Нулевой уровень вне карты не упрощается.
    #[test]
    fn simplified_chunks_stay_close() {
        assert_eq!(tolerance(key_at(0, 300.0, -1400.0), SPLIT, DOME, PX_720), None, "нулевой уровень вне карты");
        let keys = [
            key_at(4, 300.0, -14000.0),
            key_at(2, -2500.0, -4000.0),
            key_at(5, 9000.0, 16000.0),
            key_at(3, 2000.0, 9000.0),
            // Край карты, город и склон над ним.
            key_at(1, 905.0, 0.0),
            key_at(0, -150.0, 150.0),
            key_at(0, 500.0, 2200.0),
            key_at(1, -600.0, 1800.0),
        ];
        for (n, k) in keys.into_iter().enumerate() {
            let (_, g) = heights(k);
            assert_eq!(deviation(&g, &g.full()), Some(0.0));
            for (px, screen) in [(PX_MIN, false), (PX_720, false), (PX_720, true)] {
                let simple = Simple::new(k, SPLIT, DOME, px, screen).unwrap_or_else(|| panic!("{k:?} не упрощается"));
                assert_eq!(simple.leg, if screen { CELLS } else { MAX_LEG });
                let (e, idx) = (simple.tol, simplify(&g, simple));
                let worst = deviation(&g, &idx).unwrap_or_else(|| panic!("{k:?}: дыра"));
                assert!(worst <= e * 1.001 + 1e-3, "{k:?}: отходит на {worst} м при допуске {e}");
                assert!(no_t_junctions(&idx), "{k:?}: Т-стык");
                assert!(idx.len() <= CELLS * CELLS * 6);
                // Открытое море — ровное.
                let side = CELLS / simple.leg;
                assert!(n > 0 || idx.len() / 3 == 2 * side * side, "{} треугольников", idx.len() / 3);
            }
        }
        // Проверка отличает грубую замену от точной: два треугольника на участок со склонами.
        let k = key_at(3, 2000.0, 9000.0);
        let (_, g) = heights(k);
        let [a, b, c, d] = [node(0, 0), node(CELLS, 0), node(CELLS, CELLS), node(0, CELLS)].map(|v| v as u32);
        assert!(deviation(&g, &[a, c, b, a, d, c]).unwrap() > tolerance(k, SPLIT, DOME, PX_720).unwrap() * 3.0);
        assert!(deviation(&g, &[a, c, b]).is_none());
        let half = node(CELLS / 2, CELLS / 2) as u32;
        assert!(!no_t_junctions(&[a, c, b, a, d, half, half, d, c]));
    }

    /// Юбка смотрит наружу и начинается от узлов края: в щели между участками видна она.
    #[test]
    fn skirt_faces_outwards() {
        let k = key_at(3, 2000.0, 9000.0);
        let m = chunk(k, 0, SPLIT, Simple::new(k, SPLIT, DOME, PX_720, true)).mesh;
        let Some(VertexAttributeValues::Float32x3(p)) = m.attribute(Mesh::ATTRIBUTE_POSITION) else { panic!() };
        let Some(Indices::U32(idx)) = m.indices() else { panic!() };
        let edge = k.size() * 0.5;
        let mut sides = [0.0f32; 4];
        for t in idx.chunks_exact(3) {
            let [a, b, c] = [t[0], t[1], t[2]].map(|v| Vec3::from(p[v as usize]));
            let n = (b - a).cross(c - a) * 0.5;
            for (side, out) in [Vec3::X, Vec3::NEG_X, Vec3::Z, Vec3::NEG_Z].into_iter().enumerate() {
                if [a, b, c].iter().all(|v| v.dot(out) > edge - 0.01) {
                    assert!(n.dot(out) > 0.0, "юбка внутрь");
                    sides[side] += n.dot(out);
                }
            }
            assert!(n.y >= -1e-3, "земля лицом вниз");
        }
        // На каждом краю — стенка во всю длину высотой в пару шагов сетки.
        let whole = k.size() * (k.spacing() * 2.0 + 4.0);
        assert!(sides.iter().all(|s| (s / whole - 1.0).abs() < 0.01), "{sides:?} из {whole}");
    }

    /// Сколько треугольников дальней земли в кадре нескольких мест (как в замерах) на экране 720p: без
    /// упрощения, у участков, которые красят себя сами, и у тех, которые красит лист во весь экран.
    /// `cargo test --release far_overview_stats -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn far_overview_stats() {
        let place = |name: &str| crate::level::place_pos(name).unwrap_or_default();
        let (agora, port, phocas) = (place("agora"), place("port_market"), place("phocas_village"));
        // Купол — как у средних (дальность 450 м) и высоких (600 м) настроек.
        let views = [
            ("обзор", agora + Vec3::new(90.0, 70.0, 90.0), agora, 540.0),
            ("обзор", agora + Vec3::new(90.0, 70.0, 90.0), agora, 405.0),
            ("порт", port + Vec3::new(0.0, 1.7, -14.0), port + Vec3::new(0.0, 1.5, 10.0), 540.0),
            ("Фока", phocas + Vec3::new(-8.0, 1.7, 8.0), phocas + Vec3::new(8.0, 1.5, -8.0), 540.0),
        ];
        for (name, eye, at, dome) in views {
            let cam = Transform::from_translation(eye).looking_at(at, Vec3::Y);
            let proj = PerspectiveProjection { fov: 80f32.to_radians(), aspect_ratio: 16.0 / 9.0, far: dome / 0.9, ..default() };
            let frustum = bevy::camera::CameraProjection::compute_frustum(&proj, &GlobalTransform::from(cam));
            let mut keys = Vec::new();
            select(eye, dome, (FAR_RADIUS, SPLIT), &mut keys);
            let count = |k: Key, simple: Option<Simple>| {
                let m = chunk(k, 0, SPLIT, simple).mesh;
                (m.indices().unwrap().len() / 3, height_span(&m))
            };
            let mut shown = 0;
            let mut by_level = [[0usize; 3]; LEVELS as usize + 1];
            for k in keys {
                let (full, span) = count(k, None);
                if !chunk_in_view(&frustum, k, span) {
                    continue;
                }
                shown += 1;
                let row = &mut by_level[k.level as usize];
                row[0] += full;
                row[1] += count(k, Simple::new(k, SPLIT, dome, pixel_step(PX_720), false)).0;
                row[2] += count(k, Simple::new(k, SPLIT, dome, pixel_step(PX_720), true)).0;
            }
            let sum = by_level.iter().fold([0; 3], |a, r| std::array::from_fn(|i| a[i] + r[i]));
            println!("{name}, купол {dome}: участков {shown}, треугольников {} → {}, лист {}", sum[0], sum[1], sum[2]);
            for (l, r) in by_level.iter().enumerate().filter(|(_, r)| r[0] > 0) {
                println!("  уровень {l}: {} → {}, {}", r[0], r[1], r[2]);
            }
        }
        // Время постройки участка без упрощения и с ним (в одном потоке).
        let mut keys = Vec::new();
        select(agora, 405.0, (FAR_RADIUS, SPLIT), &mut keys);
        for simple in [false, true] {
            let t = std::time::Instant::now();
            for &k in &keys {
                std::hint::black_box(chunk(k, 0, SPLIT, Simple::new(k, SPLIT, 405.0, PX_720, true).filter(|_| simple)));
            }
            println!("постройка {} участков, упрощение {simple}: {:.2} с", keys.len(), t.elapsed().as_secs_f32());
        }
    }
}

//! Поверхности уровня рисуются немногими материалами — по одному на вид поверхности.
//!
//! Камень, дерево, черепица, земля и т. д. — это `SurfaceMaterial`: их по-прежнему создают и
//! меняют где угодно (уровень, торговцы, рудник, дальняя земля, мокрость в дождь). Раньше
//! каждый такой материал рисовался сам, со своей привязкой ресурсов, и Bevy делил отрисовку
//! на пачки по материалам: в кадре выходило 550–800 пачек, и на каждую каждый кадр заново
//! создавались привязки и писались буферы — это и была большая часть «отправки» кадра на
//! процессоре.
//!
//! Теперь `SurfaceMaterial` — только описание. Рисует [`SurfaceDrawMaterial`]: один на вид
//! поверхности (ветку шейдера, [`SurfaceKey`]) и прочие общие свойства основы. Числа
//! материала — строка общей таблицы (storage-буфер), номер строки — `MeshTag` сущности.
//! Шейдер читает те же числа, только из таблицы, поэтому картинка та же.
//!
//! Что у всех материалов вида одинаково (карта дорог, дальняя земля), остаётся в обычном
//! uniform-буфере материала вида: такие числа видеокарта держит в скалярных регистрах, а
//! вершинным шейдерам таблица вовсе не нужна. Иначе самые тяжёлые варианты шейдера (земля,
//! кладка) не укладывались в 128 векторных регистров RX 580 и шли бы вдвое меньшим числом
//! волн на блок.
//!
//! Саму строку таблицы шейдер читает «по волне» (`SURF_WAVE`, если видеокарта умеет операции
//! над волной — wgpu `SUBGROUP`): номер строки тогда общий для волны, и числа материала лежат в
//! скалярных регистрах, как раньше из uniform-буфера каждого материала. По точкам (без
//! `SURF_WAVE`) каждая точка читала бы строку сама: те же числа, но в векторных регистрах и с
//! задержкой чтения памяти — у RX 580 оценка задержки шейдеров выходила на 11–38 % больше.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use bevy::asset::RenderAssetUsages;
use bevy::mesh::MeshTag;
use bevy::pbr::{ExtendedMaterial, MaterialExtension, MaterialPlugin, PreparedMaterial};
use bevy::prelude::*;
use bevy::render::erased_render_asset::{ErasedRenderAssets, prepare_erased_assets};
use bevy::render::render_resource::{AsBindGroup, BlendComponent, BlendFactor, BlendOperation, BlendState};
use bevy::render::storage::ShaderBuffer;
use bevy::render::{Extract, ExtractSchedule, Render, RenderApp, RenderSystems};
use bevy::shader::ShaderRef;

use crate::graphics::{FarDraw, SurfaceExt, SurfaceKey, SurfaceMaterial};

/// Материал, которым рисуются поверхности одного вида.
pub type SurfaceDrawMaterial = ExtendedMaterial<StandardMaterial, SurfaceDraw>;

/// Общее у всех поверхностей одного вида: таблица параметров, фото и карта дорог.
#[derive(Asset, AsBindGroup, Reflect, Debug, Clone, Default)]
#[bind_group_data(SurfaceDrawKey)]
pub struct SurfaceDraw {
    /// Строки [`Row`] всех поверхностей; номер строки — `MeshTag` сущности.
    #[storage(100, read_only)]
    pub table: Handle<ShaderBuffer>,
    #[texture(101, dimension = "2d_array")]
    #[sampler(102)]
    pub albedo: Option<Handle<Image>>,
    #[texture(103, dimension = "2d_array")]
    pub nrm: Option<Handle<Image>>,
    #[texture(104)]
    #[sampler(105)]
    pub road_atlas: Option<Handle<Image>>,
    #[texture(106, sample_type = "u_int")]
    pub road_index: Option<Handle<Image>>,
    /// Готовая картинка шума (`surface_noise.rs`); без неё шейдер считает шум сам.
    #[texture(108)]
    pub noise: Option<Handle<Image>>,
    /// Карты дальней земли — как в `SurfaceExt`.
    #[texture(109)]
    #[sampler(111)]
    pub far_normal: Option<Handle<Image>>,
    #[texture(110)]
    pub far_data: Option<Handle<Image>>,
    #[texture(112)]
    pub far_cells: Option<Handle<Image>>,
    /// Карта дорог и дальняя земля — как в `SurfaceExt` (`struct SurfaceShared` в шейдерах).
    #[uniform(107)]
    pub road_a: Vec4,
    #[uniform(107)]
    pub road_b: Vec4,
    #[uniform(107)]
    pub far: Vec4,
    #[uniform(107)]
    pub far_rect: Vec4,
    /// Ветка шейдера (одна на весь материал).
    #[reflect(ignore)]
    pub key: SurfaceDrawKey,
}

/// Вариант шейдера материала вида: ветка поверхности и откуда цвет основы.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub struct SurfaceDrawKey {
    pub surface: SurfaceKey,
    /// Цвет, шероховатость и металл основы — в строке таблицы ([`base_in_row`]), основа
    /// общая: белая, 1 и 1 (`SURF_ROW_BASE` в surface.wesl).
    pub row_base: bool,
    /// Шум — из готовой картинки (`SURF_NOISE`).
    pub noise: bool,
}

impl From<&SurfaceDraw> for SurfaceDrawKey {
    fn from(d: &SurfaceDraw) -> Self {
        d.key
    }
}

impl MaterialExtension for SurfaceDraw {
    fn vertex_shader() -> ShaderRef {
        SurfaceExt::vertex_shader()
    }
    fn prepass_vertex_shader() -> ShaderRef {
        SurfaceExt::prepass_vertex_shader()
    }
    fn fragment_shader() -> ShaderRef {
        SurfaceExt::fragment_shader()
    }
    fn specialize(
        _pipeline: &bevy::pbr::MaterialExtensionPipeline,
        descriptor: &mut bevy::render::render_resource::RenderPipelineDescriptor,
        _layout: &bevy::mesh::MeshVertexBufferLayoutRef,
        key: bevy::pbr::MaterialExtensionKey<Self>,
    ) -> Result<(), bevy::render::render_resource::SpecializedMeshPipelineError> {
        let prepass = descriptor.vertex.shader_defs.iter().any(|d| matches!(d, bevy::shader::ShaderDefVal::Bool(name, true) if name == "PREPASS_PIPELINE"));
        if prepass {
            // Глубину дальней земли, которую красит лист во весь экран, считает свой шейдер. Без
            // цели (тени) фрагментного шейдера нет, и она — как у остальных поверхностей.
            if key.bind_group_data.surface.far_draw == FarDraw::Depth
                && let (Some(fragment), Some(shaders)) = (descriptor.fragment.as_mut(), FAR_SHADERS.get())
                && !fragment.targets.is_empty()
            {
                fragment.shader = shaders.depth.clone();
                descriptor.vertex.shader_defs.push("FAR_DEPTH".into());
            }
            return Ok(());
        }
        // Основной проход: в предпроходе и тенях фрагментный шейдер свой, Bevy.
        if key.bind_group_data.surface.far_draw == FarDraw::Screen
            && let Some(shaders) = FAR_SHADERS.get()
        {
            descriptor.vertex.shader = shaders.screen.clone();
            descriptor.primitive.cull_mode = None;
            if let Some(depth) = descriptor.depth_stencil.as_mut() {
                depth.depth_write_enabled = Some(false);
            }
            if let Some(target) = descriptor.fragment.as_mut().and_then(|f| f.targets.first_mut()).and_then(|t| t.as_mut()) {
                target.blend = Some(UNDER);
            }
        }
        if let Some(fragment) = descriptor.fragment.as_mut() {
            fragment.shader_defs.extend(key.bind_group_data.surface.shader_defs());
            if key.bind_group_data.row_base {
                fragment.shader_defs.push("SURF_ROW_BASE".into());
            }
            if key.bind_group_data.noise {
                fragment.shader_defs.push("SURF_NOISE".into());
            }
            if WAVE.load(Ordering::Relaxed) {
                fragment.shader_defs.push("SURF_WAVE".into());
            }
        }
        Ok(())
    }
}

/// Смешивание листа дальней земли: он ложится под то, что уже нарисовано (кадр очищается с нулевой
/// прозрачностью, `graphics::clear_color`, а всё непрозрачное пишет единицу). У самого купола неба
/// дом или дерево может стоять на глубине слоя, и по одной глубине лист принял бы их за горы.
const UNDER: BlendState = BlendState {
    color: BlendComponent { src_factor: BlendFactor::OneMinusDstAlpha, dst_factor: BlendFactor::DstAlpha, operation: BlendOperation::Add },
    alpha: BlendComponent { src_factor: BlendFactor::One, dst_factor: BlendFactor::Zero, operation: BlendOperation::Add },
};

/// Шейдеры дальней земли, которую красит лист во весь экран ([`FarDraw`]).
struct FarShaders {
    /// Точная глубина участка (far_depth.wesl).
    depth: Handle<Shader>,
    /// Вершины листа (far_screen.wesl).
    screen: Handle<Shader>,
}

static FAR_SHADERS: OnceLock<FarShaders> = OnceLock::new();

/// Материалы видов, которые рисуются не во всех проходах ([`FarDraw`]).
#[derive(Resource, Default)]
struct PartialDraws(Vec<(AssetId<SurfaceDrawMaterial>, FarDraw)>);

fn extract_partial(table: Extract<Res<SurfaceTable>>, mut partial: ResMut<PartialDraws>) {
    if partial.0.len() != table.partial.len() {
        partial.0.clone_from(&table.partial);
    }
}

/// Участкам, которые оставляют только глубину, основной проход не нужен, а листу — предпроход и
/// тени: Bevy не ставит меш в проход, для которого у материала нет конвейера.
fn drop_passes(partial: Res<PartialDraws>, mut prepared: ResMut<ErasedRenderAssets<PreparedMaterial>>) {
    for (id, far_draw) in &partial.0 {
        let Some(material) = prepared.get_mut(id.untyped()) else { continue };
        let done = match far_draw {
            FarDraw::Mesh => true,
            FarDraw::Depth => material.properties.base_specialize.is_none(),
            FarDraw::Screen => !material.properties.prepass_enabled,
        };
        if done {
            continue;
        }
        // Материал только что подготовлен, и других ссылок на его свойства ещё нет.
        let Some(properties) = Arc::get_mut(&mut material.properties) else { continue };
        if *far_draw == FarDraw::Depth {
            properties.base_specialize = None;
        } else {
            properties.prepass_enabled = false;
            properties.shadows_enabled = false;
        }
    }
}

/// Читать строку таблицы «по волне» (`SURF_WAVE` в surface.wesl): ставится в
/// [`SurfaceTablePlugin::finish`], когда видеокарта уже выбрана.
static WAVE: AtomicBool = AtomicBool::new(false);

/// Можно ли читать «по волне»: у видеокарты есть операции над волной во фрагментном шейдере, и
/// это не выключено для замеров (`MRPG_SURF_WAVE=0`).
fn wave_reads(features: wgpu::Features, env: Option<&str>) -> bool {
    features.contains(wgpu::Features::SUBGROUP) && env.is_none_or(|v| v.trim() != "0")
}

/// Сколько vec4 в строке таблицы (`struct Surface` в surface.wesl).
pub const ROW_VEC4: usize = 10;
/// Строка таблицы: поля `SurfaceExt` в том же порядке, что в шейдере (без общих для вида —
/// они в [`SurfaceDraw`]), затем цвет основы (линейный) и x — шероховатость, y — металл основы,
/// z и w — глубина рельефа верхнего и бокового слоя фото ([`relief_depth`]).
pub type Row = [[f32; 4]; ROW_VEC4];
/// Таблица растёт кусками, чтобы буфер не пересоздавался на каждый новый материал.
const CHUNK: usize = 64;

/// Можно ли брать цвет, шероховатость и металл основы из таблицы. У непрозрачной основы без
/// текстур шейдер получает ровно те же числа (общая основа — белая, 1 и 1, а шейдер
/// умножает на строку таблицы). Иначе (маска, без света, текстуры основы) они остаются в
/// самой основе — такие материалы просто не объединяются с другими.
///
/// Цвет и шероховатость основы Bevy берёт ещё и для затенения углов (SSAO: подсветка от
/// соседних стен зависит от цвета, блик — от шероховатости). Шейдер таких материалов
/// (`SURF_ROW_BASE`) пересчитывает его по строке и заменяет целиком, поэтому у такой основы
/// не должно быть и текстуры затенения: Bevy берёт меньшее из неё и SSAO, и пересчёт её бы
/// потерял.
fn base_in_row(m: &SurfaceMaterial) -> bool {
    let b = &m.base;
    b.alpha_mode == AlphaMode::Opaque
        && !b.unlit
        && b.base_color_texture.is_none()
        && b.metallic_roughness_texture.is_none()
        && b.occlusion_texture.is_none()
        // Металла у таких поверхностей шейдер в таблице не ждёт.
        && (b.metallic == 0.0 || !SurfaceKey::from(&m.extension).kind.never_metal())
}

/// Глубина рельефа слоя фото, м (`layer_depth` в surface.wesl — те же числа, их сверяет тест).
/// Шейдер берёт её из строки готовой: разбор номера слоя в каждой точке — десяток ветвлений.
fn relief_depth(layer: f32) -> f32 {
    match (layer + 0.5).floor() as i32 {
        3 => 0.1,
        9 => 0.07,
        1 | 40 => 0.06,
        10 => 0.045,
        18 => 0.04,
        19 => 0.035,
        0 | 6 | 8 => 0.03,
        13 => 0.022,
        7 | 11 => 0.02,
        4 => 0.018,
        5 | 41 => 0.012,
        2 => 0.008,
        42 => 0.006,
        _ => 0.0,
    }
}

/// Строка таблицы для материала.
pub fn row(m: &SurfaceMaterial) -> Row {
    let e = &m.extension;
    let (color, rough, metal) = if base_in_row(m) {
        (LinearRgba::from(m.base.base_color).to_f32_array(), m.base.perceptual_roughness, m.base.metallic)
    } else {
        ([1.0; 4], 1.0, 1.0)
    };
    let pbr = [rough, metal, relief_depth(e.photo.x), relief_depth(e.photo.z)];
    [
        e.color_b.to_array(),
        e.params.to_array(),
        e.params2.to_array(),
        e.photo.to_array(),
        e.photo_mean.to_array(),
        e.photo_mean_b.to_array(),
        e.variants.to_array(),
        e.variant_inv.to_array(),
        color,
        pbr,
    ]
}

/// Общая основа материала вида: всё, что не уходит в таблицу.
fn shared_base(m: &SurfaceMaterial) -> StandardMaterial {
    let mut base = m.base.clone();
    if base_in_row(m) {
        base.base_color = Color::WHITE;
        base.perceptual_roughness = 1.0;
        base.metallic = 1.0;
    }
    base
}

/// По чему материалы объединяются: ветка шейдера, общая основа, текстуры и общие для вида
/// числа (дороги, дальняя земля). Описание основы через `Debug` — так в ключ попадает каждое
/// её поле, и материалы с любым отличием (другой режим прозрачности, туман, сдвиг глубины…)
/// рисуются раздельно, как прежде.
fn group_key(m: &SurfaceMaterial) -> String {
    let e = &m.extension;
    format!(
        "{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}",
        SurfaceKey::from(e),
        base_in_row(m),
        shared_base(m),
        e.albedo,
        e.nrm,
        e.road_atlas,
        e.road_index,
        e.far_normal,
        e.far_data,
        e.far_cells,
        e.road_a.to_array(),
        e.road_b.to_array(),
        e.far.to_array(),
        e.far_rect.to_array()
    )
}

struct Slot {
    row: u32,
    draw: Handle<SurfaceDrawMaterial>,
}

/// Таблица поверхностей: строки, материалы видов и какой `SurfaceMaterial` где лежит.
#[derive(Resource)]
pub struct SurfaceTable {
    buffer: Handle<ShaderBuffer>,
    rows: Vec<Row>,
    free: Vec<u32>,
    slots: HashMap<AssetId<SurfaceMaterial>, Slot>,
    groups: HashMap<String, Handle<SurfaceDrawMaterial>>,
    /// Материалы видов дальней земли, которые рисуются не во всех проходах.
    partial: Vec<(AssetId<SurfaceDrawMaterial>, FarDraw)>,
    /// Сколько строк в буфере сейчас (кратно [`CHUNK`]).
    capacity: usize,
    dirty: bool,
    /// Какой-то материал сменил вид — переназначить материал вида всем сущностям.
    regroup: bool,
}

impl FromWorld for SurfaceTable {
    fn from_world(world: &mut World) -> Self {
        let buffer = world.resource_mut::<Assets<ShaderBuffer>>().add(table_buffer(&[], CHUNK));
        SurfaceTable { buffer, rows: Vec::new(), free: Vec::new(), slots: HashMap::new(), groups: HashMap::new(), partial: Vec::new(), capacity: CHUNK, dirty: false, regroup: false }
    }
}

fn table_buffer(rows: &[Row], capacity: usize) -> ShaderBuffer {
    let mut data: Vec<[f32; 4]> = Vec::with_capacity(capacity * ROW_VEC4);
    for r in rows {
        data.extend_from_slice(r);
    }
    data.resize(capacity * ROW_VEC4, [0.0; 4]);
    let mut b = ShaderBuffer::new(data, RenderAssetUsages::default());
    b.label = "surface table".into();
    b
}

impl SurfaceTable {
    /// Материал вида для группы (создаётся при первой встрече).
    fn draw_for(&mut self, m: &SurfaceMaterial, draws: &mut Assets<SurfaceDrawMaterial>) -> Handle<SurfaceDrawMaterial> {
        let key = group_key(m);
        if let Some(h) = self.groups.get(&key) {
            return h.clone();
        }
        let e = &m.extension;
        let noise = crate::graphics::surface_noise();
        let draw = draws.add(ExtendedMaterial {
            base: shared_base(m),
            extension: SurfaceDraw {
                table: self.buffer.clone(),
                albedo: e.albedo.clone(),
                nrm: e.nrm.clone(),
                road_atlas: e.road_atlas.clone(),
                road_index: e.road_index.clone(),
                far_normal: e.far_normal.clone(),
                far_data: e.far_data.clone(),
                far_cells: e.far_cells.clone(),
                road_a: e.road_a,
                road_b: e.road_b,
                far: e.far,
                far_rect: e.far_rect,
                key: SurfaceDrawKey { surface: SurfaceKey::from(e), row_base: base_in_row(m), noise: noise.is_some() },
                noise,
            },
        });
        if e.far_draw != FarDraw::Mesh {
            self.partial.push((draw.id(), e.far_draw));
        }
        self.groups.insert(key, draw.clone());
        draw
    }

    /// Строка и материал вида для `SurfaceMaterial` (заводятся при первой встрече).
    fn slot(&mut self, id: AssetId<SurfaceMaterial>, m: &SurfaceMaterial, draws: &mut Assets<SurfaceDrawMaterial>) -> (u32, Handle<SurfaceDrawMaterial>) {
        if let Some(s) = self.slots.get(&id) {
            return (s.row, s.draw.clone());
        }
        let draw = self.draw_for(m, draws);
        let r = row(m);
        let i = match self.free.pop() {
            Some(i) => {
                self.rows[i as usize] = r;
                i
            }
            None => {
                self.rows.push(r);
                (self.rows.len() - 1) as u32
            }
        };
        self.dirty = true;
        self.slots.insert(id, Slot { row: i, draw: draw.clone() });
        (i, draw)
    }

    /// Материал изменился: новая строка, а если сменился вид — и материал вида.
    fn update(&mut self, id: AssetId<SurfaceMaterial>, m: &SurfaceMaterial, draws: &mut Assets<SurfaceDrawMaterial>) {
        let Some(i) = self.slots.get(&id).map(|s| s.row as usize) else { return };
        let r = row(m);
        if self.rows[i] != r {
            self.rows[i] = r;
            self.dirty = true;
        }
        let draw = self.draw_for(m, draws);
        if let Some(s) = self.slots.get_mut(&id)
            && s.draw.id() != draw.id()
        {
            s.draw = draw;
            self.regroup = true;
        }
    }

    fn release(&mut self, id: AssetId<SurfaceMaterial>) {
        if let Some(s) = self.slots.remove(&id) {
            self.free.push(s.row);
        }
    }

    /// Сколько материалов в таблице и сколько из них материалов видов (для журнала замеров).
    pub fn counts(&self) -> (usize, usize) {
        (self.slots.len(), self.groups.len())
    }
}

pub struct SurfaceTablePlugin;

impl Plugin for SurfaceTablePlugin {
    fn build(&self, app: &mut App) {
        // `SurfaceMaterial` — только описание: своего MaterialPlugin у него нет.
        app.init_asset::<SurfaceMaterial>()
            .register_type::<MeshMaterial3d<SurfaceMaterial>>()
            .add_plugins(MaterialPlugin::<SurfaceDrawMaterial>::default())
            .init_resource::<SurfaceTable>()
            .add_systems(Last, (follow_materials, assign_entities, upload_table).chain());
        let load = |name: &str| app.world().resource::<AssetServer>().load(format!("embedded://medieval_rpg/shaders/{name}"));
        let _ = FAR_SHADERS.set(FarShaders { depth: load("far_depth.wesl"), screen: load("far_screen.wesl") });
        let Some(render) = app.get_sub_app_mut(RenderApp) else { return };
        render
            .init_resource::<PartialDraws>()
            .add_systems(ExtractSchedule, extract_partial)
            .add_systems(Render, drop_passes.in_set(RenderSystems::PrepareAssets).after(prepare_erased_assets::<MeshMaterial3d<SurfaceDrawMaterial>>));
    }

    fn finish(&self, app: &mut App) {
        let Some(device) = app.world().get_resource::<bevy::render::renderer::RenderDevice>() else {
            return;
        };
        let env = std::env::var("MRPG_SURF_WAVE").ok();
        let wave = wave_reads(device.features(), env.as_deref());
        WAVE.store(wave, Ordering::Relaxed);
        info!("Поверхности: строка таблицы {}", if wave { "по волне" } else { "по точкам" });
    }
}

/// Изменения и удаления `SurfaceMaterial` — в строки таблицы.
fn follow_materials(
    mut events: MessageReader<AssetEvent<SurfaceMaterial>>,
    mats: Res<Assets<SurfaceMaterial>>,
    mut draws: ResMut<Assets<SurfaceDrawMaterial>>,
    mut table: ResMut<SurfaceTable>,
) {
    for ev in events.read() {
        match *ev {
            AssetEvent::Modified { id } => {
                if let Some(m) = mats.get(id) {
                    table.update(id, m, &mut draws);
                }
            }
            AssetEvent::Removed { id } => table.release(id),
            _ => {}
        }
    }
}

/// Сущностям с `SurfaceMaterial` — материал вида и номер строки (`MeshTag`).
#[allow(clippy::type_complexity)]
fn assign_entities(
    mut commands: Commands,
    mut table: ResMut<SurfaceTable>,
    mats: Res<Assets<SurfaceMaterial>>,
    mut draws: ResMut<Assets<SurfaceDrawMaterial>>,
    changed: Query<(Entity, &MeshMaterial3d<SurfaceMaterial>), Changed<MeshMaterial3d<SurfaceMaterial>>>,
    all: Query<(Entity, &MeshMaterial3d<SurfaceMaterial>)>,
    current: Query<(Option<&MeshMaterial3d<SurfaceDrawMaterial>>, Option<&MeshTag>)>,
    mut removed: RemovedComponents<MeshMaterial3d<SurfaceMaterial>>,
    mut pending: Local<Vec<Entity>>,
) {
    // Материал сняли — снимаем и рисующий (если сущность жива и материал не вернули).
    for e in removed.read() {
        if all.contains(e) {
            continue;
        }
        if let Ok(mut ec) = commands.get_entity(e) {
            ec.try_remove::<(MeshMaterial3d<SurfaceDrawMaterial>, MeshTag)>();
        }
    }
    let mut assign = |e: Entity, logical: &MeshMaterial3d<SurfaceMaterial>, retry: &mut Vec<Entity>, table: &mut SurfaceTable| {
        let Some(m) = mats.get(&logical.0) else {
            // Материал ещё не добавлен в ассеты — попробуем в следующем кадре.
            retry.push(e);
            return;
        };
        let (i, draw) = table.slot(logical.0.id(), m, &mut draws);
        let (cur_draw, cur_tag) = current.get(e).unwrap_or((None, None));
        if cur_draw.is_none_or(|d| d.0.id() != draw.id()) || cur_tag.is_none_or(|t| t.value != i) {
            commands.entity(e).try_insert((MeshMaterial3d(draw), MeshTag::new(i)));
        }
    };
    let mut retry = Vec::new();
    if std::mem::take(&mut table.regroup) {
        pending.clear();
        for (e, logical) in &all {
            assign(e, logical, &mut retry, &mut table);
        }
    } else {
        for (e, logical) in &changed {
            assign(e, logical, &mut retry, &mut table);
        }
        for e in std::mem::take(&mut *pending) {
            if let Ok((e, logical)) = all.get(e) {
                assign(e, logical, &mut retry, &mut table);
            }
        }
    }
    *pending = retry;
}

/// Таблица изменилась — перезаливаем буфер (того же размера — на месте, без новых привязок).
fn upload_table(mut table: ResMut<SurfaceTable>, mut buffers: ResMut<Assets<ShaderBuffer>>) {
    if !table.dirty {
        return;
    }
    table.dirty = false;
    let need = table.rows.len().div_ceil(CHUNK).max(1) * CHUNK;
    if need > table.capacity {
        table.capacity = need;
    }
    if let Some(mut b) = buffers.get_mut(&table.buffer) {
        *b = table_buffer(&table.rows, table.capacity);
    }
}

#[cfg(test)]
mod tests {
    /// «По волне» — только если у видеокарты есть операции над волной во фрагментном шейдере,
    /// и `MRPG_SURF_WAVE=0` это выключает.
    #[test]
    fn wave_reads_need_subgroups() {
        use wgpu::Features as F;
        assert!(super::wave_reads(F::SUBGROUP, None));
        assert!(super::wave_reads(F::SUBGROUP | F::SUBGROUP_VERTEX, Some("1")));
        assert!(!super::wave_reads(F::SUBGROUP, Some("0")));
        assert!(!super::wave_reads(F::SUBGROUP, Some(" 0 ")));
        assert!(!super::wave_reads(F::empty(), None));
        assert!(!super::wave_reads(F::SUBGROUP_VERTEX, None));
    }

    /// Строка таблицы в шейдере — столько vec4, сколько пишет [`super::row`]; общие для вида
    /// числа во всех трёх шейдерах поверхностей одни и те же и в том же порядке, что в
    /// [`super::SurfaceDraw`].
    #[test]
    fn shader_rows_match() {
        let body = |src: &str, name: &str| -> String {
            let start = src.find(&format!("struct {name} {{")).unwrap_or_else(|| panic!("struct {name}"));
            let end = start + src[start..].find('}').unwrap();
            src[start..end].lines().map(|l| l.trim()).filter(|l| !l.is_empty() && !l.starts_with("//")).collect::<Vec<_>>().join("\n")
        };
        let frag = include_str!("shaders/surface.wesl");
        let row = body(frag, "Surface");
        assert_eq!(row.matches(": vec4<f32>,").count(), super::ROW_VEC4, "{row}");
        let shared = body(frag, "SurfaceShared");
        assert_eq!(shared, "struct SurfaceShared {\nroad_a: vec4<f32>,\nroad_b: vec4<f32>,\nfar: vec4<f32>,\nfar_rect: vec4<f32>,");
        assert_eq!(shared, body(include_str!("shaders/surface_vertex.wesl"), "SurfaceShared"), "surface_vertex.wesl");
        assert_eq!(shared, body(include_str!("shaders/surface_prepass_vertex.wesl"), "SurfaceShared"), "surface_prepass_vertex.wesl");
        assert_eq!(shared, body(include_str!("shaders/far_depth.wesl"), "SurfaceShared"), "far_depth.wesl");
        assert_eq!(shared, body(include_str!("shaders/far_screen.wesl"), "SurfaceShared"), "far_screen.wesl");
    }

    /// Материалы, отличающиеся только числами, рисуются одним материалом вида; цвет,
    /// шероховатость и металл уходят в строку таблицы.
    /// Глубины рельефа в строке — те же, что шейдер берёт по номеру слоя.
    #[test]
    fn relief_depths_match_the_shader() {
        let src = include_str!("shaders/surface.wesl");
        let body = src.split("fn layer_depth(layer: i32) -> f32 {").nth(1).unwrap().split("default {").next().unwrap();
        let mut known = std::collections::BTreeMap::new();
        for case in body.lines().filter_map(|l| l.trim().strip_prefix("case ")) {
            let (layers, value) = case.split_once(" { return ").unwrap();
            let value: f32 = value.split(';').next().unwrap().parse().unwrap();
            known.extend(layers.split(',').map(|l| (l.trim().parse::<i32>().unwrap(), value)));
        }
        assert!(known.len() > 15, "{known:?}");
        for layer in -1..crate::surface_layers::LAYERS.len() as i32 + 1 {
            assert_eq!(super::relief_depth(layer as f32), known.get(&layer).copied().unwrap_or(0.0), "слой {layer}");
        }
    }

    #[test]
    fn numbers_share_one_draw_material() {
        use crate::graphics::SurfaceMaterial;
        let mut a = SurfaceMaterial::default();
        a.base.base_color = Color::srgb(0.5, 0.25, 0.1);
        a.base.perceptual_roughness = 0.8;
        a.base.metallic = 0.3;
        a.extension.params.y = 1.5;
        a.extension.photo.x = -1.0;
        let mut b = a.clone();
        b.base.base_color = Color::srgb(0.2, 0.3, 0.4);
        b.extension.color_b.x = 0.7;
        assert_eq!(super::group_key(&a), super::group_key(&b));
        let r = super::row(&a);
        assert_eq!(r[8], LinearRgba::from(a.base.base_color).to_f32_array());
        assert_eq!(r[9][..2], [0.8, 0.3]);
        assert_eq!(r[1], a.extension.params.to_array());
        // Металл у фотоповерхности шейдер из строки не читает: такая остаётся со своей основой.
        let mut metal = a.clone();
        metal.extension.photo.x = 3.0;
        assert!(!super::base_in_row(&metal));
        metal.base.metallic = 0.0;
        assert!(super::base_in_row(&metal));
        // Другая ветка шейдера или другая основа — отдельный материал вида.
        let mut c = a.clone();
        c.extension.far.x = 2.0;
        c.extension.params.x = 19.0;
        assert_ne!(super::group_key(&a), super::group_key(&c));
        let mut d = a.clone();
        d.base.fog_enabled = false;
        assert_ne!(super::group_key(&a), super::group_key(&d));
        // Общие для вида числа (купол дальней земли) — тоже в ключе.
        let mut f = a.clone();
        f.extension.far.y = 3000.0;
        assert_ne!(super::group_key(&a), super::group_key(&f));
        // Прозрачность по маске: цвет основы остаётся в основе, затенение углов считает Bevy.
        let mut m = a.clone();
        m.base.alpha_mode = AlphaMode::Mask(0.5);
        assert_eq!(super::row(&m)[8], [1.0; 4]);
        assert_eq!(super::row(&m)[9][..2], [1.0, 1.0]);
        assert_ne!(super::group_key(&m), super::group_key(&a));
        assert!(super::base_in_row(&a) && !super::base_in_row(&m));
        // С текстурой затенения — тоже: Bevy берёт меньшее из неё и SSAO.
        let mut o = a.clone();
        o.base.occlusion_texture = Some(Handle::default());
        assert!(!super::base_in_row(&o));
        assert_eq!(super::shared_base(&o).base_color, o.base.base_color);
    }

    use bevy::prelude::*;
}

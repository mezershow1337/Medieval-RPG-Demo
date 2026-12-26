//! Растительность и камни Таврики: деревья и кусты-модели с листвой-карточками и LOD,
//! фотосканы известняковых глыб и трава у ног игрока. Всё качается на ветру
//! (shaders/foliage.wesl), далёкие деревья — «импосторы» (две скрещённые плоскости).
//!
//! Модели собираются в Blender: tools/vegetation/blender_trees.py (деревья),
//! tools/vegetation/blender_rocks.py (сканы Poly Haven, CC0). Где стоят деревья и камни,
//! решает раскладка уровня ([`crate::level::Plant`]); траву клиент сеет сам вокруг камеры.
//!
//! Лекарственные травы (шалфей, полынь, мак, мальва…) — модели из tools/vegetation/blender_herbs.py
//! (`models/vegetation/herbs.glb`, атлас `herb_atlas.png`): заросли раскладывает уровень
//! ([`PlantKind::Herb`]), одиночные кустики сбора наряжает [`PlantSlot`].
//!
//! `MRPG_GRASS=0` выключает траву, `MRPG_GRASS=0.5` — вдвое реже.

use crate::level::{HERBS, Plant, PlantKind};
use crate::patches::{Area, Patches};
use bevy::asset::{RenderAssetUsages, embedded_asset};
use bevy::camera::visibility::VisibilityRange;
use bevy::gltf::{Gltf, GltfMesh};
use bevy::image::{CompressedImageFormats, ImageSampler, ImageType};
use bevy::light::NotShadowCaster;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::pbr::{ExtendedMaterial, MaterialExtension, MeshPipelineKey};
use bevy::prelude::*;
use bevy::render::render_resource::{AsBindGroup, CompareFunction, RenderPipelineDescriptor, SpecializedMeshPipelineError};
use bevy::shader::ShaderRef;
use std::collections::HashMap;

pub struct VegetationPlugin;

impl Plugin for VegetationPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "shaders/foliage.wesl");
        app.add_plugins(MaterialPlugin::<FoliageMaterial>::default())
            .init_resource::<Grass>()
            .add_systems(Startup, load_vegetation)
            .add_systems(Update, (spawn_plants, dress_plant_slots, update_wind, update_grass, stream_plant_cells));
    }
}

/// Множитель цвета коры (как BARK_TINT в blender_trees.py): Bark014 слишком светлый.
const BARK_TINT: [f32; 3] = [0.42, 0.36, 0.31];

/// Виды деревьев: файл модели (`models/vegetation/<id>_<n>.glb`) и число вариантов.
const TREES: &[(PlantKind, &str, u32)] = &[
    (PlantKind::Pine, "pine", 3),
    (PlantKind::Oak, "oak", 3),
    (PlantKind::Juniper, "juniper", 3),
    (PlantKind::Cypress, "cypress", 2),
    (PlantKind::Fig, "fig", 2),
    (PlantKind::Shrub, "shrub", 3),
    (PlantKind::Fir, "fir", 3),
    (PlantKind::Vine, "vine", 3),
    // Лоза на беседке во дворе (`pergola` в houses.rs): 0, 1 — у среднего столба, 2 и 3 — у крайних.
    (PlantKind::Vine, "vine_arbor", 4),
];

/// Бит варианта лозы: куст на беседке (модель `vine_arbor_{variant & 3}`), а не на колу.
pub const VINE_ARBOR: u32 = 8;

/// Фотосканы камней (Poly Haven, CC0), `models/rocks/<id>.glb`.
const ROCKS: &[&str] = &["rock_07", "rock_09", "stone_01", "namaqualand_boulder_02", "rock_face_01"];

// ---------------------------------------------------------------------------------------------
// Материал листвы с ветром

pub type FoliageMaterial = ExtendedMaterial<StandardMaterial, FoliageExt>;

#[derive(Asset, AsBindGroup, Reflect, Debug, Clone, Default)]
pub struct FoliageExt {
    /// x — не используется (время шейдер берёт из `globals`), y — сила ветра, z — дрожь листвы, w — запас.
    #[uniform(100)]
    pub wind: Vec4,
    /// xy — направление ветра, z — гибкость (1 — листва, 0.3 — кора), w — запас.
    #[uniform(100)]
    pub dir: Vec4,
    /// x — сила объёмного затенения кроны (тёмный низ и сердцевина, светлая макушка),
    /// y — крона-колонна (0 — шар, 1 — нормали от оси ствола); остальное — запас.
    #[uniform(100)]
    pub shade: Vec4,
}

impl MaterialExtension for FoliageExt {
    fn vertex_shader() -> ShaderRef {
        "embedded://medieval_rpg/shaders/foliage.wesl".into()
    }
    fn prepass_vertex_shader() -> ShaderRef {
        "embedded://medieval_rpg/shaders/foliage.wesl".into()
    }
    fn fragment_shader() -> ShaderRef {
        "embedded://medieval_rpg/shaders/foliage.wesl".into()
    }
    /// Листва с вырезанием: глубину каждой её точки уже нашёл предпроход (с тем же вырезанием), и
    /// в основном проходе красится только точка ровно этой глубины. Прозрачные части карточек, за
    /// которыми видно что-то другое, видеокарта отбрасывает до шейдера: раньше она считала в них
    /// весь свет и выкидывала готовое. `MRPG_BEVY_LEAF=1` — как у Bevy.
    fn specialize(
        _pipeline: &bevy::pbr::MaterialExtensionPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _layout: &bevy::mesh::MeshVertexBufferLayoutRef,
        key: bevy::pbr::MaterialExtensionKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        let main_pass = descriptor
            .fragment
            .as_ref()
            .is_some_and(|f| !f.shader_defs.iter().any(|d| matches!(d, bevy::shader::ShaderDefVal::Bool(name, true) if name == "PREPASS_PIPELINE")));
        if main_pass && let Some(fragment) = descriptor.fragment.as_mut() {
            // Каждая точка листвы идёт через расчёт света Bevy, и тень солнца для свечения дымки там уже
            // прочитана (как у поверхностей, `graphics.rs`).
            fragment.shader_defs.push("FOG_SHADOW_FROM_LIGHT".into());
        }
        if main_pass
            && key.mesh_key.contains(MeshPipelineKey::DEPTH_PREPASS | MeshPipelineKey::MAY_DISCARD)
            && !crate::bevy_shaders::as_in_bevy(crate::bevy_shaders::LEAF_SWITCH)
            && let Some(depth) = descriptor.depth_stencil.as_mut()
        {
            depth.depth_compare = Some(CompareFunction::Equal);
            depth.depth_write_enabled = Some(false);
        }
        Ok(())
    }
}

/// Атласы листвы `textures/vegetation/<id>_atlas.png`.
const ATLASES: [&str; 7] = ["broadleaf", "pine", "scale", "bough", "grass", "herb", "vine"];

/// Сила ветра для вида материала: (сила, дрожь, гибкость).
fn wind_of(kind: WindKind) -> (f32, f32, f32) {
    match kind {
        WindKind::Bark => (0.05, 0.0, 0.3),
        WindKind::Leaves => (0.12, 1.0, 1.0),
        WindKind::Grass => (0.16, 0.6, 1.0),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WindKind {
    Bark,
    Leaves,
    Grass,
}

// ---------------------------------------------------------------------------------------------
// Загрузка

#[derive(Resource)]
struct VegetationAssets {
    trees: Vec<(PlantKind, String, Handle<Gltf>)>,
    herbs: Handle<Gltf>,
    rocks: Vec<(String, Handle<Gltf>)>,
    atlases: HashMap<&'static str, Handle<Image>>,
    bark: (Handle<Image>, Handle<Image>),
    impostors: HashMap<String, Handle<Image>>,
}

/// Материалы с ветром — им обновляются сила и направление ветра (см. [`update_wind`]).
#[derive(Resource, Default)]
struct WindMaterials(Vec<(Handle<FoliageMaterial>, WindKind)>);

/// Растения, которые раскладка уровня передала клиенту (кладёт `level::spawn_level`).
#[derive(Resource)]
pub struct PendingPlants(pub Vec<Plant>);

/// Читает картинку из assets/ сразу (без загрузчика), с мип-уровнями и сжатием BC7 (через кэш
/// на диске); у листвы — с сохранением доли непрозрачных пикселей на мипах, чтобы крона вдали не
/// редела.
pub(crate) fn load_image(images: &mut Assets<Image>, rel: &str, srgb: bool, foliage: bool) -> Handle<Image> {
    load_image_with(images, rel, srgb, foliage, None)
}

/// То же с правкой пикселей до сжатия (на всех мип-уровнях): `edit` — имя правки (для ключа
/// кэша) и сама правка.
pub(crate) fn load_image_with(images: &mut Assets<Image>, rel: &str, srgb: bool, foliage: bool, edit: Option<(&str, &dyn Fn(&mut Image))>) -> Handle<Image> {
    let path = bevy::asset::io::file::FileAssetReader::get_base_path().join("assets").join(rel);
    let Some(bytes) = std::fs::read(&path).map_err(|e| warn!("нет картинки {}: {e}", path.display())).ok() else {
        return images.add(Image::default());
    };
    let q = crate::tex_compress::quality();
    let key = crate::tex_compress::enabled().then(|| crate::tex_compress::key(&[&bytes], &format!("file|{rel}|{srgb}|{foliage}|{}|q{q:?}", edit.map_or("", |e| e.0))));
    let mut img = match key.and_then(crate::tex_compress::load) {
        Some(c) => c.into_image(),
        None => {
            let ext = if rel.ends_with(".png") { "png" } else { "jpg" };
            let Some(img) = Image::from_buffer(&bytes, ImageType::Extension(ext), CompressedImageFormats::NONE, srgb, ImageSampler::Default, RenderAssetUsages::RENDER_WORLD).ok() else {
                warn!("картинка {} не читается", path.display());
                return images.add(Image::default());
            };
            let mut img = img.convert(if srgb { bevy::render::render_resource::TextureFormat::Rgba8UnormSrgb } else { bevy::render::render_resource::TextureFormat::Rgba8Unorm }).unwrap_or(img.clone());
            crate::textures::generate_mips(&mut img, false);
            if foliage {
                keep_alpha_coverage(&mut img, 0.45);
            }
            if let Some((_, f)) = edit {
                f(&mut img);
            }
            if let Some(k) = key
                && crate::tex_compress::compress(&mut img, q)
            {
                crate::tex_compress::store(k, &img);
            }
            img
        }
    };
    // Растительность и раньше грузилась целиком (1024): предел настройки «Текстуры» — не ниже этого.
    let cap = crate::textures::texture_cap();
    crate::textures::cap_size(&mut img, if cap == 0 { 0 } else { cap.max(1024) });
    img.asset_usage = RenderAssetUsages::RENDER_WORLD;
    img.sampler = crate::textures::quality_sampler(!foliage);
    images.add(img)
}

/// На каждом мип-уровне подбирает множитель альфы так, чтобы доля пикселей выше `cutoff`
/// была как на исходной картинке (иначе листва на расстоянии становится прозрачной).
fn keep_alpha_coverage(img: &mut Image, cutoff: f32) {
    let size = img.texture_descriptor.size;
    let levels = img.texture_descriptor.mip_level_count;
    let Some(data) = img.data.as_mut() else { return };
    let coverage = |px: &[u8], scale: f32| px.chunks_exact(4).filter(|p| p[3] as f32 / 255.0 * scale > cutoff).count() as f32 / (px.len() / 4).max(1) as f32;
    let (mut w, mut h) = (size.width as usize, size.height as usize);
    let mut off = 0;
    let mut target = 0.0;
    for level in 0..levels {
        let len = w * h * 4;
        if off + len > data.len() {
            break;
        }
        let px = &mut data[off..off + len];
        if level == 0 {
            target = coverage(px, 1.0);
        } else {
            let (mut lo, mut hi) = (0.5f32, 4.0f32);
            for _ in 0..12 {
                let mid = (lo + hi) / 2.0;
                if coverage(px, mid) < target {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            for p in px.chunks_exact_mut(4) {
                p[3] = (p[3] as f32 * hi).min(255.0) as u8;
            }
        }
        off += len;
        w = (w / 2).max(1);
        h = (h / 2).max(1);
    }
}

fn load_vegetation(mut commands: Commands, server: Res<AssetServer>, mut images: ResMut<Assets<Image>>) {
    if crate::level::active() != crate::level::LevelKind::Chersonesus {
        return;
    }
    let started = std::time::Instant::now();
    let mut trees: Vec<(PlantKind, String, Handle<Gltf>)> = Vec::new();
    let mut impostors = HashMap::new();
    for &(kind, name, n) in TREES {
        for v in 0..n {
            let id = format!("{name}_{v}");
            trees.push((kind, id.clone(), server.load(format!("models/vegetation/{id}.glb"))));
            // У лозы импостора нет: вдали её рисует облегчённая листва (виноградник видят сверху).
            if kind != PlantKind::Vine {
                impostors.insert(id.clone(), load_image(&mut images, &format!("textures/vegetation/{id}_imp.png"), true, true));
            }
        }
    }
    let rocks: Vec<(String, Handle<Gltf>)> = ROCKS.iter().map(|r| (r.to_string(), server.load(format!("models/rocks/{r}.glb")))).collect();
    let mut atlases = HashMap::new();
    for a in ATLASES {
        atlases.insert(a, load_image(&mut images, &format!("textures/vegetation/{a}_atlas.png"), true, true));
    }
    let herbs: Handle<Gltf> = server.load("models/vegetation/herbs.glb");
    crate::loading::track(&herbs);
    for (_, _, h) in &trees {
        crate::loading::track(h);
    }
    for (_, h) in &rocks {
        crate::loading::track(h);
    }
    let bark = (
        load_image(&mut images, "textures/vegetation/bark_albedo.jpg", true, false),
        load_image(&mut images, "textures/vegetation/bark_nrm.jpg", false, false),
    );
    info!("Растительность: текстуры за {:.2} с", started.elapsed().as_secs_f32());
    commands.insert_resource(VegetationAssets { trees, herbs, rocks, atlases, bark, impostors });
    commands.init_resource::<WindMaterials>();
}

// ---------------------------------------------------------------------------------------------
// Деревья, кусты, камни

/// Готовая модель: меши LOD и материалы.
#[derive(Clone)]
struct TreeModel {
    kind: PlantKind,
    height: f32,
    lod0: (Handle<Mesh>, Handle<Mesh>),
    lod1: (Handle<Mesh>, Handle<Mesh>),
    /// У лозы импостора нет.
    imp: Option<Handle<Mesh>>,
    /// Грозди лозы (ближний и дальний LOD).
    fruit: Option<(Handle<Mesh>, Handle<Mesh>)>,
    /// Номер модели лозы на беседке (`vine_arbor_N`).
    arbor: Option<u32>,
    bark: Handle<FoliageMaterial>,
    leaf: Handle<FoliageMaterial>,
    imp_mat: Handle<FoliageMaterial>,
}

/// Гроздь на лозе: сорт и очередь сбора (`vineyard_client` показывает и прячет грозди по
/// времени года и ходу сбора).
#[derive(Component, Clone, Copy, Debug)]
pub struct VineFruit {
    pub white: bool,
    /// Ряд в очереди сбора (`vineyard::rows()`), 255 — лоза не на клере (обирают к концу сбора).
    pub rank: u8,
    /// Лоза в ряду (от восточного конца) и сколько лоз в ряду.
    pub k: u8,
    pub n: u8,
}

/// Листва лоз (один материал на все лозы): `vineyard_client` желтит её осенью и убирает на
/// зиму (прозрачность ниже порога маски — листья не рисуются и не дают тени).
#[derive(Resource, Clone)]
pub struct VineLeafMaterial {
    pub handle: Handle<FoliageMaterial>,
    /// Летний оттенок (как в `look`).
    pub summer: Color,
}

/// Материалы гроздей: зелёные (до августа), спелые чёрные и белые.
#[derive(Resource, Clone)]
pub struct VineFruitMaterials {
    pub unripe: Handle<FoliageMaterial>,
    pub red: Handle<FoliageMaterial>,
    pub white: Handle<FoliageMaterial>,
}

#[derive(Clone)]
struct RockModel {
    size: f32,
    lod0: Handle<Mesh>,
    lod1: Handle<Mesh>,
    mat: Handle<StandardMaterial>,
    /// Под водой: тёмная, в бурой плёнке обрастаний и зеленоватая.
    sea_mat: Handle<StandardMaterial>,
}

/// Листва и цвет коры по видам: (атлас, оттенок листвы, оттенок коры).
fn look(kind: PlantKind) -> (&'static str, Color, [f32; 3]) {
    match kind {
        // Хвоя крымской сосны тёмная, кора серо-бурая.
        PlantKind::Pine => ("pine", Color::linear_rgb(1.5, 1.45, 1.2), [0.92, 0.84, 0.84]),
        // Дуб пушистый: листья снизу опушённые — серовато-зелёная крона.
        PlantKind::Oak => ("broadleaf", Color::srgb(0.78, 0.78, 0.6), [0.9, 0.9, 0.9]),
        // Можжевельник высокий — сизый.
        PlantKind::Juniper => ("scale", Color::linear_rgb(1.2, 0.92, 0.9), [1.0, 0.85, 0.8]),
        PlantKind::Cypress => ("scale", Color::linear_rgb(0.98, 0.78, 0.72), [0.9, 0.8, 0.75]),
        // Инжир — светлая сочная листва, гладкая серая кора.
        PlantKind::Fig => ("broadleaf", Color::srgb(1.05, 1.12, 0.85), [1.25, 1.25, 1.25]),
        PlantKind::Shrub => ("broadleaf", Color::srgb(0.84, 0.76, 0.52), [0.9, 0.85, 0.8]),
        // Хвоя в бору тёмная, с сизым отливом; затенение кроны — в цвете вершин модели.
        PlantKind::Fir => ("bough", Color::srgb(0.66, 0.58, 0.64), [0.74, 0.72, 0.74]),
        PlantKind::Rock | PlantKind::Herb => ("broadleaf", Color::WHITE, [1.0, 1.0, 1.0]),
        // Лоза: старая кора бурая, волокнистая; лист — атлас виноградных листьев.
        PlantKind::Vine => ("vine", Color::srgb(0.92, 0.95, 0.82), [1.05, 0.92, 0.82]),
    }
}

/// Скругление нормалей листвы по кроне: (доля, высота середины кроны в единицах модели —
/// см. высоты пород в tools/vegetation/blender_trees.py). У конической сосны нормали уже
/// такие в самой модели.
fn crown_of(kind: PlantKind) -> Option<(f32, f32)> {
    match kind {
        PlantKind::Pine => Some((0.85, 8.0)),
        PlantKind::Oak => Some((0.85, 4.9)),
        PlantKind::Juniper => Some((0.8, 2.2)),
        PlantKind::Cypress => Some((0.7, 4.6)),
        PlantKind::Fig => Some((0.85, 2.8)),
        PlantKind::Shrub => Some((0.8, 0.8)),
        // Куст лозы — «шар» вокруг подвязки к колу.
        PlantKind::Vine => Some((0.55, 1.0)),
        PlantKind::Fir | PlantKind::Rock | PlantKind::Herb => None,
    }
}

/// Сила объёмного затенения кроны (`FoliageExt::shade.x`). Шейдер считает крону шаром вокруг её
/// середины; у узкой колонны кипариса шара нет — с полной силой нижняя половина уходила в черноту.
fn shade_of(kind: PlantKind) -> f32 {
    match kind {
        PlantKind::Cypress => 0.3,
        PlantKind::Vine => 0.55,
        PlantKind::Fir | PlantKind::Rock | PlantKind::Herb => 0.0,
        _ => 1.0,
    }
}

/// Насколько крона — колонна, а не шар (`FoliageExt::shade.y`): у кипариса нормали «от середины
/// кроны» ниже середины смотрели в землю, и вся нижняя половина дерева стояла без солнца —
/// чёрной, с резкой границей посередине. У колонны нормали идут от оси ствола.
fn column_of(kind: PlantKind) -> f32 {
    match kind {
        PlantKind::Cypress => 0.88,
        PlantKind::Juniper => 0.4,
        _ => 0.0,
    }
}

/// Добавка рассеянного света в кроне (`FoliageExt::dir.w`): свет неба проходит сквозь хвою и
/// листья, и теневой бок дерева тёмно-зелёный, а не чёрный. У тёмных хвойных добавка больше.
fn fill_of(kind: PlantKind) -> f32 {
    match kind {
        PlantKind::Fir => 1.25,
        // Кипарис — плотная тёмная колонна: без большой добавки теневая сторона уходит в черноту.
        PlantKind::Cypress => 2.1,
        PlantKind::Pine | PlantKind::Juniper => 1.2,
        _ => 0.8,
    }
}

fn foliage_material(base: StandardMaterial, kind: WindKind) -> FoliageMaterial {
    // Шейдер листвы не ждёт здесь ни металла, ни своего свечения, ни толщины, ни полупрозрачности
    // (foliage.wesl).
    debug_assert!(base.metallic == 0.0 && base.emissive == LinearRgba::BLACK && base.thickness == 0.0);
    debug_assert!(matches!(base.alpha_mode, AlphaMode::Opaque | AlphaMode::Mask(_)));
    let (s, flutter, flex) = wind_of(kind);
    ExtendedMaterial { base, extension: FoliageExt { wind: Vec4::new(0.0, s, flutter, 0.0), dir: Vec4::new(0.8, 0.45, flex, 0.0), shade: Vec4::ZERO } }
}

fn mesh_named(gltf: &Gltf, gltf_meshes: &Assets<GltfMesh>, name: &str) -> Option<Handle<Mesh>> {
    gltf.named_meshes.get(name).and_then(|h| gltf_meshes.get(h)).and_then(|m| m.primitives.first()).map(|p| p.mesh.clone())
}

/// Габариты меша (min, max) по позициям вершин.
/// Наибольший размер скана камня (м), как он лежит в `models/rocks/<id>.glb`.
fn rock_scan_size(id: &str) -> f32 {
    match id {
        "rock_07" => 0.32,
        "rock_09" => 0.14,
        "stone_01" => 0.15,
        "namaqualand_boulder_02" => 2.52,
        "rock_face_01" => 4.95,
        _ => 1.0,
    }
}

fn mesh_bounds(mesh: &Mesh) -> Option<(Vec3, Vec3)> {
    let pos = mesh.attribute(Mesh::ATTRIBUTE_POSITION)?.as_float3()?;
    let mut min = Vec3::splat(f32::MAX);
    let mut max = Vec3::splat(f32::MIN);
    for p in pos {
        min = min.min(Vec3::from(*p));
        max = max.max(Vec3::from(*p));
    }
    Some((min, max))
}

/// Стволы в моделях гранёные (нормали по граням восьмиугольника): тонкому стволу это не вредит,
/// а толстый ствол ели вблизи выходил тёсаным брусом. Усредняем нормали вершин, стоящих в одной
/// точке, — ствол круглый.
fn smooth_bark(mesh: &mut Mesh) {
    let (Some(pos), Some(nrm)) = (mesh.attribute(Mesh::ATTRIBUTE_POSITION).and_then(|a| a.as_float3()).map(<[_]>::to_vec), mesh.attribute(Mesh::ATTRIBUTE_NORMAL).and_then(|a| a.as_float3()).map(<[_]>::to_vec)) else { return };
    let key = |p: &[f32; 3]| [(p[0] * 2000.0).round() as i32, (p[1] * 2000.0).round() as i32, (p[2] * 2000.0).round() as i32];
    let mut sum: HashMap<[i32; 3], Vec3> = HashMap::new();
    for (p, n) in pos.iter().zip(&nrm) {
        *sum.entry(key(p)).or_default() += Vec3::from(*n);
    }
    let out: Vec<[f32; 3]> = pos.iter().zip(&nrm).map(|(p, n)| sum[&key(p)].try_normalize().unwrap_or(Vec3::from(*n)).to_array()).collect();
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, out);
}

/// Ближние грозди видны там же, где ближняя листва.
fn near_fruit(d0: f32) -> VisibilityRange {
    VisibilityRange { start_margin: 0.0..0.0, end_margin: d0..d0 + 8.0, use_aabb: false }
}

/// Во сколько раз притушить импостор, чтобы он совпал с живой кроной: у лиственных запечённая
/// картинка светлее кроны, у хвойных она уже выровнена (fix_impostors.py) — лишнее затемнение
/// превращало дальние можжевельники и кипарисы в чёрные кляксы.
fn imp_gain(kind: PlantKind) -> f32 {
    match kind {
        PlantKind::Fir => 0.75,
        PlantKind::Pine | PlantKind::Juniper | PlantKind::Cypress => 1.0,
        _ => 0.55,
    }
}

#[allow(clippy::too_many_arguments)]
fn spawn_plants(
    mut commands: Commands,
    pending: Option<Res<PendingPlants>>,
    assets: Option<Res<VegetationAssets>>,
    server: Res<AssetServer>,
    gltfs: Res<Assets<Gltf>>,
    gltf_meshes: Res<Assets<GltfMesh>>,
    gltf_materials: Res<Assets<bevy::gltf::GltfMaterial>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut foliage: ResMut<Assets<FoliageMaterial>>,
    mut standard: ResMut<Assets<StandardMaterial>>,
    mut wind: Option<ResMut<WindMaterials>>,
) {
    let (Some(pending), Some(assets)) = (pending, assets) else { return };
    let failed = |h: &Handle<Gltf>| matches!(server.get_load_state(h), Some(bevy::asset::LoadState::Failed(_)));
    let all = assets.trees.iter().map(|t| &t.2).chain(assets.rocks.iter().map(|r| &r.1)).chain([&assets.herbs]);
    if all.clone().any(|h| !server.is_loaded_with_dependencies(h) && !failed(h)) {
        return;
    }
    let Some(wind) = wind.as_mut() else { return };
    let started = std::time::Instant::now();

    // Материалы по видам.
    let mut bark_mats: HashMap<PlantKind, Handle<FoliageMaterial>> = HashMap::new();
    let mut leaf_mats: HashMap<PlantKind, Handle<FoliageMaterial>> = HashMap::new();
    for &(kind, _, _) in TREES {
        let (atlas, tint, bark_tint) = look(kind);
        let bark = foliage.add(foliage_material(
            StandardMaterial {
                base_color: Color::linear_rgb(BARK_TINT[0] * bark_tint[0], BARK_TINT[1] * bark_tint[1], BARK_TINT[2] * bark_tint[2]),
                base_color_texture: Some(assets.bark.0.clone()),
                normal_map_texture: Some(assets.bark.1.clone()),
                perceptual_roughness: 0.92,
                reflectance: 0.3,
                ..default()
            },
            WindKind::Bark,
        ));
        let crown = crown_of(kind);
        let mut leaf = foliage_material(
            StandardMaterial {
                base_color: tint,
                base_color_texture: assets.atlases.get(atlas).cloned(),
                alpha_mode: AlphaMode::Mask(0.45),
                // Со скруглёнными нормалями изнанку листа не переворачиваем: нормаль уже
                // смотрит наружу кроны с обеих сторон карточки.
                double_sided: crown.is_none(),
                cull_mode: None,
                perceptual_roughness: 0.9,
                reflectance: 0.12,
                // Свет сквозь листву (контровое солнце просвечивает крону). Больше не ставим:
                // в Bevy пропускание отнимает столько же у отражённого света и крона темнеет.
                diffuse_transmission: 0.15,
                ..default()
            },
            WindKind::Leaves,
        );
        if let Some((round, center)) = crown {
            leaf.extension.wind.x = round;
            leaf.extension.wind.w = center;
            leaf.extension.shade.x = shade_of(kind);
            leaf.extension.shade.y = column_of(kind);
        }
        leaf.extension.dir.w = fill_of(kind);
        let leaf = foliage.add(leaf);
        wind.0.push((bark.clone(), WindKind::Bark));
        wind.0.push((leaf.clone(), WindKind::Leaves));
        if kind == PlantKind::Vine {
            commands.insert_resource(VineLeafMaterial { handle: leaf.clone(), summer: tint });
        }
        bark_mats.insert(kind, bark);
        leaf_mats.insert(kind, leaf);
    }

    // Модели деревьев.
    let mut models: HashMap<PlantKind, Vec<TreeModel>> = HashMap::new();
    for (kind, id, h) in &assets.trees {
        let Some(gltf) = gltfs.get(h) else {
            warn!("нет модели дерева {id}");
            continue;
        };
        let m = |suffix: &str| mesh_named(gltf, &gltf_meshes, &format!("{id}_{suffix}"));
        let imp = m("imp");
        let (Some(b0), Some(l0), Some(b1), Some(l1)) = (m("lod0_bark"), m("lod0_leaf"), m("lod1_bark"), m("lod1_leaf")) else {
            warn!("в модели {id} не все LOD");
            continue;
        };
        if imp.is_none() && *kind != PlantKind::Vine {
            warn!("в модели {id} нет импостора");
            continue;
        }
        // Грозди — шейдером листвы: без второго UV (ветер) его конвейер не собирается, и
        // кадр так и не дорисовывается (снимки экрана не сохраняются) — лучше без гроздей.
        let fruit = m("lod0_fruit").zip(m("lod1_fruit")).filter(|(a, c)| {
            let ok = [a, c].iter().all(|h| meshes.get(*h).is_some_and(|me| me.attribute(Mesh::ATTRIBUTE_UV_1).is_some()));
            if !ok {
                warn!("у гроздей {id} нет второго UV (ветра) — грозди не рисуем");
            }
            ok
        });
        for h in [&b0, &b1] {
            if let Some(mut mesh) = meshes.get_mut(h) {
                smooth_bark(&mut mesh);
            }
        }
        let height = [&b0, &l0].iter().filter_map(|h| meshes.get(*h)).filter_map(mesh_bounds).map(|(_, max)| max.y).fold(0.5f32, f32::max);
        let (_, tint, _) = look(*kind);
        let mut imp_m = foliage_material(
            StandardMaterial {
                // Запечённый импостор светлее живой кроны — вдали деревья выходили бледными «призраками».
                // (У хвойных импостер уже выровнен под затенённую крону — fix_impostors.py.)
                base_color: Color::from((tint.to_linear() * imp_gain(*kind)).with_alpha(1.0)),
                base_color_texture: assets.impostors.get(id).cloned(),
                alpha_mode: AlphaMode::Mask(0.45),
                // Изнанку не переворачиваем: нормали импостора смотрят вверх, и перевёрнутая
                // изнанка смотрела бы в землю — плоскость, видимая с тыла, выходила чёрной.
                double_sided: false,
                cull_mode: None,
                perceptual_roughness: 0.9,
                reflectance: 0.2,
                ..default()
            },
            WindKind::Leaves,
        );
        // Свет на импосторе — как на живой кроне: по «круглым» нормалям от середины кроны.
        if let Some((round, center)) = crown_of(*kind) {
            imp_m.extension.wind.x = round;
            imp_m.extension.wind.w = center;
            imp_m.extension.shade.x = shade_of(*kind);
            imp_m.extension.shade.y = column_of(*kind);
        }
        imp_m.extension.dir.w = fill_of(*kind);
        let imp_mat = foliage.add(imp_m);
        wind.0.push((imp_mat.clone(), WindKind::Leaves));
        models.entry(*kind).or_default().push(TreeModel {
            kind: *kind,
            height,
            arbor: id.strip_prefix("vine_arbor_").and_then(|n| n.parse().ok()),
            lod0: (b0, l0),
            lod1: (b1, l1),
            imp,
            fruit,
            bark: bark_mats[kind].clone(),
            leaf: leaf_mats[kind].clone(),
            imp_mat,
        });
    }

    // Камни: материал из скана, приглушённый под серый местный известняк (в скане розоватые
    // и рыжие пятна — на сером откосе глыбы выходили «кирпичами»).
    let mut rocks: Vec<RockModel> = Vec::new();
    for (id, h) in &assets.rocks {
        let Some(gltf) = gltfs.get(h) else { continue };
        let (Some(l0), Some(l1)) = (gltf.named_meshes.get(format!("{id}_lod0").as_str()), gltf.named_meshes.get(format!("{id}_lod1").as_str())) else {
            warn!("в скане {id} нет LOD");
            continue;
        };
        let (Some(g0), Some(g1)) = (gltf_meshes.get(l0), gltf_meshes.get(l1)) else { continue };
        let (Some(p0), Some(p1)) = (g0.primitives.first(), g1.primitives.first()) else { continue };
        let mut sm = p0.material.as_ref().and_then(|m| gltf_materials.get(m)).map(bevy::pbr::gltf::standard_material_from_gltf_material).unwrap_or_default();
        sm.base_color = Color::linear_rgb(0.7, 0.75, 0.8);
        // Сетка в главном мире бывает уже выгружена (только для рендера) — тогда берём размер
        // скана из таблицы, иначе камни выходят то с гальку, то со скалу.
        let size = meshes.get(&p0.mesh).and_then(mesh_bounds).map(|(a, b)| (b - a).max_element()).filter(|s| *s > 0.0).unwrap_or_else(|| rock_scan_size(id));
        debug!("скан камня {id}: {size:.2} м");
        let mut sea = sm.clone();
        sea.base_color = Color::linear_rgb(0.36, 0.38, 0.27);
        sea.perceptual_roughness = 0.95;
        sea.reflectance = 0.25;
        rocks.push(RockModel { size, lod0: p0.mesh.clone(), lod1: p1.mesh.clone(), mat: standard.add(sm), sea_mat: standard.add(sea) });
    }

    // Грозди: ягоды с восковым налётом (матовые, с мягким бликом); оттенок вершин — яркость ягоды.
    let mut fruit_mat = |c: Color, rough: f32, reflect: f32, trans: f32| {
        let mut m = foliage_material(
            StandardMaterial { base_color: c, perceptual_roughness: rough, reflectance: reflect, diffuse_transmission: trans, ..default() },
            WindKind::Leaves,
        );
        // Ягоды не трепещут, как листья: только качаются вместе с побегом.
        m.extension.wind.z = 0.0;
        let h = foliage.add(m);
        wind.0.push((h.clone(), WindKind::Leaves));
        h
    };
    let fruit_mats = VineFruitMaterials {
        unripe: fruit_mat(Color::srgb(0.42, 0.56, 0.2), 0.38, 0.4, 0.1),
        // Чёрный виноград — сине-чёрный под сизым восковым налётом (не лиловый и не глянцевый).
        red: fruit_mat(Color::srgb(0.1, 0.075, 0.13), 0.68, 0.3, 0.0),
        white: fruit_mat(Color::srgb(0.6, 0.6, 0.3), 0.55, 0.35, 0.2),
    };
    commands.insert_resource(fruit_mats.clone());

    let herbs = herb_models(&assets, &gltfs, &gltf_meshes, &mut foliage, wind);
    let trees = models.iter().map(|(k, list)| (*k, list.iter().map(|m| (m.lod0.clone(), m.bark.clone(), m.leaf.clone(), m.height)).collect())).collect();
    let lib = PlantModels { models, rocks, fruit_mats };
    let mut counts: HashMap<PlantKind, usize> = HashMap::new();
    let mut cells: HashMap<(i32, i32, u8), (f32, Vec<Plant>)> = HashMap::new();
    for plant in &pending.0 {
        *counts.entry(plant.kind).or_default() += 1;
        let (bucket, reach) = reach_bucket(plant_reach(plant));
        let key = ((plant.pos.x / CELL).floor() as i32, (plant.pos.z / CELL).floor() as i32, bucket);
        cells.entry(key).or_insert_with(|| (reach, Vec::new())).1.push(plant.clone());
    }
    // Ячейки: растения одной клетки карты с похожей дальностью. Сущности растений есть только
    // у ячеек в пределах своей дальности (`stream_plant_cells`): дальние не перебираются
    // каждый кадр проверками видимости, дальностей LOD и теней солнца и факелов.
    let n_cells = cells.len();
    for (reach, plants) in cells.into_values() {
        commands.spawn(plant_cell(plants, reach, None));
    }
    debug!("растительность: {n_cells} ячеек по {CELL} м");
    commands.insert_resource(lib);
    info!("Растительность: {:?} за {:.2} с", counts, started.elapsed().as_secs_f32());
    commands.insert_resource(PlantMeshes { herbs, trees });
    commands.remove_resource::<PendingPlants>();
}

/// Модели трав из `herbs.glb`: по две на вид ([`HERBS`]) и материал вида (у кустов —
/// с объёмом кроны: середина своя для каждой высоты модели).
pub struct HerbModels {
    meshes: Vec<[Option<Handle<Mesh>>; 2]>,
    mats: Vec<Handle<FoliageMaterial>>,
}

impl HerbModels {
    /// Сетка для номера `variant` (вид × 2 + вариант) и масштаб под высоту `height`.
    fn pick(&self, variant: u32, height: f32) -> Option<(Handle<Mesh>, Handle<FoliageMaterial>, f32)> {
        let i = variant as usize / 2;
        let mesh = self.meshes.get(i)?[variant as usize % 2].clone().or_else(|| self.meshes[i][0].clone())?;
        Some((mesh, self.mats.get(i)?.clone(), height / HERBS[i].1))
    }
}

/// Готовые сетки растений — для кустиков, которые появляются не из раскладки уровня
/// (одиночные травы сбора, см. [`PlantSlot`]).
#[derive(Resource)]
pub struct PlantMeshes {
    herbs: HerbModels,
    /// По видам деревьев: (ближний LOD коры и листвы, материалы коры и листвы, высота модели).
    trees: HashMap<PlantKind, Vec<((Handle<Mesh>, Handle<Mesh>), Handle<FoliageMaterial>, Handle<FoliageMaterial>, f32)>>,
}

/// Место для растения на сущности: растительность сама добавит ей дочерние сетки, когда модели
/// загрузятся. Для [`PlantKind::Herb`] `variant` — вид × 2 + вариант, как у [`Plant`].
#[derive(Component, Clone, Copy, Debug)]
pub struct PlantSlot {
    pub kind: PlantKind,
    pub height: f32,
    pub variant: u32,
}

#[derive(Component)]
struct Dressed;

/// Сторона клетки, по которой растения собираются в ячейки, м.
const CELL: f32 = 96.0;

/// Ячейка растительности: прямоугольник растений (по корням), докуда видно самое дальнее,
/// сами растения и какие из них сейчас созданы.
///
/// У деревьев сущности в две ступени: дальняя (импостер) живёт, пока ячейка ближе своей
/// дальности (до ~930 м), ближняя (стволы и кроны LOD0 и LOD1, грозди) — только ближе
/// `near_reach` (до ~210 м). Дальше ближние ступени всё равно не рисуются (их растворяет
/// дальность видимости), а сущностей у дерева было пять вместо одной: каждый кадр их
/// перебирали проверки видимости, дальностей, теней и подготовки материалов.
#[derive(Component)]
struct PlantCell {
    min: Vec2,
    max: Vec2,
    reach: f32,
    /// Докуда видна ближняя ступень хоть одного дерева ячейки (0 — деревьев нет).
    near_reach: f32,
    /// Докуда рисовать импостеры (`None` — по росту дерева).
    far_end: Option<f32>,
    plants: Vec<Plant>,
    /// Все растения; у деревьев — дальняя ступень.
    far: Stage,
    /// Ближние ступени деревьев.
    near: Stage,
}

/// Ячейка с этими растениями: `reach` — ближе скольких метров они уже могут быть видны, `far_end` — докуда
/// рисовать импостеры деревьев (`None` — по их росту).
pub fn plant_cell(plants: Vec<Plant>, reach: f32, far_end: Option<f32>) -> impl Bundle {
    let roots = || plants.iter().map(|p| p.pos.xz());
    let (min, max) = (roots().fold(Vec2::MAX, Vec2::min), roots().fold(Vec2::MIN, Vec2::max));
    let near_reach = plants.iter().map(plant_near_reach).fold(0.0, f32::max);
    (Transform::IDENTITY, Visibility::Visible, PlantCell { min, max, reach, near_reach, far_end, plants, far: default(), near: default() })
}

/// Одна ступень растений ячейки.
#[derive(Default)]
struct Stage {
    /// Нужна ли она сейчас.
    wanted: bool,
    /// Сколько первых растений ячейки уже создано.
    done: usize,
    entities: Vec<Entity>,
}

/// Сколько растений создаётся или убирается за кадр, пока их не видно. В ячейке их бывает под семь сотен, и
/// все разом они задерживали кадр: на бегу игра запиналась у каждой рощи и у виноградника.
const PLANTS_PER_FRAME: usize = 24;

/// Докуда (м от камеры) видно хоть один LOD растения — те же дальности, что в `spawn_plant`
/// и `herb_range`, с запасом на край растворения.
fn plant_reach(plant: &Plant) -> f32 {
    match plant.kind {
        PlantKind::Herb => (34.0 + plant.height * 32.0).min(90.0) + 12.0,
        PlantKind::Rock => {
            if plant.pos.y + plant.height * 0.3 < crate::level::WATER_Y - 0.3 {
                170.0
            } else {
                (120.0 + plant.height * 150.0).min(500.0) + 20.0
            }
        }
        // У лозы `height` — масштаб модели, а не рост: берём самую большую дальность.
        PlantKind::Vine => 900.0 + 30.0,
        _ => 900.0 * (plant.height / 8.0).clamp(0.35, 1.0) + 30.0,
    }
}

/// Докуда (м от камеры) видна ближняя ступень дерева (стволы и кроны LOD0/LOD1, грозди) — по
/// тем же дальностям, что в [`spawn_plant`], с запасом. У камней и трав ступеней нет — 0.
fn plant_near_reach(plant: &Plant) -> f32 {
    match plant.kind {
        PlantKind::Herb | PlantKind::Rock => 0.0,
        // У лозы рост — масштаб × высота модели: берём самую большую дальность.
        PlantKind::Vine => 120.0 * 1.5 + 15.0 + 10.0,
        _ => 120.0 * (plant.height / 8.0).clamp(0.35, 1.5) + 15.0 + 10.0,
    }
}

/// Корзина дальности (чтобы в одной ячейке трава не держала видимыми далёкие деревья и наоборот).
fn reach_bucket(reach: f32) -> (u8, f32) {
    const B: [f32; 5] = [110.0, 220.0, 360.0, 560.0, 960.0];
    let i = B.iter().position(|b| reach <= *b).unwrap_or(B.len() - 1);
    (i as u8, B[i].max(reach))
}

/// Ячейки растений: ближе своей дальности — создать растения, дальше (с запасом) — убрать.
/// На границе растения и так не видны (дальше конца их LOD), так что подмены не заметно.
#[allow(clippy::too_many_arguments)]
fn stream_plant_cells(
    mut commands: Commands,
    time: Res<Time>,
    mut next: Local<f32>,
    // Ячейки, где создано или убрано ещё не всё.
    mut unsettled: Local<Vec<Entity>>,
    lib: Option<Res<PlantModels>>,
    meshes: Option<Res<PlantMeshes>>,
    cameras: Query<(&GlobalTransform, &Camera), With<Camera3d>>,
    mut cells: Query<(Entity, &mut PlantCell)>,
) {
    let (Some(lib), Some(meshes)) = (lib, meshes) else { return };
    let mut budget = PLANTS_PER_FRAME;
    unsettled.retain(|e| cells.get_mut(*e).is_ok_and(|(e, mut cell)| cell.settle(&mut commands, e, &lib, &meshes.herbs, &mut budget)));
    let now = time.elapsed_secs();
    let look = now >= *next;
    if look {
        *next = now + 0.25;
    }
    let Some(cam) = crate::graphics::active_camera(&cameras) else { return };
    // `MRPG_PLANT_CELLS=0` — все растения всегда (сравнить картинку и скорость).
    static ALL: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let all = *ALL.get_or_init(|| std::env::var("MRPG_PLANT_CELLS").is_ok_and(|v| v == "0"));
    let c = cam.translation().xz();
    for (e, mut cell) in &mut cells {
        // Новая ячейка очереди не ждёт: лес в горах прибывает по нескольку участков за кадр.
        if !look && !cell.is_added() {
            continue;
        }
        // По горизонтали до прямоугольника корней (высоту не считаем — так ячейка живёт дольше).
        let d = if all { 0.0 } else { (c.clamp(cell.min, cell.max) - c).length() };
        if !cell.look(&mut commands, d) {
            continue;
        }
        // Уже в пределах видимости (вход в игру, телепорт) — всё сразу.
        if d < cell.reach && cell.far.unsettled(cell.plants.len()) || d < cell.near_reach {
            let mut whole = usize::MAX;
            cell.settle(&mut commands, e, &lib, &meshes.herbs, &mut whole);
        } else if !unsettled.contains(&e) {
            unsettled.push(e);
        }
    }
}

impl Stage {
    /// До растений ступени `d` метров, видно их с `reach`. Запас на вход и на выход разный: на границе они не
    /// создаются и не убираются по очереди.
    fn look(&mut self, commands: &mut Commands, d: f32, reach: f32) {
        if reach > 0.0 && d < reach + 15.0 {
            if !self.wanted {
                // Понадобилась снова, а прежние растения убраны ещё не все: начинаем с чистого места.
                self.entities.drain(..).for_each(|n| commands.entity(n).despawn());
                self.done = 0;
            }
            self.wanted = true;
        } else if d > reach + 45.0 {
            self.wanted = false;
        }
    }

    /// Создано или убрано ещё не всё.
    fn unsettled(&self, plants: usize) -> bool {
        if self.wanted { self.done < plants } else { !self.entities.is_empty() }
    }
}

impl PlantCell {
    /// Решает, какие ступени нужны с расстояния `d`; `true` — есть что создать или убрать.
    fn look(&mut self, commands: &mut Commands, d: f32) -> bool {
        self.far.look(commands, d, self.reach);
        self.near.look(commands, d, self.near_reach);
        self.far.unsettled(self.plants.len()) || self.near.unsettled(self.plants.len())
    }

    /// Создаёт недостающие растения и убирает лишние, не больше `budget`; `true` — сделано ещё не всё.
    fn settle(&mut self, commands: &mut Commands, e: Entity, lib: &PlantModels, herbs: &HerbModels, budget: &mut usize) -> bool {
        for (stage, parts) in [(&mut self.far, PlantParts::Far), (&mut self.near, PlantParts::Near)] {
            if !stage.wanted {
                // У дерева вблизи сущностей четыре и больше.
                let left = stage.entities.len().saturating_sub(budget.saturating_mul(4));
                *budget -= (stage.entities.len() - left).div_ceil(4).min(*budget);
                stage.entities.drain(left..).for_each(|n| commands.entity(n).despawn());
                continue;
            }
            let end = stage.done.saturating_add(*budget).min(self.plants.len());
            *budget -= end - stage.done;
            let made = stage.entities.len();
            for plant in &self.plants[stage.done..end] {
                if parts == PlantParts::Near && plant_near_reach(plant) == 0.0 {
                    continue;
                }
                if plant.kind == PlantKind::Herb {
                    let Some((mesh, mat, s)) = herbs.pick(plant.variant, plant.height) else { continue };
                    let t = Transform::from_translation(plant.pos).with_rotation(Quat::from_rotation_y(plant.yaw)).with_scale(Vec3::splat(s));
                    let mut h = commands.spawn((Mesh3d(mesh), MeshMaterial3d(mat), t, herb_range(plant.height)));
                    // Чабрец и подорожник у самой земли: их тень не видна, а теней в зарослях тысячи.
                    if plant.height < 0.35 {
                        h.insert(NotShadowCaster);
                    }
                    stage.entities.push(h.id());
                    continue;
                }
                spawn_plant(commands, lib, plant, self.far_end, parts, &mut |p| stage.entities.push(p));
            }
            stage.done = end;
            if stage.entities.len() > made {
                commands.entity(e).add_children(&stage.entities[made..]);
            }
        }
        self.far.unsettled(self.plants.len()) || self.near.unsettled(self.plants.len())
    }
}

/// Дальность, до которой видна трава (низкие травы пропадают раньше, высокие девясил и
/// шиповник видны дальше); край растворяется дизерингом.
fn herb_range(height: f32) -> VisibilityRange {
    let d = (34.0 + height * 32.0).min(90.0);
    VisibilityRange { start_margin: 0.0..0.0, end_margin: d..d + 12.0, use_aabb: false }
}

fn herb_models(assets: &VegetationAssets, gltfs: &Assets<Gltf>, gltf_meshes: &Assets<GltfMesh>, foliage: &mut Assets<FoliageMaterial>, wind: &mut WindMaterials) -> HerbModels {
    let gltf = gltfs.get(&assets.herbs);
    if gltf.is_none() {
        warn!("нет модели трав herbs.glb");
    }
    let meshes: Vec<[Option<Handle<Mesh>>; 2]> = HERBS
        .iter()
        .map(|(name, _)| {
            let m = |v: u32| gltf.and_then(|g| mesh_named(g, gltf_meshes, &format!("herb_{name}_{v}")));
            let pair = [m(0), m(1)];
            if pair[0].is_none() && gltf.is_some() {
                warn!("в herbs.glb нет травы {name}");
            }
            pair
        })
        .collect();
    let mats = HERBS
        .iter()
        .map(|(name, h)| {
            // Кусты (шалфей, полынь, чабрец, зверобой, мята, марена, шиповник) освещаются как
            // один объём: нормали от середины куста, низ и сердцевина темнее макушки. С одними
            // нормалями листьев куст сверху и издали лежал на земле плоской светлой «звездой».
            let bush = matches!(*name, "salvia" | "artemisia" | "thymus" | "hypericum" | "mentha" | "rubia" | "rosa");
            let mut mat = foliage_material(
                StandardMaterial {
                    // Цвет и затенение (тёмная серёдка куста, светлые кончики) уже в атласе и в цвете
                    // вершин. Чуть приглушено: травы стоят среди выгоревшей степной травы.
                    base_color: Color::srgb(0.86, 0.86, 0.82),
                    base_color_texture: assets.atlases.get("herb").cloned(),
                    alpha_mode: AlphaMode::Mask(0.45),
                    double_sided: !bush,
                    cull_mode: None,
                    perceptual_roughness: 0.85,
                    reflectance: 0.15,
                    diffuse_transmission: 0.15,
                    ..default()
                },
                WindKind::Grass,
            );
            if bush {
                mat.extension.wind.x = 0.65;
                mat.extension.wind.w = h * 0.45;
                // Объём мягкий: с полной силой основание куста уходило в почти чёрную тень и
                // издали заросль полыни стояла тёмными пятнами. Рассеянного света внутри куста
                // чуть больше — листья просвечивают.
                mat.extension.shade.x = 0.45;
                mat.extension.dir.w = 0.25;
            }
            let mat = foliage.add(mat);
            wind.0.push((mat.clone(), WindKind::Grass));
            mat
        })
        .collect();
    HerbModels { meshes, mats }
}

/// Наряжает сущности с [`PlantSlot`] сетками растений.
fn dress_plant_slots(mut commands: Commands, plants: Option<Res<PlantMeshes>>, slots: Query<(Entity, &PlantSlot), Without<Dressed>>) {
    let Some(plants) = plants else { return };
    for (e, slot) in &slots {
        commands.entity(e).insert(Dressed);
        if slot.kind == PlantKind::Herb {
            let Some((mesh, mat, s)) = plants.herbs.pick(slot.variant, slot.height) else { continue };
            commands.entity(e).with_child((Mesh3d(mesh), MeshMaterial3d(mat), Transform::from_scale(Vec3::splat(s)), herb_range(slot.height)));
            continue;
        }
        let Some(list) = plants.trees.get(&slot.kind).filter(|l| !l.is_empty()) else { continue };
        let ((bark, leaf), bark_mat, leaf_mat, h) = &list[slot.variant as usize % list.len()];
        let t = Transform::from_scale(Vec3::splat(slot.height / h));
        let range = herb_range(slot.height);
        commands.entity(e).with_children(|c| {
            c.spawn((Mesh3d(bark.clone()), MeshMaterial3d(bark_mat.clone()), t, range.clone()));
            c.spawn((Mesh3d(leaf.clone()), MeshMaterial3d(leaf_mat.clone()), t, range));
        });
    }
}

/// Модели растений, готовые к расстановке.
#[derive(Resource)]
pub struct PlantModels {
    models: HashMap<PlantKind, Vec<TreeModel>>,
    rocks: Vec<RockModel>,
    fruit_mats: VineFruitMaterials,
}

/// Какие ступени дерева ставить: ближние (LOD0, LOD1, грозди) или дальнюю (импостер). Камни — целиком в
/// дальней.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum PlantParts {
    Near,
    Far,
}

/// Ставит ступень одного растения. `far_end` — докуда рисовать импостер (по умолчанию — по росту растения);
/// `out` получает каждую созданную сущность.
fn spawn_plant(commands: &mut Commands, lib: &PlantModels, plant: &Plant, far_end: Option<f32>, parts: PlantParts, out: &mut dyn FnMut(Entity)) {
    if plant.kind == PlantKind::Rock {
        if parts == PlantParts::Near {
            return;
        }
        let Some(r) = lib.rocks.get(plant.variant as usize % lib.rocks.len().max(1)) else { return };
        let s = plant.height / r.size;
        let t = Transform::from_translation(plant.pos).with_rotation(Quat::from_rotation_y(plant.yaw)).with_scale(Vec3::new(s, s * 0.8, s));
        let far = (120.0 + plant.height * 150.0).min(500.0);
        let under = plant.pos.y + plant.height * 0.3 < crate::level::WATER_Y - 0.3;
        if under {
            // Под водой ближний LOD нужен только вплотную; с обрыва камни видны сквозь мелководье.
            out(commands.spawn((Mesh3d(r.lod0.clone()), MeshMaterial3d(r.sea_mat.clone()), t, VisibilityRange { start_margin: 0.0..0.0, end_margin: 22.0..28.0, use_aabb: false })).id());
            out(commands.spawn((Mesh3d(r.lod1.clone()), MeshMaterial3d(r.sea_mat.clone()), t, VisibilityRange { start_margin: 22.0..28.0, end_margin: 150.0..170.0, use_aabb: false })).id());
            return;
        }
        out(commands.spawn((Mesh3d(r.lod0.clone()), MeshMaterial3d(r.mat.clone()), t, VisibilityRange { start_margin: 0.0..0.0, end_margin: 40.0..50.0, use_aabb: false })).id());
        out(commands.spawn((Mesh3d(r.lod1.clone()), MeshMaterial3d(r.mat.clone()), t, VisibilityRange { start_margin: 40.0..50.0, end_margin: far..far + 20.0, use_aabb: false })).id());
        return;
    }
    let Some(list) = lib.models.get(&plant.kind).filter(|l| !l.is_empty()) else { return };
    let m = if plant.kind == PlantKind::Vine {
        // Беседочная лоза — только своя модель (у крайнего столба короткая сторона должна
        // прийтись на конец жердей); кустов на колу три, их выбирают по кругу.
        if plant.variant & VINE_ARBOR != 0 {
            let Some(m) = list.iter().find(|m| m.arbor == Some(plant.variant & 3)) else { return };
            m
        } else {
            let staked = list.iter().filter(|m| m.arbor.is_none());
            let Some(m) = staked.clone().nth((plant.variant & 3) as usize % staked.count().max(1)) else { return };
            m
        }
    } else {
        &list[plant.variant as usize % list.len()]
    };
    // У лозы `height` — масштаб модели: подвязка побегов должна прийтись на верх кола.
    let (s, height) = if plant.kind == PlantKind::Vine { (plant.height, plant.height * m.height) } else { (plant.height / m.height, plant.height) };
    // Высокая ель стройнее низкой: растёт вверх, а не вширь.
    let slim = if plant.kind == PlantKind::Fir { 1.0 - 0.25 * ((plant.height - 10.0) / 14.0).clamp(0.0, 1.0) } else { 1.0 };
    let t = Transform::from_translation(plant.pos).with_rotation(Quat::from_rotation_y(plant.yaw)).with_scale(Vec3::new(s * slim, s, s * slim));
    // Дальности LOD растут с размером растения: кусты переходят на импостор раньше деревьев.
    let k = (height / 8.0).clamp(0.35, 1.5);
    let (d0, d1, d2) = (40.0 * k, 120.0 * k, far_end.unwrap_or(900.0 * k.min(1.0)));
    let near = VisibilityRange { start_margin: 0.0..0.0, end_margin: d0..d0 + 8.0, use_aabb: false };
    let mid = VisibilityRange { start_margin: d0..d0 + 8.0, end_margin: d1..d1 + 15.0, use_aabb: false };
    let far = VisibilityRange { start_margin: d1..d1 + 15.0, end_margin: d2..d2 + 30.0, use_aabb: false };
    if parts == PlantParts::Far {
        spawn_plant_far(commands, m, t, far, out);
        return;
    }
    out(commands.spawn((Mesh3d(m.lod0.0.clone()), MeshMaterial3d(m.bark.clone()), t, near.clone())).id());
    out(commands.spawn((Mesh3d(m.lod0.1.clone()), MeshMaterial3d(m.leaf.clone()), t, near)).id());
    out(commands.spawn((Mesh3d(m.lod1.0.clone()), MeshMaterial3d(m.bark.clone()), t, mid.clone())).id());
    let mut leaf = commands.spawn((Mesh3d(m.lod1.1.clone()), MeshMaterial3d(m.leaf.clone()), t, mid));
    if m.kind == PlantKind::Shrub {
        leaf.insert(NotShadowCaster);
    }
    out(leaf.id());
    if let Some((f0, f1)) = &m.fruit {
        let v = plant.variant;
        let tag = VineFruit { white: v & 4 != 0, rank: (v >> 8) as u8, k: (v >> 16) as u8, n: (v >> 24) as u8 };
        let mat = if tag.white { lib.fruit_mats.white.clone() } else { lib.fruit_mats.red.clone() };
        // Дальние грозди — без тени: мелочь, а теней от тысячи лоз много.
        let fruit_far = VisibilityRange { start_margin: d0..d0 + 8.0, end_margin: d1..d1 + 15.0, use_aabb: false };
        out(commands.spawn((Mesh3d(f0.clone()), MeshMaterial3d(mat.clone()), t, near_fruit(d0), tag)).id());
        out(commands.spawn((Mesh3d(f1.clone()), MeshMaterial3d(mat), t, fruit_far, NotShadowCaster, tag)).id());
    }
}

/// Дальняя ступень дерева: импостер (у кустов — облегчённая листва).
fn spawn_plant_far(commands: &mut Commands, m: &TreeModel, t: Transform, far: VisibilityRange, out: &mut dyn FnMut(Entity)) {
    match &m.imp {
        // Кусты и лозы часто видны сверху (с холма, со стены), а импостер — плоский крест и сверху
        // превращается в тёмную кляксу. Вдали у куста остаётся облегчённая листва (~450 треугольников).
        Some(imp) if m.kind != PlantKind::Shrub => {
            out(commands.spawn((Mesh3d(imp.clone()), MeshMaterial3d(m.imp_mat.clone()), t, far, NotShadowCaster)).id());
        }
        _ => {
            out(commands.spawn((Mesh3d(m.lod1.1.clone()), MeshMaterial3d(m.leaf.clone()), t, far, NotShadowCaster)).id());
        }
    }
}

/// Сила и направление ветра в материалах листвы — только когда погода заметно изменилась
/// (или появились новые материалы). Время кадра шейдер берёт сам из `globals`: правка
/// материала заставляет Bevy заново готовить к отрисовке все меши с ним (~12 тыс.), и
/// раньше это случалось каждый кадр.
fn update_wind(clock: Option<Res<crate::world_clock::WorldClock>>, wind: Option<Res<WindMaterials>>, mut mats: ResMut<Assets<FoliageMaterial>>, mut shown: Local<Option<(f32, Vec2)>>) {
    let Some(wind) = wind else { return };
    // Сила и направление ветра — по погоде (в тихую погоду листва едва шевелится,
    // в ненастье деревья гнёт и треплет).
    let w = clock.map(|c| crate::world_clock::weather_at(crate::graphics::frozen_time().unwrap_or(c.game)).wind).unwrap_or(Vec2::new(3.0, 1.7));
    let speed = w.length();
    let gain = (0.35 + 0.16 * speed).clamp(0.3, 2.2);
    let dir = if speed > 0.1 { w / speed } else { Vec2::new(0.87, 0.49) };
    // Пороги грубые нарочно: ветер плавно меняется за игровые часы, а скачок силы на 5 % или
    // направления на ~4° глазу не виден — зато правка материалов случается раз в десятки секунд.
    let same = shown.is_some_and(|(g, d)| (g - gain).abs() < 0.05 && d.distance(dir) < 0.08);
    if same && !wind.is_changed() {
        return;
    }
    *shown = Some((gain, dir));
    for (h, kind) in &wind.0 {
        if let Some(mut m) = mats.get_mut(h) {
            m.extension.wind.y = wind_of(*kind).0 * gain;
            m.extension.dir.x = dir.x;
            m.extension.dir.y = dir.y;
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Трава

/// Сторона участка травы, м.
const GRASS_CHUNK: f32 = 16.0;
/// До какого расстояния от камеры растёт трава и докуда она густая.
const GRASS: Area = Area { side: GRASS_CHUNK, radius: 72.0, dense: 30.0, at_once: 3.0 };

#[derive(Resource, Default)]
struct Grass {
    patches: Patches<Mesh>,
    material: Option<Handle<FoliageMaterial>>,
}

fn grass_density() -> f32 {
    static D: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *D.get_or_init(|| std::env::var("MRPG_GRASS").ok().and_then(|v| v.parse().ok()).unwrap_or(1.0f32).clamp(0.0, 3.0))
}

#[allow(clippy::too_many_arguments)]
fn update_grass(
    mut commands: Commands,
    time: Res<Time>,
    mut grass: ResMut<Grass>,
    cameras: Query<(&GlobalTransform, &Camera), With<Camera3d>>,
    colliders: Option<Res<crate::collision::LevelColliders>>,
    assets: Option<Res<VegetationAssets>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut foliage: ResMut<Assets<FoliageMaterial>>,
    mut wind: Option<ResMut<WindMaterials>>,
) {
    if grass_density() <= 0.0 || crate::level::active() != crate::level::LevelKind::Chersonesus {
        return;
    }
    // Трава растёт вокруг той камеры, что сейчас рисует (для снимков это камера `MRPG_CAM`).
    let cam = cameras.iter().find(|(_, c)| c.is_active).or_else(|| cameras.iter().next()).map(|(t, _)| t);
    let (Some(cam), Some(colliders), Some(assets)) = (cam, colliders, assets) else { return };
    let Some(wind) = wind.as_mut() else { return };
    let Grass { patches, material } = &mut *grass;
    let material = material.get_or_insert_with(|| {
        let h = foliage.add(foliage_material(
            StandardMaterial {
                base_color: Color::WHITE,
                base_color_texture: assets.atlases.get("grass").cloned(),
                alpha_mode: AlphaMode::Mask(0.42),
                // Обе стороны карточки светятся одинаково (нормаль вверх): без `double_sided`
                // Bevy не переворачивает нормаль у изнанки, и половина пучков не чернеет.
                double_sided: false,
                cull_mode: None,
                perceptual_roughness: 0.95,
                reflectance: 0.08,
                diffuse_transmission: 0.25,
                ..default()
            },
            WindKind::Grass,
        ));
        // Пучки в тени стены или дерева были чёрными: рассеянного света неба им, как и
        // листве, добавляем (трава просвечивает).
        if let Some(mut m) = foliage.get_mut(&h) {
            m.extension.dir.w = 1.6;
        }
        wind.0.push((h.clone(), WindKind::Grass));
        h
    });
    let level = colliders.clone();
    let build = move |k, dense| grass_chunk(k, dense, &level);
    patches.follow_meshes(&mut commands, &mut meshes, material, &GRASS, Some(cam.translation().xz()), time.delta_secs(), build);
}

fn hash2(x: i32, z: i32, s: u32) -> f32 {
    // Перемешиваем как следует: при слабом хеше пучки травы ложились рядами.
    let mut h = (x as u32).wrapping_mul(374761393).rotate_left(13) ^ (z as u32).wrapping_mul(668265263) ^ s.wrapping_mul(2246822519).rotate_left(7);
    h = (h ^ (h >> 16)).wrapping_mul(0x85eb_ca6b);
    h = (h ^ (h >> 13)).wrapping_mul(0xc2b2_ae35);
    h ^= h >> 16;
    (h & 0xFFFFFF) as f32 / 16777216.0
}

/// Можно ли тут расти траве: за стенами, не на дороге, не в воде, не под постройкой.
pub fn grass_allowed(x: f32, z: f32, y: f32, colliders: &crate::collision::LevelColliders) -> bool {
    if crate::level::inside_city(x, z) || crate::level::city_wall_distance(x, z) < 4.0 {
        return false;
    }
    // На дорогах травы нет, кроме островков и гривы между колеями — их задаёт та же карта дорог,
    // по которой шейдер земли рисует дорогу.
    if y < crate::level::WATER_Y + 0.7 || crate::level::roads::road_edge_distance(x, z) < 0.15 || crate::level::bare_ground(x, z) {
        return false;
    }
    // В вырезе рельефа (рудник, шурф, землянка) своя земля может лежать ниже карты высот:
    // трава растёт, только если прямо под ней твердь, иначе висела бы в воздухе (в землянке).
    if colliders.in_ground_hole(x, z) && !colliders.point_solid(Vec3::new(x, y - 0.08, z)) {
        return false;
    }
    if colliders.point_solid(Vec3::new(x, y + 0.06, z)) || colliders.point_solid(Vec3::new(x, y + 0.6, z)) {
        return false;
    }
    // Под крышей (изба, шалаш, навес) трава не растёт: над точкой в 1–5 м — кровля или перекрытие.
    !colliders.box_over(x, z, y + 1.0, y + 5.0)
}

/// Очертания пучков в атласе травы: ряды карточки снизу вверх — высота и границы по ширине, в долях
/// клетки атласа. Раньше карточкой была вся клетка, а в углах и над низкой дерниной травинок нет:
/// видеокарта перебирала эти точки впустую — у дернины почти половину. Что ни одна травинка не
/// обрезана (и на мелких мипах тоже), проверяет `grass_cards_keep_every_blade`.
const GRASS_OUTLINE: [[(f32, f32, f32); 3]; 4] = [
    [(0.0, 0.0, 1.0), (0.5, 0.0, 1.0), (0.928, 0.0, 0.951)],
    [(0.0, 0.059, 0.652), (0.5, 0.195, 1.0), (0.956, 0.427, 1.0)],
    [(0.0, 0.12, 0.949), (0.5, 0.07, 0.965), (0.927, 0.488, 0.557)],
    [(0.0, 0.0, 1.0), (0.5, 0.0, 1.0), (0.586, 0.232, 0.951)],
];

/// Меш травы на участке: скрещённые карточки с пучками из атласа (луговой пучок, ковыль,
/// разнотравье, низкая дернина — tools/vegetation/build_grass_atlas.py). На одной карточке
/// десятки тонких травин, поэтому ковёр густой и мелкий, а треугольников на порядок меньше,
/// чем когда каждая травина была своей полоской.
fn grass_chunk(k: (i32, i32), dense: bool, colliders: &crate::collision::LevelColliders) -> Option<Mesh> {
    let density = grass_density();
    let step = if dense { 0.4 } else { 0.85 } / density.sqrt().max(0.2);
    let x0 = k.0 as f32 * GRASS_CHUNK;
    let z0 = k.1 as f32 * GRASS_CHUNK;
    let n = (GRASS_CHUNK / step).ceil() as i32;
    let mut pos: Vec<[f32; 3]> = Vec::new();
    let mut nrm: Vec<[f32; 3]> = Vec::new();
    let mut col: Vec<[f32; 4]> = Vec::new();
    let mut uv0: Vec<[f32; 2]> = Vec::new();
    let mut uv1: Vec<[f32; 2]> = Vec::new();
    let mut idx: Vec<u32> = Vec::new();
    // Оттенки (множители к цвету атласа): сочная зелень у воды, оливковый типчак, соломенный
    // ковыль на сухих местах, сизая полынь.
    let green = Vec3::new(0.56, 0.69, 0.5);
    let olive = Vec3::new(0.62, 0.66, 0.46);
    let straw = Vec3::new(0.9, 0.84, 0.5);
    let sage = Vec3::new(0.56, 0.65, 0.6);
    // Заросли трав рядом с участком (середина, радиус + 0.5 м).
    let chunk_mid = Vec2::new(x0 + GRASS_CHUNK * 0.5, z0 + GRASS_CHUNK * 0.5);
    // Третье число — рост дернины: в коврах чабреца и подорожника она ниже самих трав.
    let herbs: Vec<(Vec2, f32, f32)> = crate::level::herb_patches()
        .iter()
        .map(|h| (Vec2::new(h.pos.x, h.pos.z), h.radius + 0.5, match h.herb { "plantago" => 0.4, "thymus" => 0.55, _ => 1.0 }))
        .filter(|(c, r, _)| c.distance(chunk_mid) < r * 1.8 + GRASS_CHUNK)
        .collect();
    for iz in 0..n {
        for ix in 0..n {
            let gx = (x0 / step) as i32 + ix;
            let gz = (z0 / step) as i32 + iz;
            let x = x0 + (ix as f32 + hash2(gx, gz, 1)) * step;
            let z = z0 + (iz as f32 + hash2(gx, gz, 2)) * step;
            // Пятна: где-то густо, где-то проплешины с камнями.
            let patch = crate::level::fbm(x * 0.045, z * 0.045, 91);
            let keep = ((patch - 0.14) * 5.0).clamp(0.0, 1.0);
            if hash2(gx, gz, 3) > keep {
                continue;
            }
            let y = crate::level::ground_y(x, z);
            // Слишком круто — голый склон.
            let (sx, sz) = (crate::level::ground_y(x + 1.0, z) - y, crate::level::ground_y(x, z + 1.0) - y);
            let slope = sx.abs().max(sz.abs());
            // На откосе трава редеет постепенно: отдельные пучки держатся и на осыпи.
            // В горах выше границы леса луг редеет, а к снегу сходит на нет.
            let line = crate::level::mountains::treeline(Vec2::new(x, z));
            let alpine = ((y - line - 150.0) / 400.0).clamp(0.0, 1.0);
            if hash2(gx, gz, 13) < alpine {
                continue;
            }
            if slope > 0.8 + 0.75 * hash2(gx, gz, 11) * hash2(gx, gz, 12) || !grass_allowed(x, z, y, colliders) {
                continue;
            }
            let mix = crate::level::fbm(x * 0.02 + 3.0, z * 0.02, 17);
            let dry = ((0.42 - mix) * 4.0).clamp(0.0, 1.0);
            let wet = (-(y - crate::level::WATER_Y - 2.0) * 0.3).clamp(0.0, 1.0);
            let lush = ((mix - 0.5) * 4.0).clamp(0.0, 1.0).max(wet);
            let tint = olive.lerp(green, lush).lerp(straw, dry * 0.7).lerp(sage, ((crate::level::fbm(x * 0.07, z * 0.07, 23) - 0.62) * 6.0).clamp(0.0, 0.6));
            // Какой пучок: под ногами больше всего низкой дернины, над ней — луговые пучки,
            // на сухих местах ковыль, изредка разнотравье с цветами.
            let roll = hash2(gx, gz, 4);
            // На гриве между колеями, на островках у края и на обочине трава примята и выбита
            // (по ней ходят и ездят): только низкая дернина, высокая — дальше от дороги.
            let road_e = crate::level::roads::road_edge_distance(x, z);
            // В зарослях лекарственных трав верх держат сами травы: высокие злаки их заслоняли,
            // и шалфей с мальвой терялись в степи. Под ними — низкая дернина, местами голо.
            // К краю зарослей злаки возвращаются постепенно: с резкой границей заросль
            // выглядела выкошенным кругом посреди степи.
            let (herb_d, turf) = herbs.iter().map(|(c, r, k)| (c.distance(Vec2::new(x, z)) / r, *k)).fold((f32::MAX, 1.0), |a, b| if b.0 < a.0 { b } else { a });
            let in_herbs = herb_d < 1.0;
            let edge = ((herb_d - 0.6) / 0.4).clamp(0.0, 1.0);
            if in_herbs && hash2(gx, gz, 13) < 0.15 * (1.0 - edge) {
                continue;
            }
            let (cell, w, h, quads) = if in_herbs && hash2(gx, gz, 14) >= edge * edge {
                (3, 0.6 + hash2(gx, gz, 6) * 0.4, (0.14 + hash2(gx, gz, 7) * 0.12) * (turf + (1.5 - turf) * edge), if dense { 3 } else { 2 })
            } else if road_e < 1.3 {
                let t = ((road_e - 0.15) / 1.15).clamp(0.0, 1.0);
                (3, 0.55 + hash2(gx, gz, 6) * 0.35, (0.1 + hash2(gx, gz, 7) * 0.08) * (1.0 + 0.8 * t), 2)
            } else if roll < 0.05 + 0.05 * lush {
                (2usize, 0.55 + hash2(gx, gz, 6) * 0.3, 0.5 + hash2(gx, gz, 7) * 0.35, 2)
            } else if roll < 0.12 + 0.3 * dry {
                (1, 0.6 + hash2(gx, gz, 6) * 0.4, 0.5 + hash2(gx, gz, 7) * 0.4, 2)
            } else if roll < 0.5 + 0.1 * lush || keep < 0.7 || slope > 0.6 {
                // На проплешинах и откосах — только стоячие пучки: низкая дернина поодиночке
                // лежит «звёздами».
                (0, 0.55 + hash2(gx, gz, 6) * 0.4, (0.34 + hash2(gx, gz, 7) * 0.36) * (0.8 + 0.4 * keep), 2)
            } else {
                (3, 0.7 + hash2(gx, gz, 6) * 0.45, (0.2 + hash2(gx, gz, 7) * 0.16) * (0.85 + 0.3 * keep), if dense { 3 } else { 2 })
            };
            // В зарослях трав и вокруг них (до 1,8 радиуса, плавно) дернина — короткие стоячие
            // пучки: лежачие ленты низкой дернины рядом с травами читались рассыпанными прямыми
            // соломинками, особенно сверху.
            let tuft = herb_d < 1.0 || hash2(gx, gz, 15) < ((1.8 - herb_d) / 0.8).clamp(0.0, 1.0);
            let (cell, w, h, quads) = if tuft && cell == 3 { (0, 0.28 + hash2(gx, gz, 16) * 0.17, h.max(0.13) * 1.05, 3) } else { (cell, w, h, quads) };
            // Вдали пучков меньше — они крупнее, чтобы ковёр не редел.
            let (w, h) = if dense { (w, h) } else { (w * 1.7, h * 1.2) };
            let (cu, cv) = ((cell % 2) as f32 * 0.5, (cell / 2) as f32 * 0.5);
            let phase = hash2(gx, gz, 5);
            let yaw0 = hash2(gx, gz, 8) * std::f32::consts::TAU;
            let shade = 0.82 + hash2(gx, gz, 9) * 0.36;
                    // Общий тон: приглушённая зелень, без желтизны.
            let c = tint * shade * Vec3::new(0.45, 0.37, 0.67);
            for q in 0..quads {
                let a = yaw0 + q as f32 * std::f32::consts::PI / quads as f32 + (hash2(gx + q, gz - q, 10) - 0.5) * 0.5;
                let dir = Vec3::new(a.cos(), 0.0, a.sin());
                // Карточка слегка завалена назад: сверху ковёр не превращается в палочки.
                // Низкая дернина и дальние пучки завалены сильнее: сверху (со стены, с холма)
                // они закрывают землю, а не торчат «палочками».
                let lean = if cell == 3 { 2.6 } else if dense { 0.5 } else { 1.3 };
                let back = Vec3::new(-a.sin(), 0.0, a.cos()) * (hash2(gx - q, gz + q, 11) - 0.5) * lean * h;
                let flip = hash2(gx + 3 * q, gz, 12) < 0.5;
                // Полосы низкой дернины не сходятся в одной точке: сверху пучок выглядел
                // «звездой» из скрещённых лент, а так они лежат вразброс, как кочки.
                let off = if cell == 3 { Vec3::new(-a.sin(), 0.0, a.cos()) * (hash2(gx + 5 * q, gz - 2 * q, 13) - 0.5) * 0.7 } else { Vec3::ZERO };
                // Полоса карточки: три ряда по две вершины, изогнутая назад.
                let strip: [[Vec3; 2]; 3] = std::array::from_fn(|row| {
                    let t = row as f32 * 0.5;
                    [-0.5f32, 0.5].map(|side| {
                        let px = x + off.x + dir.x * side * w + back.x * t * t;
                        let pz = z + off.z + dir.z * side * w + back.z * t * t;
                        // Низ карточки идёт по нарисованной земле, по её треугольникам: посаженный
                        // по гладкой высоте или по наклону в центре пучок на крутом и неровном
                        // тонул краем в ребре треугольника, и земля срезала его прямой линией.
                        let gy = crate::level::mesh_y(px, pz);
                        // Комель пучка на картинке тёмный и плотный: на светлой земле (склон, осыпь,
                        // проплешина) он лежал тёмной полосой с прямым нижним краем — «ямкой» под
                        // каждым пучком. Самый низ прячем в землю, остальной комель высветляем.
                        let root = if cell == 3 { 0.16 } else { 0.11 };
                        Vec3::new(px, gy - 0.04 + h * (t - root * (1.0 - t)), pz)
                    })
                });
                // Высветление и гибкость ряда полосы.
                let lift = |row: usize| 1.0 + (if cell == 3 { 0.75 } else { 0.5 }) * (1.0 - row as f32 * 0.5).powi(2);
                let flex = |row: usize| (row as f32 * 0.5).powf(1.5) * (h / 0.5).min(1.5);
                let start = pos.len() as u32;
                // Сама карточка — вырезка из полосы по очертанию пучка: травинки на тех же местах.
                for (t, left, right) in GRASS_OUTLINE[cell] {
                    let row = usize::from(t >= 0.5);
                    let k = t * 2.0 - row as f32;
                    let lift = lift(row) + (lift(row + 1) - lift(row)) * k;
                    // Ветер гнёт траву по квадрату гибкости: по нему и смешиваем.
                    let flex = (flex(row).powi(2) * (1.0 - k) + flex(row + 1).powi(2) * k).sqrt();
                    for uu in if flip { [right, left] } else { [left, right] } {
                        let side = if flip { 1.0 - uu } else { uu };
                        let at = |row: usize| strip[row][0].lerp(strip[row][1], side);
                        pos.push(at(row).lerp(at(row + 1), k).to_array());
                        // Нормаль вверх — трава освещается мягко, как ковёр, а не как забор.
                        let nn = (Vec3::Y + Vec3::new(-a.sin(), 0.0, a.cos()) * 0.2).normalize();
                        nrm.push(nn.to_array());
                        col.push([c.x * lift, c.y * lift, c.z * lift, 1.0]);
                        uv0.push([cu + 0.006 + uu * 0.488, cv + 0.497 - t * 0.49]);
                        uv1.push([flex, phase]);
                    }
                }
                for row in 0..2 {
                    let i = start + row * 2;
                    idx.extend_from_slice(&[i, i + 1, i + 3, i, i + 3, i + 2]);
                }
            }
        }
    }
    if idx.is_empty() {
        return None;
    }
    Some(
        Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD)
            .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, pos)
            .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, nrm)
            .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, col)
            .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uv0)
            .with_inserted_attribute(Mesh::ATTRIBUTE_UV_1, uv1)
            .with_inserted_indices(Indices::U32(idx)),
    )
}

#[cfg(test)]
mod tests {
    /// Координаты мест и горнов для снимков: `cargo test print_places -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn print_places() {
        for p in crate::level::places() {
            println!("place {} {:?}", p.id, p.pos);
        }
        for f in &crate::level::layout().forges {
            println!("forge {} fire {:?} anvil {:?}", f.name, f.fire, f.anvil);
        }
    }

    use super::*;

    /// Камера подходит к роще и уходит от неё: что должно быть видно — создано целиком, а понемногу растения
    /// появляются и пропадают, только пока их не видно.
    #[test]
    fn plants_come_and_go_in_portions_out_of_sight() {
        let tree = TreeModel {
            kind: PlantKind::Fir,
            height: 8.0,
            lod0: default(),
            lod1: default(),
            imp: Some(default()),
            fruit: None,
            arbor: None,
            bark: default(),
            leaf: default(),
            imp_mat: default(),
        };
        let fruit_mats = VineFruitMaterials { unripe: default(), red: default(), white: default() };
        let herbs = HerbModels { meshes: vec![[Some(default()), None]; HERBS.len()], mats: vec![default(); HERBS.len()] };
        let plants: Vec<Plant> = (0..600)
            .map(|i| Plant { kind: if i % 3 == 0 { PlantKind::Herb } else { PlantKind::Fir }, pos: Vec3::ZERO, height: 8.0, yaw: 0.0, variant: 0 })
            .collect();
        let (reach, near_reach) = (plant_reach(&plants[1]), plant_near_reach(&plants[1]));
        let mut app = App::new();
        app.insert_resource(PlantModels { models: HashMap::from([(PlantKind::Fir, vec![tree])]), rocks: Vec::new(), fruit_mats });
        app.insert_resource(PlantMeshes { herbs, trees: HashMap::new() }).init_resource::<Time>().add_systems(Update, stream_plant_cells);
        app.world_mut().spawn(plant_cell(plants, reach, None));
        let eye = app.world_mut().spawn((Camera3d::default(), Camera::default(), GlobalTransform::default())).id();
        // Издали у дерева одна сущность, вблизи — ещё четыре; трав 200, деревьев 400.
        let (far, near) = (600, 1600);
        let mut frame = |x: f32| {
            app.world_mut().entity_mut(eye).insert(GlobalTransform::from_xyz(x, 0.0, 0.0));
            app.world_mut().resource_mut::<Time>().advance_by(std::time::Duration::from_millis(20));
            app.update();
            app.world_mut().query::<&Mesh3d>().iter(app.world()).count()
        };
        let mut was = frame(reach + 100.0);
        assert_eq!(was, 0);
        // Верхом, 12 м/с.
        let steps = ((reach + 100.0) / 0.24) as i32;
        for step in (0..=steps).chain((0..=steps).rev()) {
            let x = reach + 100.0 - 0.24 * step as f32;
            let n = frame(x);
            assert!(n.abs_diff(was) <= PLANTS_PER_FRAME * 4, "на {x} м за кадр {was} -> {n}");
            assert!(x > near_reach || n == far + near, "на {x} м создано {n}");
            assert!(x > reach || n >= far, "на {x} м создано {n}");
            was = n;
        }
        assert_eq!(was, 0);
        // Телепорт к самой роще: всё сразу.
        assert_eq!((0..20).map(|_| frame(5.0)).max(), Some(far + near));
        assert!((0..13).map(|_| frame(5.0)).all(|n| n == far + near));
    }

    /// Все модели и текстуры растительности на месте.
    #[test]
    fn vegetation_assets_exist() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets");
        for &(kind, name, n) in TREES {
            for v in 0..n {
                assert!(root.join(format!("models/vegetation/{name}_{v}.glb")).exists(), "нет {name}_{v}.glb");
                // У лозы импостора нет (вдали — облегчённая листва).
                if kind != PlantKind::Vine {
                    assert!(root.join(format!("textures/vegetation/{name}_{v}_imp.png")).exists(), "нет импостора {name}_{v}");
                }
            }
        }
        for r in ROCKS {
            assert!(root.join(format!("models/rocks/{r}.glb")).exists(), "нет камня {r}");
        }
        for a in ATLASES {
            assert!(root.join(format!("textures/vegetation/{a}_atlas.png")).exists());
        }
        assert!(root.join("models/vegetation/herbs.glb").exists(), "нет herbs.glb");
    }

    /// Карточки травы обрезаны по очертаниям пучков ([`GRASS_OUTLINE`]) — и ни одна травинка не
    /// задета: точка карточки, где выборка из атласа может быть непрозрачной (на любом мипе, который
    /// бывает на экране), лежит внутри очертания.
    #[test]
    fn grass_cards_keep_every_blade() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/textures/vegetation/grass_atlas.png");
        let img = Image::from_buffer(&std::fs::read(path).unwrap(), ImageType::Extension("png"), CompressedImageFormats::NONE, true, ImageSampler::Default, RenderAssetUsages::all()).unwrap();
        let mut img = img.convert(bevy::render::render_resource::TextureFormat::Rgba8UnormSrgb).unwrap();
        crate::textures::generate_mips(&mut img, false);
        keep_alpha_coverage(&mut img, 0.45);
        let data = img.data.unwrap();
        let (mut n, mut at) = (img.texture_descriptor.size.width as usize, 0);
        // На мипах мельче восьми точек на пучок карточка меньше точки экрана.
        while n >= 16 {
            for (i, px) in data[at..at + n * n * 4].chunks_exact(4).enumerate() {
                if px[3] as f32 / 255.0 <= 0.42 {
                    continue;
                }
                let (x, y) = (i % n, i / n);
                let cell = x * 2 / n + y * 2 / n * 2;
                let (cu, cv) = ((cell % 2) as f32 * 0.5, (cell / 2) as f32 * 0.5);
                // Непрозрачная точка картинки видна в выборках не дальше одной точки от неё.
                for (dx, dy) in [(-0.5, -0.5), (1.5, -0.5), (-0.5, 1.5), (1.5, 1.5)] {
                    let u = (((x as f32 + dx) / n as f32 - cu - 0.006) / 0.488).clamp(0.0, 1.0);
                    let t = ((cv + 0.497 - (y as f32 + dy) / n as f32) / 0.49).clamp(0.0, 1.0);
                    let rows = &GRASS_OUTLINE[cell];
                    assert!(t <= rows[2].0 + 2e-3, "пучок {cell}, {n} точек: травинка на высоте {t} срезана");
                    let ((t0, l0, r0), (t1, l1, r1)) = if t < rows[1].0 { (rows[0], rows[1]) } else { (rows[1], rows[2]) };
                    let k = ((t - t0) / (t1 - t0)).min(1.0);
                    let (left, right) = (l0 + (l1 - l0) * k, r0 + (r1 - r0) * k);
                    assert!(left <= u + 2e-3 && u - 2e-3 <= right, "пучок {cell}, {n} точек: травинка в ({u}, {t}) вне {left}..{right}");
                }
            }
            at += n * n * 4;
            n /= 2;
        }
    }

    /// В herbs.glb есть сетки всех видов трав из [`HERBS`] (по два варианта).
    #[test]
    fn herbs_glb_has_every_species() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/models/vegetation/herbs.glb");
        let bytes = std::fs::read(path).unwrap();
        // JSON-часть GLB идёт сразу после 20-байтного заголовка.
        let len = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
        let json = std::str::from_utf8(&bytes[20..20 + len]).unwrap();
        for (name, _) in HERBS {
            for v in 0..2 {
                assert!(json.contains(&format!("\"herb_{name}_{v}\"")), "нет сетки herb_{name}_{v}");
            }
        }
    }

    /// Места для снимков трав: по одному кусту каждого вида (ближний к середине заросли).
    #[test]
    #[ignore]
    fn print_herb_spots() {
        let layout = crate::level::layout();
        for h in crate::level::herb_patches() {
            let best = layout.plants.iter().filter(|p| p.kind == PlantKind::Herb && Vec2::new(p.pos.x - h.pos.x, p.pos.z - h.pos.z).length() < h.radius + 0.5).min_by(|a, b| {
                let d = |p: &Plant| Vec2::new(p.pos.x - h.pos.x, p.pos.z - h.pos.z).length();
                d(a).total_cmp(&d(b))
            });
            if let Some(p) = best {
                let n = layout.plants.iter().filter(|p| p.kind == PlantKind::Herb && Vec2::new(p.pos.x - h.pos.x, p.pos.z - h.pos.z).length() < h.radius + 0.5).count();
                println!("{} {:.2},{:.2},{:.2} h={:.2} v={} n={n}", h.herb, p.pos.x, p.pos.y, p.pos.z, p.height, p.variant);
                if std::env::var("MRPG_HERB_DUMP").ok().as_deref() == Some(h.herb) {
                    for q in layout.plants.iter().filter(|p| p.kind == PlantKind::Herb && Vec2::new(p.pos.x - h.pos.x, p.pos.z - h.pos.z).length() < h.radius + 0.5) {
                        println!("  at {:.2} {:.2} h={:.2}", q.pos.x - h.pos.x, q.pos.z - h.pos.z, q.height);
                    }
                }
            }
        }
    }

    /// Деревья заменили прежние «шары» листвы: на уровне есть все виды.
    #[test]
    fn city_has_plants_of_every_kind() {
        let layout = crate::level::layout();
        for kind in [PlantKind::Pine, PlantKind::Oak, PlantKind::Juniper, PlantKind::Cypress, PlantKind::Fig, PlantKind::Shrub, PlantKind::Fir, PlantKind::Rock, PlantKind::Herb] {
            assert!(layout.plants.iter().any(|p| p.kind == kind), "нет растений {kind:?}");
        }
    }

    /// Берег бухты каменистый: у кромки воды лежат глыбы (на гладком склоне вода встречалась с
    /// землёй без единого камня).
    #[test]
    fn bay_shore_has_boulders_at_the_waterline() {
        use crate::level::{WATER_Y, ground_y};
        let layout = crate::level::layout();
        let n = layout.plants.iter().filter(|p| p.kind == PlantKind::Rock && (270.0..540.0).contains(&p.pos.x) && (140.0..480.0).contains(&p.pos.z) && (ground_y(p.pos.x, p.pos.z) - WATER_Y).abs() < 0.8).count();
        assert!(n >= 40, "глыб у воды в бухте: {n}");
    }
}

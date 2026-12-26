//! Живность Херсонеса ~510 г. — первый этап: птицы и морские звери.
//!
//! Кто здесь водился на самом деле (по костям из раскопок Херсонеса, Страбону и палеозоологии
//! Крыма) и где его встретить:
//! - средиземноморская чайка (хохотунья) — над бухтами и портом, сидит на берегу, на воде и
//!   на набережной, кружит над рыбозасолочными;
//! - большой баклан — на прибрежных камнях вдали от города, летает низко над водой;
//! - серая ворона — поля, клеры, некрополь, деревни; галка — стаи у городских стен и башен
//!   (гнездится в кладке);
//! - сизый голубь — агора, базилика, портовый рынок, хорреи (там зерно);
//! - деревенская ласточка — только с апреля по сентябрь, носится над улицами и лугами;
//! - белоголовый сип — парит над обрывами гор Дори днём, в ясную погоду;
//! - летучие мыши — в сумерках у грота, рудника и башен;
//! - афалина и белобочка — стаями в открытом море;
//! - тюлень-монах — редкий, лежит на камнях у мыса и уходит в воду, если подойти.
//!
//! Чего здесь нет (и не будет): фазана и кеклика (завезли в XIX–XX вв.), белки (1940-е),
//! муфлона (1913), рапаны (1940-е) — см. план в project-files/fauna/plan.md.
//!
//! Всё это видит только сам игрок, по сети ничего не ходит (как рыбы и дым): птицы живут в
//! «пузыре» вокруг камеры, а когда игрок уходит, перелетают к нему ближе. Модели —
//! `assets/models/fauna.glb` (собирает `tools/models/build_fauna.py`), у птицы две модели на
//! одном скелете: в полёте и сидя. Позы считает код ниже.
//!
//! В файле у птицы до девятнадцати деталей (туловище, клюв, куски крыльев, каждый палец) и
//! 4,3 тыс. треугольников, а птиц вокруг камеры больше сотни. Поэтому детали с одним материалом
//! складываются в один меш ([`by_material`]), а вдали видны упрощённые копии (`item_lod`).

use crate::level::WATER_Y;
use bevy::camera::primitives::Aabb;
use bevy::camera::visibility::{NoAutoAabb, VisibilityRange};
use bevy::gltf::{Gltf, GltfMaterial, GltfMesh, GltfNode, GltfSkin};
use bevy::light::NotShadowCaster;
use bevy::mesh::VertexAttributeValues;
use bevy::mesh::skinning::{SkinnedMesh, SkinnedMeshInverseBindposes};
use bevy::pbr::gltf::standard_material_from_gltf_material;
use bevy::prelude::*;
use std::collections::HashMap;
use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, PI, TAU};
use std::sync::Arc;

pub const MODEL_PATH: &str = "models/fauna.glb";

pub struct WildlifePlugin;

impl Plugin for WildlifePlugin {
    fn build(&self, app: &mut App) {
        if std::env::var("MRPG_FAUNA").is_ok_and(|v| v == "0") {
            return;
        }
        app.add_systems(Startup, load_models)
            .add_systems(Update, (finish_models, spawn_critters.run_if(resource_exists::<FaunaModels>).run_if(not(resource_exists::<Spawned>))))
            .add_systems(Update, (live_birds, live_sea, apply_poses).chain().run_if(resource_exists::<Spawned>))
            .add_systems(PostUpdate, debug_vis.run_if(|| std::env::var("MRPG_FAUNA_LOG").is_ok()));
    }
}

// ---------------------------------------------------------------------------------------------
// Виды

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Gull,
    Cormorant,
    Crow,
    Jackdaw,
    Pigeon,
    Swallow,
    Vulture,
    Bat,
    Bottlenose,
    Common,
    Seal,
}

impl Kind {
    pub const BIRDS: [Kind; 8] = [Kind::Gull, Kind::Cormorant, Kind::Crow, Kind::Jackdaw, Kind::Pigeon, Kind::Swallow, Kind::Vulture, Kind::Bat];
    pub const ALL: [Kind; 11] = [Kind::Gull, Kind::Cormorant, Kind::Crow, Kind::Jackdaw, Kind::Pigeon, Kind::Swallow, Kind::Vulture, Kind::Bat, Kind::Bottlenose, Kind::Common, Kind::Seal];

    pub fn key(self) -> &'static str {
        match self {
            Kind::Gull => "gull",
            Kind::Cormorant => "cormorant",
            Kind::Crow => "crow",
            Kind::Jackdaw => "jackdaw",
            Kind::Pigeon => "pigeon",
            Kind::Swallow => "swallow",
            Kind::Vulture => "vulture",
            Kind::Bat => "bat",
            Kind::Bottlenose => "bottlenose",
            Kind::Common => "common",
            Kind::Seal => "seal",
        }
    }

    pub fn is_bird(self) -> bool {
        Kind::BIRDS.contains(&self)
    }

    /// Летный нрав вида.
    fn flight(self) -> Flight {
        match self {
            // скорость, м/с; частота взмахов, Гц; доля планирования; разворот, рад/с; размах крыла
            Kind::Gull => Flight { speed: 9.0, flap_hz: 3.1, glide: 0.7, turn: 0.9, span: 1.42, flee: 9.0, sit_h: 0.17 },
            Kind::Cormorant => Flight { speed: 13.0, flap_hz: 4.4, glide: 0.1, turn: 0.7, span: 1.42, flee: 22.0, sit_h: 0.16 },
            Kind::Crow => Flight { speed: 9.0, flap_hz: 3.8, glide: 0.25, turn: 1.3, span: 0.98, flee: 14.0, sit_h: 0.15 },
            Kind::Jackdaw => Flight { speed: 10.0, flap_hz: 5.0, glide: 0.25, turn: 1.8, span: 0.70, flee: 10.0, sit_h: 0.115 },
            Kind::Pigeon => Flight { speed: 12.0, flap_hz: 6.5, glide: 0.2, turn: 1.6, span: 0.66, flee: 4.5, sit_h: 0.085 },
            Kind::Swallow => Flight { speed: 11.0, flap_hz: 9.0, glide: 0.45, turn: 3.2, span: 0.33, flee: 3.0, sit_h: 0.05 },
            Kind::Vulture => Flight { speed: 13.0, flap_hz: 1.4, glide: 0.98, turn: 0.35, span: 2.60, flee: 40.0, sit_h: 0.30 },
            Kind::Bat => Flight { speed: 6.0, flap_hz: 11.0, glide: 0.0, turn: 4.5, span: 0.24, flee: 2.0, sit_h: 0.02 },
            _ => Flight { speed: 4.0, flap_hz: 0.0, glide: 0.0, turn: 0.5, span: 0.0, flee: 18.0, sit_h: 0.0 },
        }
    }

    /// Дальше этого не рисуется (м).
    fn view_range(self) -> f32 {
        match self {
            Kind::Gull => 380.0,
            Kind::Cormorant => 300.0,
            Kind::Crow => 260.0,
            Kind::Jackdaw => 200.0,
            Kind::Pigeon => 150.0,
            Kind::Swallow => 110.0,
            Kind::Vulture => 1600.0,
            Kind::Bat => 70.0,
            Kind::Bottlenose | Kind::Common => 700.0,
            Kind::Seal => 450.0,
        }
    }

    /// Сколько особей держим вокруг камеры.
    fn pool(self) -> usize {
        match self {
            Kind::Gull => 34,
            Kind::Cormorant => 10,
            Kind::Crow => 14,
            Kind::Jackdaw => 18,
            Kind::Pigeon => 24,
            Kind::Swallow => 16,
            Kind::Vulture => 5,
            Kind::Bat => 10,
            Kind::Bottlenose => 6,
            Kind::Common => 7,
            Kind::Seal => 2,
        }
    }

    /// Радиус «пузыря» вокруг камеры, в котором живут особи вида.
    fn bubble(self) -> f32 {
        match self {
            Kind::Vulture => 1800.0,
            Kind::Gull | Kind::Cormorant => 320.0,
            Kind::Bottlenose | Kind::Common => 650.0,
            Kind::Seal => 500.0,
            Kind::Crow => 260.0,
            Kind::Jackdaw => 200.0,
            Kind::Pigeon => 140.0,
            Kind::Swallow => 120.0,
            Kind::Bat => 90.0,
        }
    }

    /// Рамка модели в любой позе (для отсечения скинованного меша).
    fn bounds(self) -> Aabb {
        let r = match self {
            Kind::Bottlenose | Kind::Common => 1.8,
            Kind::Seal => 1.6,
            k => k.flight().span * 0.6 + 0.2,
        };
        Aabb::from_min_max(Vec3::splat(-r), Vec3::splat(r))
    }
}

#[derive(Clone, Copy)]
struct Flight {
    speed: f32,
    flap_hz: f32,
    glide: f32,
    turn: f32,
    span: f32,
    flee: f32,
    sit_h: f32,
}

// ---------------------------------------------------------------------------------------------
// Скелеты (тот же порядок костей, что в tools/models/build_fauna.py)

const BIRD_PARENT: [Option<usize>; 10] = [None, Some(0), Some(1), Some(0), Some(0), Some(4), Some(5), Some(0), Some(7), Some(8)];
const DOLPHIN_PARENT: [Option<usize>; 5] = [None, Some(0), Some(0), Some(2), Some(3)];
const SEAL_PARENT: [Option<usize>; 6] = [None, Some(0), Some(1), Some(2), Some(0), Some(4)];

mod bone {
    pub const NECK: usize = 1;
    pub const HEAD: usize = 2;
    pub const TAIL: usize = 3;
    pub const SH_L: usize = 4;
    pub const EL_L: usize = 5;
    pub const WR_L: usize = 6;
    pub const SH_R: usize = 7;
    pub const EL_R: usize = 8;
    pub const WR_R: usize = 9;
}

fn parents(kind: Kind) -> &'static [Option<usize>] {
    match kind {
        Kind::Bottlenose | Kind::Common => &DOLPHIN_PARENT,
        Kind::Seal => &SEAL_PARENT,
        _ => &BIRD_PARENT,
    }
}

// ---------------------------------------------------------------------------------------------
// Загрузка моделей

#[derive(Resource)]
struct ModelHandle(Handle<Gltf>);

/// Всё, что у модели из одного материала.
struct Prim {
    mesh: Handle<Mesh>,
    material: Handle<StandardMaterial>,
    /// Размер самой крупной детали, м.
    size: f32,
}

struct Model {
    /// Птица в полёте (или единственная модель зверя).
    fly: Vec<Prim>,
    /// Птица сидит.
    sit: Vec<Prim>,
    bindposes: Handle<SkinnedMeshInverseBindposes>,
    /// Смещения костей от родителя в покое.
    rest: Vec<Vec3>,
    /// Крайние позы для упрощённых копий.
    poses: crate::item_lod::Posed,
}

/// Деталь видна не дальше стольких своих размеров: там она мельче четверти точки экрана (1080
/// строк, обзор 80°). Глаз чайки — до 20 м.
const SEEN: f32 = 2600.0;

/// Складывает детали с одним материалом `K` в один меш; рядом с ним — размер самой крупной из них, м.
fn by_material<K: PartialEq + Copy>(parts: &[(K, &Mesh)]) -> Vec<(K, Mesh, f32)> {
    let alike = |a: &Mesh, b: &Mesh| a.attributes().map(|(a, _)| a.id).eq(b.attributes().map(|(b, _)| b.id));
    let mut out: Vec<(K, Mesh, f32)> = Vec::new();
    for (key, mesh) in parts {
        let Some(VertexAttributeValues::Float32x3(pos)) = mesh.attribute(Mesh::ATTRIBUTE_POSITION) else { continue };
        let (lo, hi) = pos.iter().fold((Vec3::MAX, Vec3::MIN), |(lo, hi), p| (lo.min(Vec3::from(*p)), hi.max(Vec3::from(*p))));
        let size = (hi - lo).max_element();
        match out.iter_mut().find(|(k, whole, _)| k == key && alike(whole, mesh)) {
            Some((_, whole, most)) => {
                whole.merge(mesh).expect("одинаковые атрибуты");
                *most = most.max(size);
            }
            None => out.push((*key, (*mesh).clone(), size)),
        }
    }
    out
}

/// Две крайние позы для упрощённых копий: каждый сустав согнут на 45°, соседние — в разные
/// стороны; в одной позе вверх и вниз, в другой — вперёд и назад.
fn sample_poses(parents: &[Option<usize>], rest: &[Vec3]) -> Arc<[Vec<Mat4>]> {
    [Vec3::Z, Vec3::X]
        .map(|axis| {
            // Кость в позе, её место в покое и в какую сторону согнут сустав (корень — прямой).
            let mut bones: Vec<(Mat4, Vec3, f32)> = Vec::with_capacity(rest.len());
            for (parent, off) in parents.iter().zip(rest) {
                let (at, still, bent) = parent.map_or((Mat4::IDENTITY, Vec3::ZERO, None), |p| (bones[p].0, bones[p].1, Some(bones[p].2)));
                let side = bent.map_or(0.0, |b| if b > 0.0 { -1.0 } else { 1.0 });
                bones.push((at * Mat4::from_rotation_translation(Quat::from_axis_angle(axis, side * FRAC_PI_4), *off), still + *off, side));
            }
            bones.into_iter().map(|(at, still, _)| at * Mat4::from_translation(-still)).collect()
        })
        .into()
}

#[derive(Resource)]
struct FaunaModels(HashMap<Kind, Model>);

#[derive(Resource)]
struct Spawned;

fn load_models(mut commands: Commands, server: Res<AssetServer>) {
    let h = server.load(MODEL_PATH);
    crate::loading::track(&h);
    commands.insert_resource(ModelHandle(h));
}

#[allow(clippy::too_many_arguments)]
fn finish_models(
    mut commands: Commands,
    handle: Option<Res<ModelHandle>>,
    server: Res<AssetServer>,
    gltfs: Res<Assets<Gltf>>,
    nodes: Res<Assets<GltfNode>>,
    gltf_meshes: Res<Assets<GltfMesh>>,
    gltf_materials: Res<Assets<GltfMaterial>>,
    skins: Res<Assets<GltfSkin>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut meshes: ResMut<Assets<Mesh>>,
) {
    let Some(handle) = handle else { return };
    if matches!(server.get_load_state(&handle.0), Some(bevy::asset::LoadState::Failed(_))) {
        warn!("нет {MODEL_PATH} — птиц и дельфинов не будет");
        commands.remove_resource::<ModelHandle>();
        return;
    }
    if !server.is_loaded_with_dependencies(&handle.0) {
        return;
    }
    let Some(gltf) = gltfs.get(&handle.0) else { return };
    let mut mats: HashMap<AssetId<GltfMaterial>, Handle<StandardMaterial>> = HashMap::new();
    for h in gltf.materials.iter() {
        if let Some(m) = gltf_materials.get(h) {
            let mut sm = standard_material_from_gltf_material(m);
            // Перья и мех не блестят; мокрая кожа дельфина — немного.
            sm.reflectance = 0.35;
            mats.insert(h.id(), materials.add(sm));
        }
    }
    let mut prims = |name: &str| -> Option<(Vec<Prim>, Handle<GltfSkin>)> {
        let node = nodes.get(gltf.named_nodes.get(name)?)?;
        let mesh = gltf_meshes.get(node.mesh.as_ref()?)?;
        let skin = node.skin.clone()?;
        let parts: Vec<_> = mesh.primitives.iter().filter_map(|p| Some((p.material.as_ref()?.id(), meshes.get(&p.mesh)?))).collect();
        let list = by_material(&parts);
        Some((list.into_iter().filter_map(|(mat, mesh, size)| Some(Prim { mesh: meshes.add(mesh), material: mats.get(&mat)?.clone(), size })).collect(), skin))
    };
    let mut out = HashMap::new();
    for kind in Kind::ALL {
        let (fly, sit, skin) = if kind.is_bird() {
            let (Some((fly, skin)), Some((sit, _))) = (prims(&format!("{}.fly", kind.key())), prims(&format!("{}.sit", kind.key()))) else {
                warn!("в {MODEL_PATH} нет модели {}", kind.key());
                continue;
            };
            (fly, sit, skin)
        } else {
            let Some((fly, skin)) = prims(kind.key()) else {
                warn!("в {MODEL_PATH} нет модели {}", kind.key());
                continue;
            };
            (fly, Vec::new(), skin)
        };
        let Some(skin) = skins.get(&skin) else { continue };
        let rest: Vec<Vec3> = skin.joints.iter().map(|j| nodes.get(j).map_or(Vec3::ZERO, |n| n.transform.translation)).collect();
        if rest.len() != parents(kind).len() {
            warn!("скелет {}: {} костей вместо {}", kind.key(), rest.len(), parents(kind).len());
            continue;
        }
        let poses = crate::item_lod::Posed(sample_poses(parents(kind), &rest));
        out.insert(kind, Model { fly, sit, bindposes: skin.inverse_bind_matrices.clone(), rest, poses });
    }
    info!("Живность: загружено {} видов", out.len());
    commands.insert_resource(FaunaModels(out));
    commands.remove_resource::<ModelHandle>();
}

// ---------------------------------------------------------------------------------------------
// Особи

/// Скелет и детали особи.
#[derive(Component)]
struct Body {
    joints: Vec<Entity>,
    rest: Vec<Vec3>,
    fly: Vec<Entity>,
    sit: Vec<Entity>,
    /// Детали, что могут отбрасывать тень.
    casters: Vec<Entity>,
    /// Повороты костей (кроме корня — его ведёт Transform особи).
    pose: Vec<Quat>,
    sitting: bool,
    /// Отбрасывает ли сейчас тень (см. [`casts_shadow`]).
    shadow: bool,
}

fn spawn_critters(mut commands: Commands, models: Res<FaunaModels>) {
    let mut n = 0;
    for kind in Kind::ALL {
        let Some(model) = models.0.get(&kind) else { continue };
        for i in 0..kind.pool() {
            let e = commands.spawn((Transform::from_xyz(0.0, -500.0, 0.0), Visibility::Hidden, Name::new(format!("{}#{i}", kind.key())))).id();
            let mut joints = Vec::with_capacity(model.rest.len());
            for (b, &off) in model.rest.iter().enumerate() {
                let parent = parents(kind)[b].map(|p| joints[p]).unwrap_or(e);
                let j = commands.spawn((Transform::from_translation(off), Visibility::default())).id();
                commands.entity(parent).add_child(j);
                joints.push(j);
            }
            let mut casters = Vec::new();
            let mut part = |commands: &mut Commands, prim: &Prim| {
                let range = kind.view_range().min(prim.size * SEEN);
                let mut p = commands.spawn((
                    Mesh3d(prim.mesh.clone()),
                    MeshMaterial3d(prim.material.clone()),
                    Transform::default(),
                    Visibility::Inherited,
                    SkinnedMesh { inverse_bindposes: model.bindposes.clone(), joints: joints.clone() },
                    kind.bounds(),
                    NoAutoAabb,
                    VisibilityRange { start_margin: 0.0..0.0, end_margin: range * 0.9..range, use_aabb: false },
                    model.poses.clone(),
                ));
                // Тень глаза — внутри тени головы.
                if range < kind.view_range() || matches!(kind, Kind::Swallow | Kind::Bat | Kind::Jackdaw) {
                    p.insert(NotShadowCaster);
                } else {
                    casters.push(p.id());
                }
                let id = p.id();
                commands.entity(e).add_child(id);
                id
            };
            let fly: Vec<Entity> = model.fly.iter().map(|p| part(&mut commands, p)).collect();
            let sit: Vec<Entity> = model.sit.iter().map(|p| part(&mut commands, p)).collect();
            for &s in &sit {
                commands.entity(s).insert(Visibility::Hidden);
            }
            let pose = vec![Quat::IDENTITY; model.rest.len()];
            commands.entity(e).insert(Body { joints, rest: model.rest.clone(), fly, sit, casters, pose, sitting: false, shadow: true });
            if kind.is_bird() {
                commands.entity(e).insert(Bird::new(kind, i as u64));
            } else {
                commands.entity(e).insert(SeaBeast::new(kind, i as u64));
            }
            n += 1;
        }
    }
    info!("Живность: {n} особей в пуле");
    commands.insert_resource(Spawned);
}

/// Переносит позы в суставы и переключает модели «летит / сидит».
fn debug_vis(mut n: Local<u32>, birds: Query<(&Bird, &Body, &GlobalTransform, &InheritedVisibility)>, parts: Query<(&GlobalTransform, &InheritedVisibility, &ViewVisibility, &Visibility)>) {
    *n += 1;
    if *n % 20 != 0 {
        return;
    }
    for (b, body, g, iv) in birds.iter().filter(|(b, ..)| b.kind == Kind::Pigeon && !matches!(b.act, Act::Away)).take(2) {
        let e = if body.sitting { body.sit.first() } else { body.fly.first() };
        let part = e.and_then(|e| parts.get(*e).ok()).map(|(pg, piv, pvv, pv)| (pg.translation(), piv.get(), pvv.get(), *pv));
        info!("голубь {:?} корень {} {} деталь {part:?}", b.act, g.translation(), iv.get());
    }
}

fn apply_poses(bodies: Query<&Body, Changed<Body>>, mut transforms: Query<&mut Transform>, mut vis: Query<&mut Visibility>) {
    for b in &bodies {
        for (i, &j) in b.joints.iter().enumerate().skip(1) {
            if let Ok(mut t) = transforms.get_mut(j) {
                t.translation = b.rest[i];
                t.rotation = b.pose[i];
            }
        }
        if !b.sit.is_empty() {
            for &e in &b.fly {
                if let Ok(mut v) = vis.get_mut(e) {
                    v.set_if_neq(if b.sitting { Visibility::Hidden } else { Visibility::Inherited });
                }
            }
            for &e in &b.sit {
                if let Ok(mut v) = vis.get_mut(e) {
                    v.set_if_neq(if b.sitting { Visibility::Inherited } else { Visibility::Hidden });
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Случайность

#[derive(Clone)]
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xD1B5_4A32_D192_ED03 | 1)
    }
    fn f(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 40) as f32 / (1u64 << 24) as f32
    }
    fn range(&mut self, a: f32, b: f32) -> f32 {
        a + (b - a) * self.f()
    }
    fn pick<'a, T>(&mut self, v: &'a [T]) -> Option<&'a T> {
        if v.is_empty() { None } else { v.get(((self.f() * v.len() as f32) as usize).min(v.len() - 1)) }
    }
}

// ---------------------------------------------------------------------------------------------
// Места: где птицы летают и где садятся

/// Где сидеть: точка и что под ногами.
#[derive(Clone, Copy, Debug)]
pub struct Perch {
    pub pos: Vec3,
    pub on: Under,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Under {
    Ground,
    /// На воде — плавает (лапы под водой).
    Water,
    /// На стене, башне, кровле.
    Top,
}

/// Где кружить: центр, радиус и высота над землёй.
#[derive(Clone, Copy, Debug)]
pub struct Area {
    pub center: Vec3,
    pub radius: f32,
    pub height: (f32, f32),
}

#[derive(Default)]
pub struct Sites {
    pub perches: Vec<Perch>,
    pub areas: Vec<Area>,
}

#[derive(Resource, Default)]
struct AllSites(HashMap<Kind, Sites>);

fn coast_dist(x: f32, z: f32, step: f32, max: f32) -> Option<f32> {
    // Есть ли рядом другая среда (вода у суши, суша у воды): ищем по 8 направлениям.
    let here = crate::water::is_water(x, z);
    let mut d = step;
    while d <= max {
        for k in 0..8 {
            let a = k as f32 / 8.0 * TAU;
            if crate::water::is_water(x + a.cos() * d, z + a.sin() * d) != here {
                return Some(d);
            }
        }
        d += step;
    }
    None
}

fn top_at(level: &crate::collision::LevelColliders, x: f32, z: f32) -> Option<f32> {
    let probe = crate::collision::Aabb::new(Vec3::new(x - 0.02, -60.0, z - 0.02), Vec3::new(x + 0.02, 300.0, z + 0.02));
    let top = level.boxes_touching(probe).map(|b| b.max.y).fold(f32::NEG_INFINITY, f32::max);
    let g = crate::level::ground_y(x, z);
    (top > g + 2.5 && top < g + 40.0).then_some(top)
}

fn place(id: &str) -> Option<Vec3> {
    crate::level::place_pos(id)
}

/// Строит места для всех видов (раз за игру; дёшево — несколько тысяч проб высоты).
fn build_sites(level: Option<&crate::collision::LevelColliders>) -> HashMap<Kind, Sites> {
    let mut out: HashMap<Kind, Sites> = HashMap::new();
    let mut r = Rng::new(0xB1_2D5);
    let g = crate::level::ground_y;
    let water = crate::water::is_water;
    let city = Vec3::ZERO;

    // --- Побережье: где вода встречает сушу ---
    let mut shore_land = Vec::new();
    let mut shore_sea = Vec::new();
    let mut open_sea = Vec::new();
    let mut z = -900.0;
    while z <= 900.0 {
        let mut x = -900.0;
        while x <= 900.0 {
            let jx = x + r.range(-10.0, 10.0);
            let jz = z + r.range(-10.0, 10.0);
            if water(jx, jz) {
                let depth = WATER_Y - g(jx, jz);
                match coast_dist(jx, jz, 20.0, 80.0) {
                    Some(d) if d <= 60.0 => shore_sea.push(Vec3::new(jx, WATER_Y, jz)),
                    None if depth > 6.0 => open_sea.push(Vec3::new(jx, WATER_Y, jz)),
                    _ => {}
                }
            } else if coast_dist(jx, jz, 4.0, 8.0).is_some() {
                let y = g(jx, jz);
                if y > WATER_Y + 0.15 && y < WATER_Y + 8.0 {
                    shore_land.push(Vec3::new(jx, y, jz));
                }
            }
            x += 24.0;
        }
        z += 24.0;
    }

    // Чайки: кружат над прибрежной водой (гуще у порта и засолочных), сидят на берегу и на воде.
    let mut gull = Sites::default();
    for p in shore_sea.iter().step_by(2) {
        gull.areas.push(Area { center: *p, radius: r.range(25.0, 60.0), height: (6.0, 32.0) });
    }
    for id in ["quay", "port_market", "fish_salting", "fish_salting_west", "customs"] {
        if let Some(p) = place(id) {
            for _ in 0..4 {
                gull.areas.push(Area { center: p + Vec3::new(r.range(-20.0, 20.0), 0.0, r.range(-20.0, 20.0)), radius: r.range(18.0, 35.0), height: (5.0, 20.0) });
            }
            for _ in 0..10 {
                let q = p + Vec3::new(r.range(-25.0, 25.0), 0.0, r.range(-25.0, 25.0));
                let y = g(q.x, q.z);
                if !water(q.x, q.z) && level.is_none_or(|l| !l.point_solid(Vec3::new(q.x, y + 0.3, q.z))) {
                    gull.perches.push(Perch { pos: Vec3::new(q.x, y, q.z), on: Under::Ground });
                }
            }
        }
    }
    for p in shore_land.iter() {
        if r.f() < 0.5 {
            gull.perches.push(Perch { pos: *p, on: Under::Ground });
        }
    }
    for p in shore_sea.iter().step_by(3) {
        gull.perches.push(Perch { pos: *p, on: Under::Water });
    }
    out.insert(Kind::Gull, gull);

    // Бакланы: камни у воды подальше от города и порта; летают низко над водой.
    let mut corm = Sites::default();
    let port = place("quay").unwrap_or(Vec3::new(500.0, 0.0, 0.0));
    for p in shore_land.iter() {
        if p.distance(city) > 330.0 && p.distance(port) > 160.0 {
            corm.perches.push(Perch { pos: *p, on: Under::Ground });
        }
    }
    for p in shore_sea.iter().step_by(4) {
        if p.distance(port) > 120.0 {
            corm.areas.push(Area { center: *p, radius: r.range(40.0, 90.0), height: (1.2, 4.0) });
            corm.perches.push(Perch { pos: *p, on: Under::Water });
        }
    }
    out.insert(Kind::Cormorant, corm);

    // Стены и башни города (галки и вороны садятся на зубцы).
    let mut tops = Vec::new();
    if let Some(level) = level {
        let ring = crate::level::CITY_RING;
        for i in 0..ring.len() {
            let a = Vec2::from(ring[i]);
            let b = Vec2::from(ring[(i + 1) % ring.len()]);
            let n = (a.distance(b) / 5.0) as usize;
            for k in 0..=n {
                let p = a.lerp(b, k as f32 / n.max(1) as f32);
                for off in [0.0, 0.8, -0.8] {
                    let q = p + (b - a).normalize_or_zero().perp() * off;
                    if let Some(y) = top_at(level, q.x, q.y) {
                        tops.push(Vec3::new(q.x, y, q.y));
                        break;
                    }
                }
            }
        }
    }

    // Галки: стаи у стен и башен.
    let mut jack = Sites::default();
    for (i, t) in tops.iter().enumerate() {
        jack.perches.push(Perch { pos: *t, on: Under::Top });
        if i % 9 == 0 {
            jack.areas.push(Area { center: Vec3::new(t.x, g(t.x, t.z), t.z), radius: r.range(18.0, 40.0), height: (10.0, 30.0) });
        }
    }
    out.insert(Kind::Jackdaw, jack);

    // Вороны: поля, клеры, некрополь, деревни, пастбища; сидят на земле и на стенах.
    let mut crow = Sites::default();
    for id in ["kleros", "necropolis", "goth_village", "steppe_camp", "alan_camp", "spring", "shepherd_camp", "mine"] {
        if let Some(p) = place(id) {
            crow.areas.push(Area { center: p, radius: r.range(30.0, 70.0), height: (8.0, 30.0) });
            for _ in 0..12 {
                let q = p + Vec3::new(r.range(-45.0, 45.0), 0.0, r.range(-45.0, 45.0));
                if !water(q.x, q.z) && level.is_none_or(|l| !l.point_solid(Vec3::new(q.x, g(q.x, q.z) + 0.3, q.z))) {
                    crow.perches.push(Perch { pos: Vec3::new(q.x, g(q.x, q.z), q.z), on: Under::Ground });
                }
            }
        }
    }
    // Поля между городом и деревнями.
    for _ in 0..60 {
        let q = Vec3::new(r.range(-600.0, 650.0), 0.0, r.range(200.0, 900.0));
        if !water(q.x, q.z) && level.is_none_or(|l| !l.point_solid(Vec3::new(q.x, g(q.x, q.z) + 0.3, q.z))) {
            crow.perches.push(Perch { pos: Vec3::new(q.x, g(q.x, q.z), q.z), on: Under::Ground });
            if r.f() < 0.3 {
                crow.areas.push(Area { center: Vec3::new(q.x, g(q.x, q.z), q.z), radius: r.range(40.0, 80.0), height: (10.0, 35.0) });
            }
        }
    }
    for t in tops.iter().step_by(5) {
        crow.perches.push(Perch { pos: *t, on: Under::Top });
    }
    out.insert(Kind::Crow, crow);

    // Голуби: площади, базилика, рынок, хорреи — кормятся на земле стайкой.
    let mut pigeon = Sites::default();
    for id in ["agora", "basilica", "port_market", "horrea", "baptistery", "church_west", "theatre"] {
        if let Some(p) = place(id) {
            pigeon.areas.push(Area { center: p, radius: r.range(14.0, 26.0), height: (5.0, 14.0) });
            let mut found = 0;
            for _ in 0..60 {
                if found >= 14 {
                    break;
                }
                let q = p + Vec3::new(r.range(-16.0, 16.0), 0.0, r.range(-16.0, 16.0));
                let y = g(q.x, q.z);
                if water(q.x, q.z) || level.is_some_and(|l| l.point_solid(Vec3::new(q.x, y + 0.25, q.z)) || l.point_solid(Vec3::new(q.x, y + 1.5, q.z))) {
                    continue;
                }
                // Земля под ногами — пол из коробок (мостовая) выше рельефа?
                let y = level.map_or(y, |l| floor_at(l, q.x, y + 1.0, q.z).unwrap_or(y));
                pigeon.perches.push(Perch { pos: Vec3::new(q.x, y, q.z), on: Under::Ground });
                found += 1;
            }
        }
    }
    out.insert(Kind::Pigeon, pigeon);

    // Ласточки: над улицами, площадями и лугами у деревень.
    let mut swallow = Sites::default();
    for id in ["agora", "basilica", "main_gate", "south_gate", "kleros", "goth_village", "spring", "theatre", "port_market", "necropolis", "shepherd_camp"] {
        if let Some(p) = place(id) {
            swallow.areas.push(Area { center: p, radius: r.range(18.0, 40.0), height: (2.0, 12.0) });
        }
    }
    out.insert(Kind::Swallow, swallow);

    // Сипы: термики над обрывами гор Дори.
    let mut vul = Sites::default();
    for _ in 0..120 {
        let q = Vec3::new(r.range(-800.0, 800.0), 0.0, r.range(1350.0, 2600.0));
        vul.areas.push(Area { center: Vec3::new(q.x, g(q.x, q.z), q.z), radius: r.range(60.0, 160.0), height: (70.0, 220.0) });
    }
    out.insert(Kind::Vulture, vul);

    // Летучие мыши: грот, рудник, башни.
    let mut bat = Sites::default();
    for id in ["grotto", "mine", "necropolis", "garrison"] {
        if let Some(p) = place(id) {
            bat.areas.push(Area { center: p, radius: r.range(8.0, 16.0), height: (2.0, 8.0) });
        }
    }
    for t in tops.iter().step_by(15) {
        bat.areas.push(Area { center: Vec3::new(t.x, g(t.x, t.z), t.z), radius: 12.0, height: (5.0, 14.0) });
    }
    out.insert(Kind::Bat, bat);

    // Дельфины: открытое море.
    let mut dol = Sites::default();
    for p in open_sea.iter() {
        dol.areas.push(Area { center: *p, radius: 80.0, height: (0.0, 0.0) });
    }
    out.insert(Kind::Bottlenose, Sites { perches: Vec::new(), areas: dol.areas.clone() });
    out.insert(Kind::Common, dol);

    // Тюлень-монах: тихие камни у самой воды вдали от города и порта.
    let mut seal = Sites::default();
    for p in shore_land.iter() {
        if p.y < WATER_Y + 1.6 && p.distance(city) > 380.0 && p.distance(port) > 220.0 {
            // Вода должна быть совсем рядом.
            if coast_dist(p.x, p.z, 2.0, 6.0).is_some() {
                seal.perches.push(Perch { pos: *p, on: Under::Ground });
            }
        }
    }
    out.insert(Kind::Seal, seal);
    if std::env::var("MRPG_FAUNA_LOG").is_ok() {
        for k in [Kind::Seal, Kind::Cormorant, Kind::Gull, Kind::Pigeon] {
            let s = &out[&k];
            info!("живность {}: места {:?}", k.key(), s.perches.iter().step_by((s.perches.len() / 8).max(1)).map(|p| p.pos).collect::<Vec<_>>());
        }
        for id in ["quay", "agora", "basilica", "fish_salting", "shepherd_camp", "grotto"] {
            info!("место {id}: {:?}", place(id));
        }
    }
    for (k, s) in &out {
        debug!("живность {}: {} мест посадки, {} мест полёта", k.key(), s.perches.len(), s.areas.len());
    }
    out
}

/// Верх твёрдого пола под точкой (мостовая, ступени), если он выше рельефа.
fn floor_at(level: &crate::collision::LevelColliders, x: f32, from: f32, z: f32) -> Option<f32> {
    let probe = crate::collision::Aabb::new(Vec3::new(x - 0.02, from - 3.0, z - 0.02), Vec3::new(x + 0.02, from, z + 0.02));
    level.boxes_touching(probe).map(|b| b.max.y).filter(|&y| y <= from).fold(None, |a: Option<f32>, y| Some(a.map_or(y, |a| a.max(y))))
}

// ---------------------------------------------------------------------------------------------
// Птицы

#[derive(Clone, Copy, Debug, PartialEq)]
enum Act {
    /// Не нужна сейчас (не сезон, ночь, далеко) — спрятана.
    Away,
    /// Летает над местом `area`.
    Roam { area: usize, until: f32, dir: f32 },
    /// Летит садиться.
    Land { perch: usize },
    /// Сидит.
    Sit { perch: usize, until: f32 },
    /// Улетает от опасности.
    Flee { from: Vec3, until: f32 },
}

#[derive(Component)]
struct Bird {
    kind: Kind,
    /// Номер в пуле вида.
    index: u32,
    rng: Rng,
    act: Act,
    pos: Vec3,
    vel: Vec3,
    /// Курс (рад, 0 — к −Z) и крен.
    yaw: f32,
    bank: f32,
    pitch: f32,
    flap: f32,
    /// 1 — машет, 0 — планирует (плавно).
    flapping: f32,
    flap_until: f32,
    /// Своё место в стайке (голуби и галки держатся вместе).
    slot: Vec3,
    /// Голова: куда смотрит (рад) и клюёт ли.
    head_yaw: f32,
    peck: f32,
    next_look: f32,
    sit_offset: Vec3,
}

impl Bird {
    fn new(kind: Kind, i: u64) -> Self {
        let mut rng = Rng::new(kind as u64 * 1000 + i + 17);
        let slot = Vec3::new(rng.range(-1.0, 1.0), rng.range(-0.3, 0.3), rng.range(-1.0, 1.0));
        Bird {
            kind,
            index: i as u32,
            act: Act::Away,
            pos: Vec3::new(0.0, -500.0, 0.0),
            vel: Vec3::ZERO,
            yaw: rng.range(0.0, TAU),
            bank: 0.0,
            pitch: 0.0,
            flap: rng.f(),
            flapping: 1.0,
            flap_until: 0.0,
            slot,
            head_yaw: 0.0,
            peck: 0.0,
            next_look: 0.0,
            sit_offset: Vec3::ZERO,
            rng,
        }
    }
}

/// Когда вид на виду: (сезон, время суток, дождь).
fn active(kind: Kind, hour: f32, month: usize, rain: f32) -> bool {
    let day = (5.5..20.0).contains(&hour);
    match kind {
        // С апреля по сентябрь (0 — сентябрь, 7 — апрель): улетают в Африку.
        Kind::Swallow => (month == 0 || month >= 7) && (6.0..20.0).contains(&hour) && rain < 0.5,
        Kind::Vulture => (8.5..18.5).contains(&hour) && rain < 0.2,
        Kind::Bat => !(5.2..19.6).contains(&hour) && (hour > 19.0 || hour < 5.5) && rain < 0.4 && month != 3 && month != 4 && month != 5,
        _ => day || matches!(kind, Kind::Gull),
    }
}

#[derive(Resource)]
struct Env {
    cam: Vec3,
    /// Куда смотрит камера (для снимков: `MRPG_FAUNA_SHOT=1` — звери появляются в кадре).
    fwd: Vec3,
    player: Option<Vec3>,
    hour: f32,
    month: usize,
    rain: f32,
    t: f32,
}

#[allow(clippy::too_many_arguments)]
fn live_birds(
    mut commands: Commands,
    time: Res<Time>,
    cams: Query<(&GlobalTransform, &Camera), With<Camera3d>>,
    players: Query<&GlobalTransform, With<crate::player::LocalPlayer>>,
    clock: Option<Res<crate::world_clock::WorldClock>>,
    town: Option<Res<crate::towns_client::TownUi>>,
    level: Option<Res<crate::collision::LevelColliders>>,
    sites: Option<Res<AllSites>>,
    mut birds: Query<(&mut Bird, &mut Body, &mut Transform, &mut Visibility)>,
) {
    let Some(sites) = sites else {
        commands.insert_resource(AllSites(build_sites(level.as_deref())));
        return;
    };
    let dt = time.delta_secs().min(0.1);
    if dt <= 0.0 {
        return;
    }
    let Some((cam, fwd)) = cams.iter().find(|(_, c)| c.is_active).or_else(|| cams.iter().next()).map(|(t, _)| (t.translation(), t.forward().as_vec3())) else { return };
    let player = players.iter().next().map(|t| t.translation());
    let hour = clock.as_ref().map_or(10.0, |c| c.hour());
    let rain = clock.as_ref().map_or(0.0, |c| c.rain());
    let month = town.as_ref().map_or(0, |t| crate::towns::month_of(t.week));
    let t = time.elapsed_secs();
    let env = Env { cam, fwd, player, hour, month, rain, t };
    let demo = demo_spot();
    if std::env::var("MRPG_FAUNA_LOG").is_ok() && (t % 5.0) < time.delta_secs() {
        let mut n: HashMap<&str, (usize, usize)> = HashMap::new();
        for (b, ..) in &birds {
            let e = n.entry(b.kind.key()).or_default();
            e.0 += !matches!(b.act, Act::Away) as usize;
            e.1 += matches!(b.act, Act::Sit { .. }) as usize;
        }
        info!("птицы у {cam} (вперёд {fwd}): {n:?}");
        let pig: Vec<(Vec3, bool)> = birds.iter().filter(|(b, ..)| b.kind == Kind::Pigeon && !matches!(b.act, Act::Away)).map(|(b, body, _, v)| (b.pos, *v != Visibility::Hidden && body.sitting)).take(6).collect();
        info!("голуби: {pig:?}");
    }
    for (mut b, mut body, mut tf, mut vis) in &mut birds {
        let kind = b.kind;
        let Some(s) = sites.0.get(&kind) else { continue };
        if let Some(d) = demo {
            demo_bird(&mut b, &mut body, &mut tf, &mut vis, d, &env);
            continue;
        }
        step_bird(&mut b, s, &env, dt);
        let shown = !matches!(b.act, Act::Away);
        vis.set_if_neq(if shown { Visibility::Inherited } else { Visibility::Hidden });
        if !shown {
            continue;
        }
        // Далёких птиц обновляем реже (позы почти не видны).
        let far = b.pos.distance(cam) > 120.0;
        tf.translation = b.pos;
        let sitting = matches!(b.act, Act::Sit { .. });
        let lean = if sitting { -0.12 } else { b.pitch };
        tf.rotation = Quat::from_rotation_y(b.yaw) * Quat::from_rotation_x(lean) * Quat::from_rotation_z(b.bank);
        if far && (t * 7.0 + b.slot.x * 3.0).fract() > 0.5 {
            continue;
        }
        // Тень — только у низко летящих и сидящих (см. `casts_shadow`).
        let shadow = casts_shadow(kind, sitting, b.pos.y - ground_or_water(b.pos.x, b.pos.z));
        if body.shadow != shadow {
            body.shadow = shadow;
            for &e in &body.casters {
                if shadow {
                    commands.entity(e).remove::<NotShadowCaster>();
                } else {
                    commands.entity(e).insert(NotShadowCaster);
                }
            }
        }
        let pose = if sitting { sit_pose(&b, t) } else { fly_pose(&b) };
        if body.sitting != sitting || body.pose != pose {
            body.sitting = sitting;
            body.pose = pose;
        }
    }
}

/// Тень птицы видна, только пока птица низко. Солнце — не точка, а диск в полградуса: у птицы
/// на высоте h край тени размыт на h/108, и чуть выше собственной ширины крыла (~четверть размаха)
/// тень расплывается в ничто. Карта теней же рисует её резкой: ворона в двадцати метрах над
/// дорогой давала тёмный «серп» в два метра, а парящий сип — пятно на земле, которого в жизни не бывает.
fn casts_shadow(kind: Kind, sitting: bool, height: f32) -> bool {
    sitting || height < kind.flight().span * 11.0
}

/// Шаг жизни одной птицы.
fn step_bird(b: &mut Bird, s: &Sites, env: &Env, dt: f32) {
    let kind = b.kind;
    let fl = kind.flight();
    let on = active(kind, env.hour, env.month, env.rain);
    let bubble = kind.bubble();
    let t = env.t;
    // Снимки: камера переехала — птицы, оставшиеся за кадром, переселяются к ней.
    if shot_mode() && !matches!(b.act, Act::Away) {
        let r = if kind == Kind::Vulture { shot_range().max(250.0) * 1.5 } else { shot_range() * 2.0 };
        if !in_shot_within(env, b.pos, r) {
            b.act = Act::Away;
        }
    }
    // Не сезон / ночь — те, кто летал, садятся (или исчезают); вне пузыря — переселяются ближе.
    match b.act {
        Act::Away => {
            if !on || b.rng.f() > dt * 1.5 {
                return;
            }
            // Появляемся в стороне от камеры: на месте посадки (если есть) или в воздухе.
            let near_areas: Vec<usize> = (0..s.areas.len()).filter(|&i| s.areas[i].center.distance(env.cam) < bubble && in_shot_within(env, s.areas[i].center, if kind == Kind::Vulture { shot_range().max(250.0) } else { shot_range() })).collect();
            let near_perches: Vec<usize> = (0..s.perches.len()).filter(|&i| {
                let d = s.perches[i].pos.distance(env.cam);
                d < bubble && d > fl.flee * 2.0 && in_shot(env, s.perches[i].pos)
            }).collect();
            let sit_first = !near_perches.is_empty() && (near_areas.is_empty() || b.rng.f() < 0.55) && kind != Kind::Swallow && kind != Kind::Vulture && kind != Kind::Bat;
            if sit_first {
                let p = *b.rng.pick(&near_perches).unwrap();
                b.sit_offset = Vec3::new(b.rng.range(-1.5, 1.5), 0.0, b.rng.range(-1.5, 1.5)) * if kind == Kind::Pigeon { 2.5 } else { 1.0 };
                b.pos = sit_pos(kind, &s.perches[p], b.sit_offset);
                b.act = Act::Sit { perch: p, until: t + b.rng.range(20.0, 90.0) };
                b.yaw = b.rng.range(0.0, TAU);
            } else if let Some(&a) = b.rng.pick(&near_areas) {
                let ar = s.areas[a];
                let ang = b.rng.range(0.0, TAU);
                b.pos = ar.center + Vec3::new(ang.cos() * ar.radius, b.rng.range(ar.height.0, ar.height.1), ang.sin() * ar.radius);
                b.pos.y = b.pos.y.max(ground_or_water(b.pos.x, b.pos.z) + ar.height.0);
                b.yaw = ang + FRAC_PI_2;
                b.vel = Quat::from_rotation_y(b.yaw) * Vec3::NEG_Z * fl.speed;
                b.act = Act::Roam { area: a, until: t + b.rng.range(25.0, 80.0), dir: if b.rng.f() < 0.5 { 1.0 } else { -1.0 } };
            }
            return;
        }
        _ => {
            if b.pos.distance(env.cam) > bubble * 1.15 {
                b.act = Act::Away;
                return;
            }
        }
    }
    let threat = env.player.unwrap_or(env.cam);
    match b.act {
        Act::Sit { perch, until } => {
            let p = s.perches.get(perch).copied();
            // Испуг: человек слишком близко.
            if b.pos.distance(threat) < fl.flee {
                let until = t + b.rng.range(5.0, 10.0);
                take_off(b, Act::Flee { from: threat, until });
                return;
            }
            // Голова и клевание.
            if t > b.next_look {
                b.next_look = t + b.rng.range(0.6, 3.0);
                b.head_yaw = b.rng.range(-1.1, 1.1);
                b.peck = if matches!(kind, Kind::Pigeon | Kind::Crow | Kind::Jackdaw) && p.is_some_and(|p| p.on == Under::Ground) && b.rng.f() < 0.55 { 1.0 } else { 0.0 };
                // Иногда поворачивается или делает пару шагов.
                if b.rng.f() < 0.3 {
                    b.yaw += b.rng.range(-1.2, 1.2);
                    if let Some(p) = p.filter(|p| p.on == Under::Ground) {
                        b.sit_offset += Quat::from_rotation_y(b.yaw) * Vec3::NEG_Z * b.rng.range(0.05, 0.25);
                        b.sit_offset = b.sit_offset.clamp_length_max(if kind == Kind::Pigeon { 4.0 } else { 2.0 });
                        b.pos = sit_pos(kind, &p, b.sit_offset);
                    }
                }
            }
            // На воде качается на волне.
            if let Some(p) = p.filter(|p| p.on == Under::Water) {
                b.pos.y = WATER_Y + 0.02 * (t * 1.3 + b.slot.x * 5.0).sin() - fl.sit_h * 0.55 + p.pos.y - WATER_Y;
            }
            let restless = active(kind, env.hour, env.month, env.rain) && env.rain < 0.5;
            if t > until && restless {
                let areas: Vec<usize> = (0..s.areas.len()).filter(|&i| s.areas[i].center.distance(b.pos) < 250.0).collect();
                if let Some(&a) = b.rng.pick(&areas) {
                    let dir = if b.rng.f() < 0.5 { 1.0 } else { -1.0 };
                    let until = t + b.rng.range(20.0, 70.0);
                    take_off(b, Act::Roam { area: a, until, dir });
                } else {
                    b.act = Act::Sit { perch, until: t + 30.0 };
                }
            }
        }
        Act::Roam { area, until, dir } => {
            let Some(ar) = s.areas.get(area).copied() else {
                b.act = Act::Away;
                return;
            };
            // Кружит: цель бежит по кругу впереди птицы.
            let rel = b.pos - ar.center;
            let ang = rel.z.atan2(rel.x) + dir * 0.55;
            let wobble = (t * 0.13 + b.slot.x * 7.0).sin();
            let rad = ar.radius * (0.8 + 0.25 * wobble);
            let hgt = ar.height.0 + (ar.height.1 - ar.height.0) * (0.5 + 0.5 * (t * 0.05 + b.slot.z * 5.0).sin());
            let ground = ground_or_water(b.pos.x, b.pos.z);
            let mut goal = ar.center + Vec3::new(ang.cos() * rad, 0.0, ang.sin() * rad);
            goal.y = ground.max(ground_or_water(goal.x, goal.z)) + hgt;
            if kind == Kind::Swallow || kind == Kind::Bat {
                // Рывки и петли за мошкой.
                goal += Vec3::new((t * 1.7 + b.slot.x * 9.0).sin() * 8.0, (t * 2.3 + b.slot.z * 5.0).sin() * 2.0, (t * 1.3 + b.slot.y * 11.0).cos() * 8.0);
            }
            steer(b, goal, fl, dt, env);
            let tired = t > until || !active(kind, env.hour, env.month, env.rain) || env.rain > 0.6;
            if tired {
                let perches: Vec<usize> = (0..s.perches.len()).filter(|&i| {
                    let p = &s.perches[i];
                    p.pos.distance(b.pos) < 220.0 && p.pos.distance(threat) > fl.flee * 1.8
                }).collect();
                if let Some(&p) = b.rng.pick(&perches) {
                    b.sit_offset = Vec3::new(b.rng.range(-1.5, 1.5), 0.0, b.rng.range(-1.5, 1.5)) * if kind == Kind::Pigeon { 2.5 } else { 1.0 };
                    b.act = Act::Land { perch: p };
                } else if !active(kind, env.hour, env.month, env.rain) {
                    // Сесть некуда — улетает прочь (исчезает за краем пузыря).
                    b.act = Act::Flee { from: env.cam, until: t + 30.0 };
                } else {
                    b.act = Act::Roam { area, until: t + b.rng.range(20.0, 60.0), dir };
                }
            }
        }
        Act::Land { perch } => {
            let Some(p) = s.perches.get(perch).copied() else {
                b.act = Act::Away;
                return;
            };
            let spot = sit_pos(kind, &p, b.sit_offset);
            let d = spot - b.pos;
            if d.length() < 0.35 || (d.length() < 1.2 && b.vel.length() < 2.5) {
                b.pos = spot;
                b.vel = Vec3::ZERO;
                b.pitch = 0.0;
                b.bank = 0.0;
                b.act = Act::Sit { perch, until: t + b.rng.range(25.0, 120.0) };
                return;
            }
            // Заходит сверху, у земли тормозит: крылья вверх, хвост веером.
            let flat = Vec3::new(d.x, 0.0, d.z).length();
            let mut goal = spot + Vec3::Y * (flat * 0.25).min(6.0);
            if flat < 4.0 {
                goal = spot;
            }
            steer(b, goal, Flight { speed: fl.speed * (flat / 25.0).clamp(0.18, 1.0), ..fl }, dt, env);
            if b.pos.distance(threat) < fl.flee * 0.8 {
                b.act = Act::Flee { from: threat, until: t + 6.0 };
            }
        }
        Act::Flee { from, until } => {
            let away = (b.pos - from).with_y(0.0).normalize_or(Vec3::X);
            let goal = b.pos + away * 30.0 + Vec3::Y * 14.0;
            steer(b, goal, Flight { speed: fl.speed * 1.3, ..fl }, dt, env);
            b.flapping = 1.0;
            if t > until {
                let areas: Vec<usize> = (0..s.areas.len()).filter(|&i| s.areas[i].center.distance(b.pos) < 300.0).collect();
                if let Some(&a) = b.rng.pick(&areas) {
                    b.act = Act::Roam { area: a, until: t + b.rng.range(15.0, 40.0), dir: 1.0 };
                } else {
                    b.act = Act::Away;
                }
            }
        }
        Act::Away => {}
    }
}

/// Для снимков (`MRPG_FAUNA_SHOT=1`): место перед камерой и не дальше 250 м. Иначе — любое.
fn in_shot(env: &Env, p: Vec3) -> bool {
    in_shot_within(env, p, shot_range())
}

/// То же, но со своей дальностью (грифы парят высоко и далеко).
fn in_shot_within(env: &Env, p: Vec3, range: f32) -> bool {
    if !shot_mode() {
        return true;
    }
    let d = p - env.cam;
    let flat = Vec3::new(d.x, 0.0, d.z);
    let f = Vec3::new(env.fwd.x, 0.0, env.fwd.z).normalize_or_zero();
    flat.length() < range && flat.normalize_or_zero().dot(f) > 0.8
}

/// Дальность для снимков: `MRPG_FAUNA_SHOT=<м>` (по умолчанию и при значениях меньше 10 — 80 м).
fn shot_range() -> f32 {
    std::env::var("MRPG_FAUNA_SHOT").ok().and_then(|v| v.parse::<f32>().ok()).filter(|r| *r >= 10.0).unwrap_or(80.0)
}

fn shot_mode() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("MRPG_FAUNA_SHOT").is_ok())
}

fn ground_or_water(x: f32, z: f32) -> f32 {
    crate::level::ground_y(x, z).max(WATER_Y)
}

fn sit_pos(kind: Kind, p: &Perch, off: Vec3) -> Vec3 {
    let fl = kind.flight();
    match p.on {
        Under::Water => Vec3::new(p.pos.x + off.x * 3.0, WATER_Y - fl.sit_h * 0.55, p.pos.z + off.z * 3.0),
        Under::Top => p.pos + Vec3::Y * fl.sit_h,
        Under::Ground => {
            let x = p.pos.x + off.x;
            let z = p.pos.z + off.z;
            // На мостовой (пол выше рельефа) — по высоте места.
            let g = crate::level::ground_y(x, z);
            let y = if (p.pos.y - crate::level::ground_y(p.pos.x, p.pos.z)).abs() > 0.05 { p.pos.y } else { g };
            Vec3::new(x, y + fl.sit_h, z)
        }
    }
}

fn take_off(b: &mut Bird, act: Act) {
    b.act = act;
    b.vel = Quat::from_rotation_y(b.yaw) * Vec3::NEG_Z * 2.0 + Vec3::Y * 3.0;
    b.flapping = 1.0;
    b.flap_until = 0.0;
    b.pitch = 0.5;
}

/// Полёт к цели: поворот с ограниченной скоростью, крен в вираже, набор высоты — взмахами.
fn steer(b: &mut Bird, goal: Vec3, fl: Flight, dt: f32, env: &Env) {
    let to = goal - b.pos;
    let flat = Vec3::new(to.x, 0.0, to.z);
    let want_yaw = (-flat.x).atan2(-flat.z);
    let mut dy = want_yaw - b.yaw;
    dy = (dy + PI).rem_euclid(TAU) - PI;
    let turn = dy.clamp(-fl.turn * dt * 2.0, fl.turn * dt * 2.0);
    b.yaw = (b.yaw + turn).rem_euclid(TAU);
    let rate = turn / dt;
    b.bank += ((-rate * 0.5).clamp(-0.9, 0.9) - b.bank) * (1.0 - (-3.0 * dt).exp());
    let climb = (to.y / flat.length().max(4.0)).clamp(-0.6, 0.6);
    let speed = fl.speed * (1.0 - 0.25 * climb);
    let fwd = Quat::from_rotation_y(b.yaw) * Vec3::NEG_Z;
    let want_v = fwd * speed + Vec3::Y * (to.y.clamp(-4.0, 4.0) * 0.6);
    b.vel += (want_v - b.vel) * (1.0 - (-1.6 * dt).exp());
    let mut next = b.pos + b.vel * dt;
    let floor = ground_or_water(next.x, next.z) + 0.6;
    if next.y < floor && !matches!(b.act, Act::Land { .. }) {
        next.y = floor;
        b.vel.y = b.vel.y.max(1.0);
    }
    // Не влетаем в стены: подскакиваем вверх.
    let _ = env;
    b.pos = next;
    b.pitch += ((-b.vel.y / speed.max(1.0)).clamp(-0.5, 0.5) * 0.7 - b.pitch) * (1.0 - (-3.0 * dt).exp());
    // Машет, когда набирает высоту или так велит нрав; планирует — остальное время.
    let t = env.t;
    if t > b.flap_until {
        let climbing = b.vel.y > 0.8 || matches!(b.act, Act::Land { .. });
        let glide = !climbing && b.rng.f() < fl.glide;
        b.flap_until = t + if glide { b.rng.range(1.5, 5.0) } else { b.rng.range(0.6, 2.5) };
        b.flapping = if glide { 0.0 } else { 1.0 };
    }
    b.flap = (b.flap + dt * fl.flap_hz * if b.flapping > 0.5 { 1.0 } else { 0.0 }).fract();
}

/// Поза в полёте: взмах (вниз — крыло прямое, вверх — кисть подогнута), планирование —
/// крылья раскрыты буквой «М» (чайка) или «V» (сип).
fn fly_pose(b: &Bird) -> Vec<Quat> {
    let kind = b.kind;
    let mut p = vec![Quat::IDENTITY; 10];
    let landing = matches!(b.act, Act::Land { .. });
    let (up, sweep_el, sweep_wr, fold) = if b.flapping > 0.5 {
        let ph = b.flap * TAU;
        let amp = match kind {
            Kind::Vulture => 0.45,
            Kind::Pigeon | Kind::Bat => 1.05,
            Kind::Swallow => 0.8,
            _ => 0.75,
        };
        let s = ph.cos(); // 1 — крылья вверху, −1 — внизу
        let upstroke = (ph.sin() < 0.0) as i32 as f32 * (-ph.sin());
        (0.08 + amp * s, 0.15 + 0.35 * upstroke, 0.25 + 0.75 * upstroke, 0.25 * upstroke)
    } else {
        match kind {
            Kind::Vulture => (0.16, 0.0, 0.05, -0.05),
            Kind::Gull => (0.14, 0.12, 0.35, 0.18),
            Kind::Swallow => (0.05, 0.25, 0.65, 0.05),
            _ => (0.10, 0.08, 0.25, 0.05),
        }
    };
    let up = if landing { up + 0.25 } else { up };
    p[bone::SH_L] = Quat::from_rotation_z(-up) * Quat::from_rotation_y(sweep_el * 0.3);
    p[bone::SH_R] = Quat::from_rotation_z(up) * Quat::from_rotation_y(-sweep_el * 0.3);
    p[bone::EL_L] = Quat::from_rotation_y(sweep_el) * Quat::from_rotation_z(fold * 0.5);
    p[bone::EL_R] = Quat::from_rotation_y(-sweep_el) * Quat::from_rotation_z(-fold * 0.5);
    p[bone::WR_L] = Quat::from_rotation_y(sweep_wr) * Quat::from_rotation_z(fold);
    p[bone::WR_R] = Quat::from_rotation_y(-sweep_wr) * Quat::from_rotation_z(-fold);
    // Голова держит горизонт, хвост ловит воздух на вираже и при посадке.
    p[bone::NECK] = Quat::from_rotation_x(-b.pitch * 0.5);
    p[bone::HEAD] = Quat::from_rotation_x(-b.pitch * 0.4) * Quat::from_rotation_z(-b.bank * 0.5);
    p[bone::TAIL] = Quat::from_rotation_x(if landing { -0.35 } else { 0.05 }) * Quat::from_rotation_z(b.bank * 0.3);
    p
}

/// Поза сидя: шея подобрана, голова вертится, иногда клюёт землю.
fn sit_pose(b: &Bird, t: f32) -> Vec<Quat> {
    let mut p = vec![Quat::IDENTITY; 10];
    let (neck_up, head_dn) = match b.kind {
        Kind::Cormorant => (0.95, -0.55),
        Kind::Vulture => (0.45, -0.25),
        Kind::Swallow | Kind::Bat => (0.2, -0.1),
        _ => (0.75, -0.55),
    };
    let breathe = (t * 2.0 + b.slot.x * 4.0).sin() * 0.02;
    let peck = b.peck * ((t * 6.0 + b.slot.z * 3.0).sin() * 0.5 + 0.5).powf(3.0);
    p[bone::NECK] = Quat::from_rotation_x(neck_up - peck * 1.6 + breathe);
    p[bone::HEAD] = Quat::from_rotation_y(b.head_yaw * (1.0 - peck)) * Quat::from_rotation_x(head_dn - peck * 0.4);
    p[bone::TAIL] = Quat::from_rotation_x(0.12 + 0.05 * (t * 0.7 + b.slot.y).sin());
    p
}

// ---------------------------------------------------------------------------------------------
// Море: дельфины и тюлень

#[derive(Component)]
struct SeaBeast {
    kind: Kind,
    index: u32,
    rng: Rng,
    /// Стая (дельфины держатся группой вокруг общего центра; номер стаи — у особи).
    pod: usize,
    slot: Vec3,
    phase: f32,
    period: f32,
    pos: Vec3,
    yaw: f32,
    pitch: f32,
    roll: f32,
    /// Тюлень: где лежит и спугнут ли.
    haul: Option<usize>,
    scared_until: f32,
    swim: f32,
}

impl SeaBeast {
    fn new(kind: Kind, i: u64) -> Self {
        let mut rng = Rng::new(kind as u64 * 7777 + i * 13 + 5);
        SeaBeast {
            kind,
            index: i as u32,
            pod: match kind {
                Kind::Bottlenose => (i % 2) as usize,
                Kind::Common => 2 + (i % 2) as usize,
                _ => 4 + i as usize,
            },
            slot: Vec3::new(rng.range(-6.0, 6.0), 0.0, rng.range(-8.0, 8.0)),
            phase: rng.f(),
            period: rng.range(5.5, 9.0),
            pos: Vec3::new(0.0, -500.0, 0.0),
            yaw: 0.0,
            pitch: 0.0,
            roll: 0.0,
            haul: None,
            scared_until: 0.0,
            swim: rng.f(),
            rng,
        }
    }
}

/// Центр стаи дельфинов: медленно идёт по открытой воде от точки к точке.
#[derive(Clone, Copy)]
struct Pod {
    center: Vec3,
    goal: Vec3,
    heading: f32,
    live: bool,
}

#[derive(Resource, Default)]
struct Pods(Vec<Pod>);

#[allow(clippy::too_many_arguments)]
fn live_sea(
    mut commands: Commands,
    time: Res<Time>,
    cams: Query<(&GlobalTransform, &Camera), With<Camera3d>>,
    players: Query<&GlobalTransform, With<crate::player::LocalPlayer>>,
    sites: Option<Res<AllSites>>,
    pods: Option<ResMut<Pods>>,
    mut beasts: Query<(&mut SeaBeast, &mut Body, &mut Transform, &mut Visibility)>,
) {
    let Some(sites) = sites else { return };
    let Some(mut pods) = pods else {
        commands.insert_resource(Pods(vec![Pod { center: Vec3::new(0.0, -500.0, 0.0), goal: Vec3::ZERO, heading: 0.0, live: false }; 4]));
        return;
    };
    let dt = time.delta_secs().min(0.1);
    if dt <= 0.0 {
        return;
    }
    let t = time.elapsed_secs();
    let Some((cam, fwd)) = cams.iter().find(|(_, c)| c.is_active).or_else(|| cams.iter().next()).map(|(t, _)| (t.translation(), t.forward().as_vec3())) else { return };
    let env = Env { cam, fwd, player: None, hour: 12.0, month: 0, rain: 0.0, t };
    let threat = players.iter().next().map(|t| t.translation()).unwrap_or(cam);
    let demo = demo_spot();
    let open = &sites.0.get(&Kind::Common).map(|s| s.areas.clone()).unwrap_or_default();
    let mut r = Rng::new((t * 10.0) as u64 + 3);
    // Стаи.
    for (i, pod) in pods.0.iter_mut().enumerate() {
        let bubble = Kind::Common.bubble();
        let gone = shot_mode() && !in_shot_within(&env, pod.center, shot_range() * 2.0);
        if !pod.live || gone || pod.center.distance(cam) > bubble * 1.2 {
            pod.live = false;
            let near: Vec<&Area> = open.iter().filter(|a| a.center.distance(cam) < bubble && a.center.distance(cam) > if shot_mode() { 15.0 } else { 120.0 } && in_shot(&env, a.center)).collect();
            if let Some(a) = r.pick(&near) {
                pod.center = a.center;
                pod.goal = a.center;
                pod.live = true;
            }
            continue;
        }
        if pod.center.distance(pod.goal) < 20.0 {
            let near: Vec<&Area> = open.iter().filter(|a| a.center.distance(pod.center) < 260.0).collect();
            if let Some(a) = r.pick(&near) {
                pod.goal = a.center + Vec3::new(r.range(-40.0, 40.0), 0.0, r.range(-40.0, 40.0));
            }
        }
        let to = pod.goal - pod.center;
        let want = (-to.x).atan2(-to.z);
        let mut d = want - pod.heading;
        d = (d + PI).rem_euclid(TAU) - PI;
        pod.heading += d.clamp(-0.3 * dt, 0.3 * dt);
        let speed = if i < 2 { 2.6 } else { 3.4 };
        let step = Quat::from_rotation_y(pod.heading) * Vec3::NEG_Z * speed * dt;
        let next = pod.center + step;
        if crate::water::is_water(next.x, next.z) && WATER_Y - crate::level::ground_y(next.x, next.z) > 4.0 {
            pod.center = next;
        } else {
            pod.goal = pod.center - step * 200.0;
        }
    }
    let seals = sites.0.get(&Kind::Seal).map(|s| &s.perches);
    // Занятые камни: два тюленя на одном месте не лежат.
    let mut taken: Vec<usize> = beasts.iter().filter_map(|b| b.0.haul).collect();
    if std::env::var("MRPG_FAUNA_LOG").is_ok() && (t % 5.0) < time.delta_secs() {
        let p: Vec<(bool, Vec3)> = pods.0.iter().map(|p| (p.live, p.center)).collect();
        let b: Vec<(Kind, Option<usize>, f32, Vec3, bool)> = beasts.iter().filter(|b| b.0.index == 0 || b.0.kind == Kind::Seal).map(|b| (b.0.kind, b.0.haul, b.0.swim, b.0.pos, *b.3 != Visibility::Hidden)).collect();
        info!("море у {cam}: стаи {p:?}; звери {b:?}");
    }
    for (mut s, mut body, mut tf, mut vis) in &mut beasts {
        if let Some(d) = demo {
            demo_sea(&mut s, &mut body, &mut tf, &mut vis, d, t);
            continue;
        }
        let pose;
        if s.kind == Kind::Seal {
            let Some(spots) = seals.filter(|v| !v.is_empty()) else {
                vis.set_if_neq(Visibility::Hidden);
                continue;
            };
            let gone = shot_mode() && s.haul.is_some_and(|h| !in_shot_within(&env, spots[h].pos, shot_range() * 2.0));
            if s.haul.is_none() || gone || spots[s.haul.unwrap()].pos.distance(cam) > Kind::Seal.bubble() * 1.2 {
                // Тюлени редки: на ближних к камере камнях, и то не всегда.
                if let Some(h) = s.haul {
                    taken.retain(|&x| x != h);
                }
                let near: Vec<usize> = (0..spots.len()).filter(|&i| !taken.contains(&i) && spots[i].pos.distance(cam) < Kind::Seal.bubble() && spots[i].pos.distance(cam) > if shot_mode() { 8.0 } else { 60.0 } && in_shot(&env, spots[i].pos)).collect();
                s.haul = s.rng.pick(&near).copied().filter(|_| shot_mode() || s.rng.f() < 0.7);
                taken.extend(s.haul);
                if s.haul.is_none() {
                    vis.set_if_neq(Visibility::Hidden);
                    continue;
                }
            }
            let spot = spots[s.haul.unwrap()].pos;
            // Голова к воде: смотрит туда, где ниже.
            let mut best = (0.0, f32::INFINITY);
            for k in 0..12 {
                let a = k as f32 / 12.0 * TAU;
                let y = crate::level::ground_y(spot.x - a.sin() * 3.0, spot.z - a.cos() * 3.0);
                if y < best.1 {
                    best = (a, y);
                }
            }
            if spot.distance(threat) < Kind::Seal.flight().flee && t > s.scared_until {
                s.scared_until = t + 90.0;
            }
            let scared = t < s.scared_until;
            if scared {
                // Сползает в воду и уходит на глубину.
                s.swim = (s.swim + dt * 0.35).min(1.0);
            } else {
                s.swim = (s.swim - dt * 0.05).max(0.0);
            }
            let dir = Quat::from_rotation_y(best.0) * Vec3::NEG_Z;
            let p = spot + dir * (s.swim * 6.0);
            let ground = crate::level::ground_y(p.x, p.z);
            let y = if s.swim > 0.4 { (WATER_Y - 0.9 * (s.swim - 0.4) / 0.6 * 2.0).min(ground.max(WATER_Y - 2.0) + 0.2) } else { ground + 0.03 };
            s.pos = Vec3::new(p.x, y, p.z);
            s.yaw = best.0 + 0.4 * (s.haul.unwrap() as f32).sin();
            tf.translation = s.pos;
            tf.rotation = Quat::from_rotation_y(s.yaw) * Quat::from_rotation_x(-0.05) * Quat::from_rotation_z(if s.swim < 0.2 { 0.35 * (s.haul.unwrap() as f32 * 1.7).sin() } else { 0.0 });
            let hidden = s.swim > 0.95;
            vis.set_if_neq(if hidden { Visibility::Hidden } else { Visibility::Inherited });
            pose = seal_pose(&s, t);
        } else {
            let pod = pods.0[s.pod.min(3)];
            if !pod.live {
                vis.set_if_neq(Visibility::Hidden);
                continue;
            }
            let rot = Quat::from_rotation_y(pod.heading);
            // Цикл: под водой — вынырнуть дугой — вдох — уйти вниз; изредка белобочка прыгает.
            let u = ((t / s.period) + s.phase).fract();
            let jump = s.kind == Kind::Common && ((t / s.period + s.phase).floor() as u64 + s.pod as u64 * 3).is_multiple_of(5);
            let (depth, slope) = surface_arc(u, jump);
            let base = pod.center + rot * s.slot;
            let fwd = rot * Vec3::NEG_Z;
            s.pos = Vec3::new(base.x, WATER_Y + depth, base.z) + fwd * (u * 4.0);
            s.yaw = pod.heading;
            s.pitch = slope;
            s.roll = 0.15 * (t * 0.4 + s.slot.x).sin();
            tf.translation = s.pos;
            tf.rotation = Quat::from_rotation_y(s.yaw) * Quat::from_rotation_x(s.pitch) * Quat::from_rotation_z(s.roll);
            vis.set_if_neq(if depth > -3.5 { Visibility::Inherited } else { Visibility::Hidden });
            pose = dolphin_pose(&s, t, depth);
        }
        if body.pose != pose {
            body.pose = pose;
        }
    }
}

/// Глубина спины (м, от поверхности) и наклон тела на доле цикла `u`.
fn surface_arc(u: f32, jump: bool) -> (f32, f32) {
    // 0..0.62 — под водой; 0.62..0.9 — дуга: нос выходит, спина с плавником катится над водой, хвост уходит.
    if u < 0.62 {
        let k = u / 0.62;
        return (-1.6 - 0.8 * (k * PI).sin(), 0.06 * (k * TAU).cos());
    }
    let k = (u - 0.62) / 0.28;
    if k >= 1.0 {
        return (-1.6, -0.25 * (1.0 - (u - 0.9) / 0.1));
    }
    let h = if jump { 1.9 } else { 0.25 };
    let depth = -1.6 + (1.6 + h) * (k * PI).sin();
    // Наклон по касательной к дуге: вверх носом при выходе, вниз — при уходе.
    let slope = ((k * PI).cos() * (1.6 + h) * PI / 6.0).atan() * 0.9;
    (depth, slope)
}

/// Дельфин: хвост бьёт вверх-вниз волной от середины к лопастям.
fn dolphin_pose(s: &SeaBeast, t: f32, depth: f32) -> Vec<Quat> {
    let mut p = vec![Quat::IDENTITY; 5];
    let beat = if depth < -0.4 { 1.0 } else { 0.35 };
    let w = t * 2.6 + s.phase * TAU;
    p[1] = Quat::from_rotation_x(0.04 * (w - 0.6).sin() * beat);
    p[2] = Quat::from_rotation_x(0.10 * w.sin() * beat);
    p[3] = Quat::from_rotation_x(0.16 * (w - 0.9).sin() * beat);
    p[4] = Quat::from_rotation_x(0.26 * (w - 1.8).sin() * beat);
    p
}

/// Тюлень: лежит, дышит, иногда поднимает голову и шевелит ластами.
fn seal_pose(s: &SeaBeast, t: f32) -> Vec<Quat> {
    let mut p = vec![Quat::IDENTITY; 6];
    let look = ((t * 0.11 + s.phase * 9.0).sin() * 0.5 + 0.5).powf(4.0);
    let alert = if t < s.scared_until { 1.0 } else { look };
    let breathe = (t * 0.9 + s.phase).sin() * 0.03;
    p[1] = Quat::from_rotation_x(0.10 * alert + breathe);
    p[2] = Quat::from_rotation_x(0.35 * alert) * Quat::from_rotation_y(0.4 * (t * 0.2 + s.phase * 3.0).sin() * alert);
    p[3] = Quat::from_rotation_x(-0.2 * alert);
    p[4] = Quat::from_rotation_x(0.05 * alert);
    p[5] = Quat::from_rotation_x(0.25 * alert + 0.1 * (t * 0.7).sin()) * Quat::from_rotation_y(0.15 * (t * 0.5 + s.phase).sin());
    if s.swim > 0.3 {
        let w = t * 3.0;
        p[4] = Quat::from_rotation_y(0.15 * w.sin());
        p[5] = Quat::from_rotation_y(0.45 * (w - 1.0).sin());
    }
    p
}

// ---------------------------------------------------------------------------------------------
// Смотрины для снимков: `MRPG_FAUNA_DEMO=x,y,z,yaw` — все звери в ряд перед этой точкой
// (сидят, летят на месте, плывут), чтобы разглядеть модели вблизи.

fn demo_spot() -> Option<Vec4> {
    static SPOT: std::sync::OnceLock<Option<Vec4>> = std::sync::OnceLock::new();
    *SPOT.get_or_init(|| {
        // «@место,dx,dz,поворот» — от точки из `places()`, или «x,y,z,поворот».
        let s = std::env::var("MRPG_FAUNA_DEMO").ok()?;
        if let Some(rest) = s.strip_prefix('@') {
            let t: Vec<&str> = rest.split(',').map(str::trim).collect();
            let p = crate::level::place_pos(t[0])?;
            let d: Vec<f32> = t[1..].iter().filter_map(|v| v.parse().ok()).collect();
            let q = p + Vec3::new(d.first().copied().unwrap_or(0.0), 0.0, d.get(1).copied().unwrap_or(0.0));
            info!("смотрины живности у {q}");
            return Some(Vec4::new(q.x, crate::level::ground_y(q.x, q.z), q.z, d.get(2).copied().unwrap_or(0.0)));
        }
        let v: Vec<f32> = s.split(',').filter_map(|s| s.trim().parse().ok()).collect();
        (v.len() >= 3).then(|| Vec4::new(v[0], v[1], v[2], v.get(3).copied().unwrap_or(0.0)))
    })
}

fn demo_bird(b: &mut Bird, body: &mut Body, tf: &mut Transform, vis: &mut Visibility, d: Vec4, env: &Env) {
    // Первая особь вида сидит, вторая летит над ней, остальные спрятаны.
    if b.index > 1 {
        *vis = Visibility::Hidden;
        return;
    }
    let flying = b.index == 1;
    let rot = Quat::from_rotation_y(d.w);
    let base = Vec3::new(d.x, d.y, d.z) + rot * Vec3::new(demo_slot(b.kind) - 3.2, 0.0, 0.0);
    let g = ground_or_water(base.x, base.z);
    let fl = b.kind.flight();
    tf.translation = if flying { base + Vec3::Y * (1.1 + fl.span * 0.3) + rot * Vec3::Z * 1.5 } else { Vec3::new(base.x, g + fl.sit_h, base.z) };
    b.yaw = d.w + FRAC_PI_2 + if flying { 0.6 } else { 0.3 };
    tf.rotation = Quat::from_rotation_y(b.yaw);
    b.act = if flying { Act::Roam { area: 0, until: 1e9, dir: 1.0 } } else { Act::Sit { perch: 0, until: 1e9 } };
    b.flapping = if flying && !matches!(b.kind, Kind::Vulture | Kind::Gull) { 1.0 } else { 0.0 };
    b.flap = (env.t * fl.flap_hz * 0.25).fract();
    b.head_yaw = 0.4 * (env.t * 0.5).sin();
    *vis = Visibility::Inherited;
    body.sitting = !flying;
    body.pose = if flying { fly_pose(b) } else { sit_pose(b, env.t) };
}

/// Место вида в ряду смотрин (м вдоль ряда).
fn demo_slot(kind: Kind) -> f32 {
    match kind {
        Kind::Gull => 0.0,
        Kind::Cormorant => 1.2,
        Kind::Crow => 2.2,
        Kind::Jackdaw => 3.0,
        Kind::Pigeon => 3.7,
        Kind::Swallow => 4.2,
        Kind::Vulture => 5.4,
        Kind::Bat => 6.4,
        _ => 0.0,
    }
}

fn demo_sea(s: &mut SeaBeast, body: &mut Body, tf: &mut Transform, vis: &mut Visibility, d: Vec4, t: f32) {
    if s.index > 0 {
        *vis = Visibility::Hidden;
        return;
    }
    let rot = Quat::from_rotation_y(d.w);
    let along = match s.kind {
        Kind::Bottlenose => -1.0,
        Kind::Common => 2.6,
        _ => 6.8,
    };
    let base = Vec3::new(d.x, d.y, d.z) + rot * Vec3::new(along, 0.0, 4.5);
    let g = crate::level::ground_y(base.x, base.z);
    let turn = Quat::from_rotation_y(d.w + FRAC_PI_2 + 0.3);
    *vis = Visibility::Inherited;
    if g < WATER_Y - 1.0 {
        // Смотрины в море: афалина катится спиной над водой, белобочка в прыжке, тюлень лежит на воде.
        if s.kind == Kind::Seal {
            tf.translation = Vec3::new(base.x, WATER_Y - 0.22, base.z);
            tf.rotation = turn;
            body.pose = seal_pose(s, t);
            return;
        }
        let (depth, slope) = if s.kind == Kind::Common { surface_arc(0.77, true) } else { surface_arc(0.75, false) };
        tf.translation = Vec3::new(base.x, WATER_Y + depth, base.z);
        tf.rotation = turn * Quat::from_rotation_x(slope);
        body.pose = dolphin_pose(s, t, depth);
        return;
    }
    tf.translation = Vec3::new(base.x, g + if s.kind == Kind::Seal { 0.03 } else { 0.55 }, base.z);
    tf.rotation = turn;
    body.pose = if s.kind == Kind::Seal { seal_pose(s, t) } else { dolphin_pose(s, t, -1.0) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_has_every_kind() {
        let glb = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/models/fauna.glb")).expect("нет fauna.glb");
        let n = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
        let json = std::str::from_utf8(&glb[20..20 + n]).unwrap();
        for kind in Kind::ALL {
            if kind.is_bird() {
                assert!(json.contains(&format!("\"{}.fly\"", kind.key())), "нет {}.fly", kind.key());
                assert!(json.contains(&format!("\"{}.sit\"", kind.key())), "нет {}.sit", kind.key());
            } else {
                assert!(json.contains(&format!("\"{}\"", kind.key())), "нет {}", kind.key());
            }
        }
    }

    /// Модели из файла: (имя, материал, меш).
    fn parts() -> Vec<(String, String, Mesh)> {
        crate::person_lod::stats::person_meshes("assets/models/fauna.glb")
    }

    fn triangles(m: &Mesh) -> usize {
        m.indices().unwrap().len() / 3
    }

    /// У каждого зверя после склейки — тело и глаза, и ни одна вершина не потерялась.
    #[test]
    fn parts_merge_into_body_and_eyes() {
        let parts = parts();
        let mut names: Vec<&str> = parts.iter().map(|p| p.0.as_str()).collect();
        names.dedup();
        assert_eq!(names.len(), 8 * 2 + 3);
        for name in names {
            let of: Vec<(&str, &Mesh)> = parts.iter().filter(|p| p.0 == name).map(|p| (p.1.as_str(), &p.2)).collect();
            let whole = by_material(&of);
            assert_eq!(whole.len(), 2, "{name}: {:?}", whole.iter().map(|w| w.0).collect::<Vec<_>>());
            assert_eq!(whole.iter().map(|w| triangles(&w.1)).sum::<usize>(), of.iter().map(|p| triangles(p.1)).sum::<usize>());
            assert_eq!(whole.iter().map(|w| w.1.count_vertices()).sum::<usize>(), of.iter().map(|p| p.1.count_vertices()).sum::<usize>());
            for (mat, mesh, size) in &whole {
                assert!(mesh.attributes().all(|(_, v)| v.len() == mesh.count_vertices()), "{name} {mat}");
                assert!(mesh.indices().unwrap().iter().all(|i| i < mesh.count_vertices()));
                // Глаз — до пары десятков метров, тело — докуда виден зверь.
                assert_eq!(mat.contains("eye"), *size < 0.05, "{name} {mat}: {size} м");
            }
        }
    }

    /// Вдали звери легки: за сорок метров (допуск 32 мм) у птицы — сотня треугольников вместо четырёх
    /// тысяч; дельфин больше человека, и ему нужно больше.
    #[test]
    fn far_animals_are_light() {
        let parts = parts();
        for (name, kind) in [("swallow.fly", Kind::Swallow), ("pigeon.sit", Kind::Pigeon), ("gull.fly", Kind::Gull), ("bottlenose", Kind::Bottlenose)] {
            let of: Vec<(&str, &Mesh)> = parts.iter().filter(|p| p.0 == name).map(|p| (p.1.as_str(), &p.2)).collect();
            let (_, body, _) = by_material(&of).into_iter().find(|w| !w.0.contains("eye")).unwrap();
            // Кости — по весам: место сустава здесь неважно, важно, что позы их сгибают.
            let rest = vec![Vec3::new(0.05, 0.0, 0.02); parents(kind).len()];
            use crate::person_lod::{ERRORS, Shape, build};
            let steps = build(&body, 0..ERRORS.len(), Shape::Solid, &sample_poses(parents(kind), &rest));
            println!("{name}: {} → {:?}", triangles(&body), steps.iter().map(|s| (ERRORS[s.0 as usize], s.2)).collect::<Vec<_>>());
            let far = steps.iter().rev().find(|s| ERRORS[s.0 as usize] <= 0.032).map_or(triangles(&body), |s| s.2);
            let times = if kind.is_bird() { 20 } else { 3 };
            assert!(far * times < triangles(&body), "{name}: 32 мм — {far} из {}", triangles(&body));
        }
    }

    #[test]
    fn sites_exist_for_every_kind() {
        let sites = build_sites(None);
        assert!(sites[&Kind::Gull].areas.len() > 20 && sites[&Kind::Gull].perches.len() > 20);
        assert!(sites[&Kind::Cormorant].perches.len() > 5);
        assert!(sites[&Kind::Crow].perches.len() > 20);
        assert!(sites[&Kind::Pigeon].perches.len() > 20);
        assert!(!sites[&Kind::Vulture].areas.is_empty());
        assert!(sites[&Kind::Common].areas.len() > 10, "{}", sites[&Kind::Common].areas.len());
        assert!(!sites[&Kind::Seal].perches.is_empty(), "тюленю негде лежать");
        // Морские места — в воде, берег — на суше.
        for a in &sites[&Kind::Common].areas {
            assert!(crate::water::is_water(a.center.x, a.center.z));
        }
        for p in &sites[&Kind::Seal].perches {
            assert!(!crate::water::is_water(p.pos.x, p.pos.z));
        }
    }

    #[test]
    fn high_birds_cast_no_shadow() {
        // Сидящая ворона и чайка над самой водой — с тенью; ворона над крышами и парящий сип — без.
        assert!(casts_shadow(Kind::Crow, true, 0.0));
        assert!(casts_shadow(Kind::Gull, false, 3.0));
        assert!(!casts_shadow(Kind::Crow, false, 20.0));
        assert!(!casts_shadow(Kind::Vulture, false, 70.0));
    }

    #[test]
    fn seasons_and_hours() {
        // Ласточки летом есть, зимой нет; сипы ночью не летают; мыши — только в сумерках.
        assert!(active(Kind::Swallow, 12.0, 0, 0.0));
        assert!(!active(Kind::Swallow, 12.0, 4, 0.0));
        assert!(!active(Kind::Vulture, 23.0, 0, 0.0));
        assert!(active(Kind::Bat, 21.0, 0, 0.0));
        assert!(!active(Kind::Bat, 12.0, 0, 0.0));
    }

    #[test]
    fn dolphin_arc_breaks_the_surface() {
        let top = (0..100).map(|i| surface_arc(i as f32 / 100.0, false).0).fold(f32::MIN, f32::max);
        assert!(top > 0.0 && top < 0.5, "{top}");
        let jump = (0..100).map(|i| surface_arc(i as f32 / 100.0, true).0).fold(f32::MIN, f32::max);
        assert!(jump > 1.2);
    }

    #[test]
    #[ignore]
    fn print_pigeons_at_agora() {
        let sites = build_sites(None);
        let s = &sites[&Kind::Pigeon];
        let cam = Vec3::new(172.0, 1.2, -26.0);
        let fwd = (Vec3::new(176.0, 0.1, -22.0) - cam).normalize();
        let mut birds: Vec<Bird> = (0..24).map(|i| Bird::new(Kind::Pigeon, i)).collect();
        let mut env = Env { cam, fwd, player: None, hour: 10.0, month: 0, rain: 0.0, t: 0.0 };
        for i in 0..300 {
            env.t = i as f32 * 0.1;
            for b in birds.iter_mut() {
                step_bird(b, s, &env, 0.1);
            }
            if i % 50 == 0 {
                println!("t={} {:?}", env.t, birds.iter().filter(|b| !matches!(b.act, Act::Away)).map(|b| (b.pos, b.act)).take(5).collect::<Vec<_>>());
            }
        }
    }

    #[test]
    fn birds_find_their_way() {
        // Чайка у порта: появляется, летает, садится и не уходит под землю.
        let sites = build_sites(None);
        let s = &sites[&Kind::Gull];
        let cam = s.areas[0].center + Vec3::Y * 10.0;
        let mut b = Bird::new(Kind::Gull, 1);
        let mut env = Env { cam, fwd: Vec3::NEG_Z, player: None, hour: 10.0, month: 0, rain: 0.0, t: 0.0 };
        let mut seen = false;
        for i in 0..4000 {
            env.t = i as f32 * 0.05;
            step_bird(&mut b, s, &env, 0.05);
            if !matches!(b.act, Act::Away) {
                seen = true;
                assert!(b.pos.is_finite());
                if !matches!(b.act, Act::Sit { .. }) {
                    assert!(b.pos.y > ground_or_water(b.pos.x, b.pos.z) - 0.5, "{:?} {}", b.act, b.pos);
                }
            }
        }
        assert!(seen);
    }
}

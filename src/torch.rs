//! Факелы: огонь (пламя, ореол в воздухе, дымок, искры, тлеющая голова), живой свет
//! с тенями у ближних, факел в левой руке от первого лица с анимациями и факелы в руках
//! других игроков и ночных жителей. Настенные факелы города и цитадели горят тем же огнём.
//!
//! Огонь вешается на сущность-«гнездо» с [`TorchFire`]: начало координат — верх головы
//! факела. Билборды огня (пламя, ореол, дым) разворачиваются к камере уже после расчёта
//! мировых положений (PostUpdate), иначе от первого лица пламя отставало бы от факела на кадр.
//!
//! Свет: у каждого факела свой `PointLight` ([`TorchLight`]), он мерцает по шуму и чуть
//! дрожит (тени «дышат»). Тени дают только ближние факелы — сколько, решают настройки теней;
//! дальние гаснут для видеокарты, как и прочие светильники.
//!
//! Сервер (torch_server.rs) держит, горит ли факел и сколько ему осталось: факел в левой
//! руке — горящий факел.

use crate::daylight::CurrentMood;
use crate::fight::LocalFighter;
use crate::items::ItemBaseId;
use crate::player::{LocalPlayer, PlayerCamera};
use bevy::asset::{RenderAssetUsages, embedded_asset};
use bevy::light::{NotShadowCaster, NotShadowReceiver};
use bevy::mesh::{Indices, MeshTag, PrimitiveTopology};
use bevy::prelude::*;
use bevy::render::render_resource::AsBindGroup;
use bevy::shader::ShaderRef;
use bevy::transform::TransformSystems;
use bevy::world_serialization::WorldAssetRoot;
use std::f32::consts::TAU;

pub const TORCH: &str = "Факел";
pub const BURNT: &str = "Догоревший факел";
pub const FIRE_STEEL: &str = "Огниво";

/// Вид предмета «Факел».
pub fn torch_base() -> Option<ItemBaseId> {
    static ID: std::sync::OnceLock<Option<ItemBaseId>> = std::sync::OnceLock::new();
    *ID.get_or_init(|| ItemBaseId::find(TORCH))
}

/// Горит ли в левой руке факел (по видимым вещам бойца).
pub fn holds_torch(gear: &crate::gear_look::Gear) -> bool {
    gear.off_hand.is_some() && gear.off_hand == torch_base().map(|b| b.0)
}

/// Где на модели факела кулак: столько от торца древка, м.
const GRIP_FROM_BUTT: f32 = 0.13;
/// Верх головы над кулаком (вдоль древка), м: туда ставится огонь.
pub const HEAD_ABOVE_GRIP: f32 = 0.405;

/// Модель факела в руке: кулак в начале координат, голова по +Y.
pub fn model_in_hand() -> Transform {
    let Some(base) = torch_base() else { return Transform::IDENTITY };
    let mut t = crate::worn::place(base, Some(GRIP_FROM_BUTT), Vec3::ZERO, Quat::IDENTITY);
    let [x, y] = crate::icons::grip_axis_offset(base);
    t.translation -= t.rotation * Vec3::new(x, y, 0.0);
    t
}

pub struct TorchPlugin;

impl Plugin for TorchPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "shaders/torch_fire.wesl");
        app.add_plugins(MaterialPlugin::<TorchFireMaterial>::default())
            .init_resource::<ViewTorchGrip>()
            .init_resource::<ViewTorchState>()
            .add_systems(Startup, setup_fire_kit)
            .add_systems(
                Update,
                (
                    attach_fire,
                    spawn_view_torch,
                    animate_view_torch.after(crate::player::PlayerMoveSet).before(crate::fight::FightSet),
                    remote_torches,
                    drive_fire,
                    flicker_torch_lights,
                    budget_torch_lights,
                    spawn_embers,
                    update_embers,
                    fire_mood,
                    torch_sounds,
                    debug_view_torch.run_if(crate::settings::env_flag("MRPG_TORCH_DEBUG")),
                    torch_npc_shots.run_if(crate::settings::env_flag("MRPG_TORCH_NPC_SHOTS")),
                    debug_rig_parts.run_if(crate::settings::env_flag("MRPG_RIG_DEBUG")),
                    torch_shots.run_if(crate::settings::env_flag("MRPG_TORCH_SHOTS")).before(animate_view_torch).after(crate::player::PlayerMoveSet),
                ),
            )
            .add_systems(PostUpdate, orient_fire.after(TransformSystems::Propagate));
    }
}

// ---------------------------------------------------------------------------------------------
// Материал огня
// ---------------------------------------------------------------------------------------------

#[derive(Asset, TypePath, AsBindGroup, Debug, Clone, Default)]
pub struct TorchFireMaterial {
    /// x — ночь, y — дождь, w — режим (0 пламя, 1 ореол, 2 дым, 3 искра, 4 угли).
    #[uniform(0)]
    pub params: Vec4,
}

impl Material for TorchFireMaterial {
    fn fragment_shader() -> ShaderRef {
        "embedded://medieval_rpg/shaders/torch_fire.wesl".into()
    }
    fn alpha_mode(&self) -> AlphaMode {
        if self.params.w == 2.0 { AlphaMode::Blend } else { AlphaMode::Add }
    }
    fn specialize(
        _pipeline: &bevy::pbr::MaterialPipeline,
        descriptor: &mut bevy::render::render_resource::RenderPipelineDescriptor,
        _layout: &bevy::mesh::MeshVertexBufferLayoutRef,
        _key: bevy::pbr::MaterialPipelineKey<Self>,
    ) -> Result<(), bevy::render::render_resource::SpecializedMeshPipelineError> {
        descriptor.primitive.cull_mode = None;
        Ok(())
    }
}

#[derive(Resource)]
struct FireKit {
    /// Прямоугольник 1×1, низ у y = −0.08 (пламя обнимает голову), ось вверх — +Y.
    flame_mesh: Handle<Mesh>,
    /// Квадрат 1×1 по центру (ореол, искра).
    quad_mesh: Handle<Mesh>,
    /// Столб дыма 1×1, низ у y = 0.
    smoke_mesh: Handle<Mesh>,
    /// Оболочка тлеющей головы (труба вокруг верха факела).
    coal_mesh: Handle<Mesh>,
    mats: [Handle<TorchFireMaterial>; 5],
}

const FLAME: usize = 0;
const HALO: usize = 1;
const SMOKE: usize = 2;
const EMBER: usize = 3;
const COALS: usize = 4;

fn quad(y0: f32, y1: f32) -> Mesh {
    let pos = vec![[-0.5, y0, 0.0], [0.5, y0, 0.0], [0.5, y1, 0.0], [-0.5, y1, 0.0]];
    let uv = vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
    Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default())
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, pos)
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0, 0.0, 1.0]; 4])
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uv)
        .with_inserted_indices(Indices::U32(vec![0, 1, 2, 0, 2, 3]))
}

/// Тлеющая голова: труба радиуса чуть больше обмотки от `z0` до `z1` над кулаком,
/// сверху стянутая к лучине. UV: x — по кругу, y — снизу вверх.
fn coal_shell() -> Mesh {
    let (segs, rings) = (28usize, 6usize);
    let mut pos = Vec::new();
    let mut nrm = Vec::new();
    let mut uv = Vec::new();
    for r in 0..=rings {
        let v = r as f32 / rings as f32;
        // Ниже верха на 7 см; у верха сужается (обгоревший край).
        let y = -0.075 + 0.08 * v;
        let rad = 0.0335 * (1.0 - 0.55 * v * v) + 0.0012;
        for s in 0..=segs {
            let a = s as f32 / segs as f32 * TAU;
            let d = Vec3::new(a.cos(), 0.0, a.sin());
            pos.push((d * rad + Vec3::Y * y).to_array());
            nrm.push(d.to_array());
            uv.push([s as f32 / segs as f32, v]);
        }
    }
    let mut idx = Vec::new();
    let w = segs as u32 + 1;
    for r in 0..rings as u32 {
        for s in 0..segs as u32 {
            let (a, b, c, d) = (r * w + s, r * w + s + 1, (r + 1) * w + s, (r + 1) * w + s + 1);
            idx.extend_from_slice(&[a, c, b, b, c, d]);
        }
    }
    Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default())
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, pos)
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, nrm)
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uv)
        .with_inserted_indices(Indices::U32(idx))
}

fn setup_fire_kit(mut commands: Commands, mut meshes: ResMut<Assets<Mesh>>, mut mats: ResMut<Assets<TorchFireMaterial>>) {
    let mut m = |mode: usize| mats.add(TorchFireMaterial { params: Vec4::new(1.0, 0.0, 0.0, mode as f32) });
    let kit = FireKit {
        flame_mesh: meshes.add(quad(-0.08, 0.92)),
        quad_mesh: meshes.add(quad(-0.5, 0.5)),
        smoke_mesh: meshes.add(quad(0.0, 1.0)),
        coal_mesh: meshes.add(coal_shell()),
        mats: [m(FLAME), m(HALO), m(SMOKE), m(EMBER), m(COALS)],
    };
    commands.insert_resource(kit);
}

/// Ночь и дождь — общие для всего огня (ореол ярче ночью, в дождь пламя ниже, дыма больше).
fn fire_mood(mood: Option<Res<CurrentMood>>, kit: Option<Res<FireKit>>, mut mats: ResMut<Assets<TorchFireMaterial>>, mut shown: Local<Vec2>) {
    let (Some(mood), Some(kit)) = (mood, kit) else { return };
    let want = Vec2::new(mood.0.night, mood.0.rain);
    if want.distance(*shown) < 0.02 {
        return;
    }
    *shown = want;
    for h in &kit.mats {
        if let Some(mut m) = mats.get_mut(h) {
            m.params.x = want.x;
            m.params.y = want.y;
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Огонь на гнезде
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FireKind {
    /// Факел в руке жителя или другого игрока.
    Hand,
    /// Свой факел от первого лица.
    View,
    /// Факел в железной скобе на стене или на столбе.
    Wall,
}

/// Огонь факела. Вешается на гнездо (верх головы факела).
#[derive(Component, Clone, Copy, Debug)]
pub struct TorchFire {
    pub kind: FireKind,
    /// Горит ли (разгорается до 1 или гаснет до 0).
    pub burning: bool,
    /// Насколько разгорелся сейчас (0..1).
    pub lit: f32,
    /// Сникает: под конец факел чадит и пламя мельче (0..1, 1 — полная сила).
    pub fuel: f32,
    seed: u16,
    /// Сколько искр «должно» вылететь (дробная часть копится).
    ember_debt: f32,
    /// Куда отодвинут свет от гнезда (у настенного — от стены).
    light_off: Vec3,
    /// Настенный: ось древка в скобе (модель факела ставится под огнём).
    holder_axis: Option<Vec3>,
}

impl TorchFire {
    pub fn new(kind: FireKind, seed: u32) -> Self {
        let lit = if kind == FireKind::Wall { 1.0 } else { 0.0 };
        TorchFire { kind, burning: true, lit, fuel: 1.0, seed: (seed.wrapping_mul(2654435761) >> 16) as u16, ember_debt: 0.0, light_off: Vec3::ZERO, holder_axis: None }
    }
    pub fn with_light_offset(mut self, off: Vec3) -> Self {
        self.light_off = off;
        self
    }
    /// Настенный факел в скобе: древко по `axis`, голова — в гнезде.
    pub fn in_holder(mut self, axis: Vec3) -> Self {
        self.holder_axis = Some(axis.normalize_or(Vec3::Y));
        self
    }
    fn power(&self) -> f32 {
        self.lit * (0.45 + 0.55 * self.fuel)
    }
}

/// Часть огня: что это и прошлое мировое положение (скорость — для наклона пламени).
#[derive(Component)]
struct FirePart {
    what: usize,
    size: Vec2,
    last: Option<Vec3>,
    lean: Vec3,
}

/// Свет факела: сила, дальность, место покоя (свет чуть дрожит вокруг него).
#[derive(Component)]
pub struct TorchLight {
    base: f32,
    phase: f32,
    rest: Vec3,
    own: bool,
    /// Подсветка без тени рядом с главным светом: тени от факела тёплые и мягкие, а не
    /// чёрно-синие провалы с ночным небом внутри.
    fill: bool,
}

/// Сила света факела (люмены) и дальность, м.
const HAND_LM: f32 = 60_000.0;
const HAND_RANGE: f32 = 13.0;
/// Свой факел ярче: тёплый круг на мостовой метров на 6–8 вокруг.
const VIEW_LM: f32 = 110_000.0;
const VIEW_RANGE: f32 = 17.0;
const WALL_LM: f32 = 62_000.0;
const WALL_RANGE: f32 = 14.0;
/// Доля подсветки без тени, пока у главного света есть тень (без тени весь свет у главного).
const FILL_SHARE: f32 = 0.3;

fn attach_fire(mut commands: Commands, kit: Option<Res<FireKit>>, models: Option<Res<crate::icons::ItemModels>>, added: Query<(Entity, &TorchFire), Added<TorchFire>>) {
    let (Some(kit), Some(models)) = (kit, models) else { return };
    for (e, fire) in &added {
        // Настенный: сам факел в скобе (голова — у гнезда), без тени от своего же огня.
        if let (Some(axis), Some(base)) = (fire.holder_axis, torch_base()) {
            let rot = Quat::from_rotation_arc(Vec3::Y, axis);
            commands.entity(e).with_children(|c| {
                c.spawn((Transform::from_translation(-axis * HEAD_ABOVE_GRIP).with_rotation(rot), Visibility::default(), crate::self_body::Shade::NoShadow)).with_children(|m| {
                    m.spawn((WorldAssetRoot(models.get(base)), model_in_hand()));
                });
            });
        }
        let wall = fire.kind == FireKind::Wall;
        let s = if wall { 1.25 } else { 1.0 };
        let tag = |what: usize| MeshTag::new(fire.seed as u32 | (((fire.power() * 127.5) as u32).min(255) << 16) | ((what as u32) << 24));
        commands.entity(e).with_children(|c| {
            let mut part = |mesh: &Handle<Mesh>, what: usize, size: Vec2, at: Vec3| {
                c.spawn((
                    Mesh3d(mesh.clone()),
                    MeshMaterial3d(kit.mats[what].clone()),
                    Transform::from_translation(at).with_scale(size.extend(1.0)),
                    FirePart { what, size, last: None, lean: Vec3::ZERO },
                    tag(what),
                    NotShadowCaster,
                    NotShadowReceiver,
                ));
            };
            part(&kit.flame_mesh, FLAME, Vec2::new(0.2, 0.36) * s, Vec3::ZERO);
            part(&kit.quad_mesh, HALO, Vec2::splat(1.5 * s), Vec3::Y * 0.12);
            part(&kit.smoke_mesh, SMOKE, Vec2::new(0.38, 1.5) * s, Vec3::Y * 0.22);
            if !wall || fire.holder_axis.is_some() {
                c.spawn((
                    Mesh3d(kit.coal_mesh.clone()),
                    MeshMaterial3d(kit.mats[COALS].clone()),
                    Transform::from_rotation(fire.holder_axis.map_or(Quat::IDENTITY, |a| Quat::from_rotation_arc(Vec3::Y, a))),
                    FirePart { what: COALS, size: Vec2::ONE, last: None, lean: Vec3::ZERO },
                    tag(COALS),
                    NotShadowCaster,
                    NotShadowReceiver,
                ));
            }
            // Свет чуть выше пламени (у настенного — отодвинут от стены самим гнездом).
            let own = fire.kind == FireKind::View;
            let (lm, range) = match fire.kind {
                FireKind::Wall => (WALL_LM, WALL_RANGE),
                FireKind::View => (VIEW_LM, VIEW_RANGE),
                FireKind::Hand => (HAND_LM, HAND_RANGE),
            };
            let rest = Vec3::Y * 0.14 + fire.light_off;
            let phase = fire.seed as f32 * 0.013;
            c.spawn((
                PointLight { color: Color::srgb(1.0, 0.56, 0.26), intensity: 0.0, range, radius: 0.08, shadow_maps_enabled: false, ..default() },
                Transform::from_translation(rest),
                TorchLight { base: lm, phase, rest, own, fill: false },
            ));
            // Подсветка — чуть выше и шире: заливает тень тёплым, свет вокруг ровнее.
            let rest = rest + Vec3::Y * 0.1;
            c.spawn((
                PointLight { color: Color::srgb(1.0, 0.6, 0.3), intensity: 0.0, range, radius: 0.4, shadow_maps_enabled: false, ..default() },
                Transform::from_translation(rest),
                TorchLight { base: lm, phase, rest, own, fill: true },
            ));
        });
    }
}

/// Разгорается, гаснет, сила огня — в MeshTag частей.
fn drive_fire(time: Res<Time>, mut fires: Query<(&mut TorchFire, &Children)>, mut parts: Query<(&FirePart, &mut MeshTag, &mut Visibility)>) {
    let dt = time.delta_secs();
    for (mut f, children) in &mut fires {
        let target = if f.burning { 1.0 } else { 0.0 };
        // Разгорается за секунду (сначала вспыхивает пропитка), гаснет быстрее.
        let rate = if f.burning { 1.1 } else { 2.5 };
        f.lit = (f.lit + (target - f.lit).signum() * rate * dt).clamp(0.0, 1.0);
        let power = f.power();
        for c in children.iter() {
            let Ok((p, mut tag, mut vis)) = parts.get_mut(c) else { continue };
            let pw = if p.what == COALS { (0.4 + 0.6 * f.lit) * if f.burning || f.lit > 0.0 { 1.0 } else { 0.0 } } else { power };
            let v = f.seed as u32 | (((pw * 127.5) as u32).min(255) << 16) | ((p.what as u32) << 24);
            if tag.value != v {
                tag.value = v;
            }
            vis.set_if_neq(if pw > 0.01 { Visibility::Inherited } else { Visibility::Hidden });
        }
    }
}

/// Пламя и дым — к камере, наклонены против движения и по ветру; ореол — к камере целиком.
/// После расчёта мировых положений: пишем `GlobalTransform` листьям напрямую.
fn orient_fire(
    time: Res<Time>,
    mood: Option<Res<CurrentMood>>,
    cameras: Query<(&GlobalTransform, &Camera), (With<Camera3d>, Without<FirePart>)>,
    mut parts: Query<(&mut FirePart, &mut GlobalTransform, &ChildOf)>,
    parents: Query<&GlobalTransform, Without<FirePart>>,
) {
    let Some(eye) = eye_of(&cameras) else { return };
    let dt = time.delta_secs().max(1e-4);
    let wind = mood.as_ref().map_or(Vec2::ZERO, |m| m.0.wind);
    let wind3 = Vec3::new(wind.x, 0.0, wind.y);
    let t = time.elapsed_secs();
    for (mut part, mut gt, parent) in &mut parts {
        let Ok(socket) = parents.get(parent.parent()) else { continue };
        let base = socket.translation();
        let local = gt.translation() - base;
        // Смещение части от гнезда — в мировой вертикали (пламя растёт вверх, как бы ни держали факел).
        let off_len = local.length();
        let vel = part.last.map_or(Vec3::ZERO, |l| (base - l) / dt);
        part.last = Some(base);
        // Пламя тянется за движением с запаздыванием (инерция горячего газа).
        let k = 1.0 - (-10.0 * dt).exp();
        let gust = (t * 0.9 + part.size.x * 13.0).sin() * 0.25 + (t * 2.3).sin() * 0.12;
        let want = (-vel * 0.09 + wind3 * (0.05 + 0.03 * gust)).clamp_length_max(1.6);
        part.lean = part.lean.lerp(want, k);
        if part.what == COALS {
            continue;
        }
        let lean = match part.what {
            SMOKE => part.lean * 1.6 + wind3 * 0.12,
            _ => part.lean,
        };
        let up = (Vec3::Y + Vec3::new(lean.x, 0.0, lean.z)).normalize();
        let pos = base + up * off_len;
        let to_cam = (eye - pos).normalize_or(Vec3::Z);
        let rot = if part.what == HALO || part.what == EMBER {
            Transform::from_translation(pos).looking_to(-to_cam, Vec3::Y).rotation
        } else {
            // Ось вверх — `up`, лицо — к камере (насколько позволяет ось).
            let side = up.cross(to_cam);
            if side.length_squared() < 1e-6 {
                Quat::from_rotation_arc(Vec3::Z, to_cam)
            } else {
                let x = side.normalize();
                let z = x.cross(up).normalize();
                Quat::from_mat3(&Mat3::from_cols(x, up, z))
            }
        };
        // Скорость вытягивает пламя (как длинный язык за бегущим с факелом).
        let stretch = 1.0 + (vel.length() * 0.05).min(0.35);
        let scale = Vec3::new(part.size.x, part.size.y * if part.what == FLAME { stretch } else { 1.0 }, 1.0);
        *gt = GlobalTransform::from(Transform { translation: pos, rotation: rot, scale });
    }
}

// ---------------------------------------------------------------------------------------------
// Свет
// ---------------------------------------------------------------------------------------------

/// Где камера, которая сейчас рисует (как `graphics::active_camera`, с любым фильтром).
fn eye_of<F: bevy::ecs::query::QueryFilter>(cameras: &Query<(&GlobalTransform, &Camera), F>) -> Option<Vec3> {
    cameras.iter().find(|(_, c)| c.is_active).or_else(|| cameras.iter().next()).map(|(t, _)| t.translation())
}

/// Плавный одномерный шум 0..1.
fn noise1(x: f32) -> f32 {
    let i = x.floor();
    let f = x - i;
    let h = |n: f32| ((n * 127.1).sin() * 43758.545).fract().abs();
    let u = f * f * (3.0 - 2.0 * f);
    h(i) * (1.0 - u) + h(i + 1.0) * u
}

/// Мерцание: несколько октав шума и редкие «провалы» (порыв прижал пламя).
pub fn flicker(t: f32, phase: f32) -> f32 {
    let n = noise1(t * 7.0 + phase) * 0.45 + noise1(t * 17.0 + phase * 2.1) * 0.3 + noise1(t * 2.1 + phase * 0.7) * 0.25;
    let dip = (noise1(t * 0.9 + phase * 3.3) - 0.82).max(0.0) * 2.5;
    0.78 + 0.32 * n - dip * 0.3
}

fn flicker_torch_lights(
    time: Res<Time>,
    mood: Option<Res<CurrentMood>>,
    fires: Query<&TorchFire>,
    mut lights: Query<(&mut PointLight, &mut Transform, &TorchLight, &ChildOf)>,
    view: Res<ViewTorchState>,
) {
    let t = time.elapsed_secs();
    // Ночью глаз привыкает к темноте: огонь кажется ярче и светит дальше.
    let night = mood.as_ref().map_or(0.0, |m| m.0.night);
    let rain = mood.as_ref().map_or(0.0, |m| m.0.rain);
    let boost = 1.0 + 1.3 * night;
    // У каких огней главный свет сейчас с тенью (тогда часть света — у подсветки).
    let shadowed: Vec<Entity> = lights.iter().filter(|(p, _, l, _)| !l.fill && p.shadow_maps_enabled).map(|(_, _, _, c)| c.parent()).collect();
    for (mut light, mut tf, l, parent) in &mut lights {
        let power = fires.get(parent.parent()).map_or(1.0, |f| f.power());
        let f = flicker(t, l.phase);
        let share = match (l.fill, shadowed.contains(&parent.parent())) {
            (false, false) => 1.0,
            (false, true) => 1.0 - FILL_SHARE,
            (true, false) => 0.0,
            (true, true) => FILL_SHARE,
        };
        light.intensity = l.base * share * boost * power * f * (1.0 - 0.25 * rain);
        // Поднятый над головой факел светит дальше.
        if l.own {
            light.intensity *= 1.0 + 0.25 * view.high;
        }
        // Точка света дрожит на пару сантиметров: тени живые, как от настоящего огня.
        let j = Vec3::new(noise1(t * 5.3 + l.phase) - 0.5, noise1(t * 6.1 + l.phase * 1.7) - 0.5, noise1(t * 4.7 + l.phase * 2.9) - 0.5);
        tf.translation = l.rest + j * 0.05;
    }
}

/// Тени — только у ближних факелов (у каждого тень — шесть проходов по сцене), дальние гаснут.
fn budget_torch_lights(
    time: Res<Time>,
    settings: Res<crate::settings::Settings>,
    mood: Option<Res<CurrentMood>>,
    mut next: Local<f32>,
    cameras: Query<(&GlobalTransform, &Camera), With<Camera3d>>,
    mut lights: Query<(&GlobalTransform, &mut PointLight, &mut Visibility, &TorchLight, &ChildOf)>,
) {
    let now = time.elapsed_secs();
    if now < *next {
        return;
    }
    *next = now + 0.2;
    let Some(cam) = crate::graphics::active_camera(&cameras) else { return };
    let c = cam.translation();
    let shadowed = match settings.shadows {
        0 => 0,
        1 => 1,
        2 => 2,
        _ => 3,
    };
    // Днём тени от факелов под солнцем не видны, а каждая — шесть проходов по сцене:
    // оставляем одну (ближний огонь — в доме или под аркой она ещё заметна).
    let shadowed = if mood.as_ref().is_some_and(|m| m.0.night < 0.2) { shadowed.min(1) } else { shadowed };
    // Для замеров: `MRPG_TORCH_SHADOWS=N` — не больше N факелов с тенью (0 — ни одного).
    static CAP: std::sync::OnceLock<Option<usize>> = std::sync::OnceLock::new();
    let shadowed = match *CAP.get_or_init(|| std::env::var("MRPG_TORCH_SHADOWS").ok().and_then(|v| v.trim().parse().ok())) {
        Some(cap) => shadowed.min(cap),
        None => shadowed,
    };
    let mut order: Vec<f32> = Vec::new();
    for (t, light, mut vis, l, _) in &mut lights {
        if l.fill {
            continue;
        }
        let d = t.translation().distance(c);
        let far = settings.light_distance() + light.range * if settings.effects == 0 { 1.2 } else { 2.0 };
        let want = if d < far { Visibility::Inherited } else { Visibility::Hidden };
        vis.set_if_neq(want);
        if want == Visibility::Inherited {
            // Свой факел — первым.
            order.push(if l.own { -1.0 } else { d });
        }
    }
    order.sort_by(f32::total_cmp);
    let limit = order.get(shadowed.min(order.len()).saturating_sub(1)).copied().filter(|_| shadowed > 0);
    let mut with_shadow: Vec<Entity> = Vec::new();
    for (t, mut light, vis, l, parent) in &mut lights {
        if l.fill {
            continue;
        }
        let d = if l.own { -1.0 } else { t.translation().distance(c) };
        // Тень есть, пока свет освещает что-то в кадре (до его радиуса).
        let on = *vis != Visibility::Hidden && limit.is_some_and(|lim| d <= lim) && d < light.range * 1.6;
        if light.shadow_maps_enabled != on {
            light.shadow_maps_enabled = on;
        }
        if on {
            with_shadow.push(parent.parent());
        }
    }
    // Подсветка горит только рядом с главным светом, у которого есть тень.
    for (_, _, mut vis, l, parent) in &mut lights {
        if l.fill {
            vis.set_if_neq(if with_shadow.contains(&parent.parent()) { Visibility::Inherited } else { Visibility::Hidden });
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Искры
// ---------------------------------------------------------------------------------------------

#[derive(Component)]
struct Ember {
    vel: Vec3,
    age: f32,
    life: f32,
    size: f32,
}

/// Сколько искр летит одновременно (на весь мир).
const MAX_EMBERS: usize = 220;

fn spawn_embers(
    mut commands: Commands,
    time: Res<Time>,
    kit: Option<Res<FireKit>>,
    settings: Res<crate::settings::Settings>,
    cameras: Query<(&GlobalTransform, &Camera), With<Camera3d>>,
    mut fires: Query<(&mut TorchFire, &GlobalTransform)>,
    embers: Query<(), With<Ember>>,
    mut rng: Local<u64>,
) {
    let Some(kit) = kit else { return };
    let Some(cam) = crate::graphics::active_camera(&cameras) else { return };
    let c = cam.translation();
    let dt = time.delta_secs();
    let mut alive = embers.iter().count();
    if *rng == 0 {
        *rng = 0x9E37_79B9_7F4A_7C15;
    }
    let mut rnd = || {
        *rng ^= *rng << 13;
        *rng ^= *rng >> 7;
        *rng ^= *rng << 17;
        (*rng >> 40) as f32 / (1u64 << 24) as f32
    };
    let max_dist = if settings.effects == 0 { 12.0 } else { 24.0 };
    for (mut f, gt) in &mut fires {
        let p = gt.translation();
        let d = p.distance(c);
        if f.lit < 0.5 || d > max_dist {
            continue;
        }
        // Смола стреляет искрами: рядом чаще, вдали реже (их там и не видно).
        let rate = match f.kind {
            FireKind::View => 7.0,
            FireKind::Hand => 5.0,
            FireKind::Wall => 3.5,
        } * (1.0 - d / max_dist).max(0.25)
            * f.power();
        f.ember_debt += rate * dt;
        while f.ember_debt >= 1.0 && alive < MAX_EMBERS {
            f.ember_debt -= 1.0;
            alive += 1;
            let a = rnd() * TAU;
            let r = 0.02 + rnd() * 0.03;
            let at = p + Vec3::new(a.cos() * r, 0.04 + rnd() * 0.1, a.sin() * r);
            let vel = Vec3::new((rnd() - 0.5) * 0.7, 0.6 + rnd() * 1.1, (rnd() - 0.5) * 0.7);
            let size = 0.006 + rnd() * 0.008;
            commands.spawn((
                Mesh3d(kit.quad_mesh.clone()),
                MeshMaterial3d(kit.mats[EMBER].clone()),
                Transform::from_translation(at).with_scale(Vec3::splat(size)),
                Ember { vel, age: 0.0, life: 0.5 + rnd() * 1.1, size },
                MeshTag::new((rnd() * 65535.0) as u32 | (255 << 16)),
                NotShadowCaster,
                NotShadowReceiver,
            ));
        }
        f.ember_debt = f.ember_debt.min(2.0);
    }
}

fn update_embers(
    mut commands: Commands,
    time: Res<Time>,
    mood: Option<Res<CurrentMood>>,
    cameras: Query<(&GlobalTransform, &Camera), (With<Camera3d>, Without<Ember>)>,
    mut embers: Query<(Entity, &mut Ember, &mut Transform)>,
) {
    let dt = time.delta_secs();
    let t = time.elapsed_secs();
    let eye = eye_of(&cameras);
    let wind = mood.as_ref().map_or(Vec2::ZERO, |m| m.0.wind);
    let wind = Vec3::new(wind.x, 0.0, wind.y);
    for (e, mut em, mut tf) in &mut embers {
        em.age += dt;
        if em.age >= em.life {
            commands.entity(e).despawn();
            continue;
        }
        // Восходящий поток, ветер, вихри и сопротивление воздуха.
        let p = tf.translation;
        let swirl = Vec3::new((p.y * 7.0 + t * 3.0 + p.z * 5.0).sin(), 0.0, (p.y * 6.0 - t * 2.6 + p.x * 5.0).cos()) * 1.3;
        let lift = Vec3::Y * 0.9 * (1.0 - em.age / em.life);
        let acc = lift + swirl + wind * 0.35 - em.vel * 1.6;
        em.vel += acc * dt;
        tf.translation += em.vel * dt;
        // Тлеет и гаснет; лицом к камере, вытянута по скорости (след на сетчатке).
        let k = 1.0 - em.age / em.life;
        let s = em.size * k.sqrt();
        if let Some(eye) = eye {
            let to_cam = (eye - tf.translation).normalize_or(Vec3::Z);
            let v = em.vel - to_cam * em.vel.dot(to_cam);
            let up = v.normalize_or(Vec3::Y);
            let x = up.cross(to_cam).normalize_or(Vec3::X);
            let z = x.cross(up);
            tf.rotation = Quat::from_mat3(&Mat3::from_cols(x, up, z));
            tf.scale = Vec3::new(s, s * (1.0 + v.length() * 1.6).min(4.0), 1.0);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Свой факел от первого лица
// ---------------------------------------------------------------------------------------------

/// Где левая рука держит свой факел: (кулак, ось древка) в пространстве камеры.
/// `None` — факела в руке нет (fight.rs тогда решает за левую руку сам).
#[derive(Resource, Default)]
pub struct ViewTorchGrip(pub Option<(Vec3, Vec3)>);

/// Как сильно горит факел, которому осталось гореть `left` секунд (1 — новый, полная сила):
/// пламя мельчает по мере прогорания, последние полминуты чадит и сникает.
pub fn fuel_look(left: f32) -> f32 {
    let frac = (left / crate::torch_server::BURN_SECS).clamp(0.0, 1.0);
    let body = 0.3 + 0.7 * frac.powf(0.6);
    let end = (left / 30.0).clamp(0.0, 1.0);
    (body * (0.4 + 0.6 * end)).clamp(0.12, 1.0)
}

/// Строка подсказки: на сколько игрового времени хватит огня.
pub fn fuel_line(left: f32) -> String {
    let game_min = (left as f64 * crate::world_clock::TIME_SCALE / 60.0).round() as u32;
    if left >= crate::torch_server::BURN_SECS - 1.0 {
        return "Новый: горит около двух часов".to_string();
    }
    match (game_min / 60, game_min % 60) {
        (0, 0) => "Вот-вот догорит".to_string(),
        (0, m) => format!("Огня хватит ещё минут на {m}"),
        (h, 0) => format!("Огня хватит ещё на {h} ч"),
        (h, m) => format!("Огня хватит ещё на {h} ч {m} мин"),
    }
}

/// Состояние своего факела от первого лица.
#[derive(Resource, Default)]
pub struct ViewTorchState {
    /// Насколько поднят в кадр (0 — убран вниз, 1 — в руке).
    pub shown: f32,
    /// Поднят над головой (V), 0..1.
    pub high: f32,
    /// Отвод при своём ударе и вынос вперёд при защите (сглаженные).
    pull: f32,
    ward: f32,
    /// Отставание от поворотов камеры (рад) и его скорость.
    lag: Vec2,
    lag_vel: Vec2,
    last_look: Option<Vec2>,
    /// Фаза и сила покачивания на ходу.
    bob: f32,
    walk: f32,
    /// Прыжок/приземление: вертикальный толчок.
    bounce: f32,
    bounce_vel: f32,
    /// Сколько секунд факел в руке (для вспышки при зажигании).
    pub held: f32,
    /// Для снимков: держать поднятым.
    shot_high: bool,
    /// Сколько огня осталось у факела в руке (с сервера, между присылками — по часам):
    /// номер факела, ревизия сумки, секунды.
    fuel_of: Option<(crate::items::ItemUid, u64)>,
    pub fuel_left: f32,
}

/// Свой факел (под камерой).
#[derive(Component)]
pub struct ViewTorch;

/// Гнездо огня своего факела.
#[derive(Component)]
struct ViewTorchSocket;

fn spawn_view_torch(mut commands: Commands, cams: Query<Entity, Added<PlayerCamera>>, models: Option<Res<crate::icons::ItemModels>>, mut pending: Local<Vec<Entity>>) {
    pending.extend(cams.iter());
    let (Some(models), Some(base)) = (models, torch_base()) else { return };
    for cam in pending.drain(..) {
        let Ok(mut ec) = commands.get_entity(cam) else { continue };
        ec.with_children(|c| {
            c.spawn((ViewTorch, Transform::default(), Visibility::Hidden, crate::self_body::Shade::NoShadow)).with_children(|t| {
                t.spawn((WorldAssetRoot(models.get(base)), model_in_hand()));
                t.spawn((ViewTorchSocket, TorchFire::new(FireKind::View, 7), Transform::from_xyz(0.0, HEAD_ABOVE_GRIP, 0.0), Visibility::default()));
            });
        });
    }
}

/// Плечо левой руки — как у fight.rs (`VIEW_SHOULDER_L`); кулак держим в досягаемости.
const SHOULDER_L: Vec3 = Vec3::new(-0.3, -0.46, 0.06);

/// Поза факела в кадре: (кулак, ось древка) в пространстве камеры.
fn view_pose(s: &ViewTorchState, t: f32) -> (Vec3, Vec3) {
    // В руке: у левого края кадра, голова чуть вперёд и внутрь.
    let rest_grip = Vec3::new(-0.29, -0.32, -0.48);
    let rest_axis = Vec3::new(0.17, 1.0, -0.3).normalize();
    // Над головой (V): выше, ближе к центру, древко почти отвесно.
    // Кулак вынесен вперёд (предплечье вперёд-вверх, кисть отогнута), иначе древко шло бы
    // вдоль предплечья и кулак не мог бы его обхватить.
    let high_grip = Vec3::new(-0.17, -0.16, -0.5);
    let high_axis = Vec3::new(0.1, 1.0, -0.2).normalize();
    // Убран: ниже кадра, головой вперёд-вниз.
    let low_grip = Vec3::new(-0.36, -0.95, -0.22);
    let low_axis = Vec3::new(0.3, 0.6, -0.75).normalize();
    let mut grip = rest_grip.lerp(high_grip, s.high);
    let mut axis = rest_axis.lerp(high_axis, s.high).normalize();
    // Удар правой рукой: факел отводится влево-назад, древко клонится наружу.
    grip += Vec3::new(-0.06, -0.05, 0.07) * s.pull;
    axis = (axis + Vec3::new(-0.25, 0.0, 0.18) * s.pull).normalize();
    // Защита: выставить огонь вперёд, к лицу врага.
    grip += Vec3::new(0.1, 0.06, -0.12) * s.ward;
    axis = (axis + Vec3::new(0.12, 0.0, -0.55) * s.ward).normalize();
    // Дыхание и шаг: восьмёрка, у шага — вниз на каждую ногу.
    let breath = Vec3::new(0.0, (t * 1.3).sin() * 0.005, (t * 0.9).sin() * 0.003);
    let step = Vec3::new(s.bob.sin() * 0.013, -(s.bob * 2.0).cos().abs() * 0.016 + 0.008, 0.0) * s.walk;
    grip += breath + step + Vec3::Y * s.bounce;
    axis = (axis + Vec3::new(s.bob.sin() * 0.03 * s.walk, 0.0, 0.0)).normalize();
    // Отставание от поворота: факел «тянется» за взглядом, огонь — ещё сильнее (orient_fire).
    grip += Vec3::new(-s.lag.x * 0.22, -s.lag.y * 0.2, 0.0);
    axis = (axis + Vec3::new(-s.lag.x * 0.5, 0.0, s.lag.y * 0.3)).normalize();
    // Поднять в кадр / убрать: дуга снизу (ease-out с небольшим перелётом).
    let k = s.shown;
    let e = 1.0 - (1.0 - k).powi(3) + 0.1 * (k * std::f32::consts::PI).sin();
    let grip = low_grip.lerp(grip, e);
    let axis = low_axis.lerp(axis, k.min(1.0)).normalize();
    // Кулак — в досягаемости плеча.
    let to = grip - SHOULDER_L;
    let grip = SHOULDER_L + to.clamp_length_max(0.56);
    (grip, axis)
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn animate_view_torch(
    time: Res<Time>,
    keys: Res<ButtonInput<KeyCode>>,
    local: Query<(&LocalPlayer, &LocalFighter, Has<crate::swim::Swimming>)>,
    mut state: ResMut<ViewTorchState>,
    mut grip_out: ResMut<ViewTorchGrip>,
    mut torch: Query<(&mut Transform, &mut Visibility), With<ViewTorch>>,
    mut socket: Query<&mut TorchFire, With<ViewTorchSocket>>,
    work: Option<Res<crate::work_client::MyWork>>,
    fishing: Option<Res<crate::fishing_client::FishingHands>>,
    loot: Option<Res<crate::loot_client::LootState>>,
) {
    let dt = time.delta_secs();
    let t = time.elapsed_secs();
    let Ok((p, f, swimming)) = local.single() else {
        grip_out.0 = None;
        return;
    };
    let held = holds_torch(&f.gear);
    // Древковое и лук держат обеими руками: факел опущен к бедру (свет остаётся).
    let two_hands = crate::client::weapon_grips(f.fighter.weapon).1.is_some() || f.fighter.weapon == crate::combat::WeaponKind::Bow;
    let busy = crate::work_client::hands_busy(work.as_deref()) || fishing.is_some_and(|h| h.0);
    let up = held && !swimming && !busy && !two_hands && !f.fighter.is_dead();
    if held != (state.held > 0.0) || (up && state.shown == 0.0) || (!up && state.shown == 1.0) {
        debug!("свой факел: в руке {held}, поднят {up} (плавание {swimming}, занят {busy}, двуручное {two_hands}, {:?})", f.fighter.weapon);
    }
    state.held = if held { state.held + dt } else { 0.0 };
    // Остаток огня: сервер присылает сумку раз в `SYNC_STEP` с горения; между ними ведём сами.
    let torch_item = loot.as_ref().and_then(|l| l.inventory.as_ref().map(|i| (i, l.rev))).and_then(|(i, rev)| i.equipped(crate::items::EquipSlot::OffHand).filter(|t| crate::torch_server::is_torch(t)).map(|t| (t, rev)));
    if let Some((item, rev)) = torch_item {
        let key = (item.uid, rev);
        if state.fuel_of != Some(key) {
            state.fuel_of = Some(key);
            state.fuel_left = crate::torch_server::fuel_left(item);
        } else if held && !swimming && std::env::var_os("MRPG_TORCH_DEMO").is_none() {
            state.fuel_left = (state.fuel_left - dt).max(0.0);
        }
    } else {
        state.fuel_of = None;
        state.fuel_left = crate::torch_server::BURN_SECS;
    }
    // Поднять: 0.55 с, убрать: 0.4 с.
    let target = if up { 1.0 } else { 0.0 };
    let rate = if up { 1.0 / 0.55 } else { 1.0 / 0.4 };
    state.shown = (state.shown + (target - state.shown).signum() * rate * dt).clamp(0.0, 1.0);
    // V (держать) — поднять над головой; окна (сумка, торговля) не мешают держать.
    let typing = loot.as_ref().is_some_and(|l| l.ui_open);
    let want_high = if up && !typing && (keys.pressed(KeyCode::KeyV) || state.shot_high) { 1.0 } else { 0.0 };
    state.high += (want_high - state.high) * (1.0 - (-7.0 * dt).exp());
    use crate::combat::Action;
    let (pull, ward) = match f.fighter.action {
        Action::Windup { .. } => (0.7, 0.0),
        Action::Strike { .. } => (1.0, 0.0),
        Action::Recovery { .. } => (0.45, 0.0),
        Action::Guard { .. } | Action::GuardStagger { .. } => (0.0, 1.0),
        Action::Recoil { .. } | Action::Stagger { .. } | Action::Flinch { .. } => (0.4, 0.0),
        _ => (0.0, 0.0),
    };
    state.pull += (pull - state.pull) * (1.0 - (-9.0 * dt).exp());
    state.ward += (ward - state.ward) * (1.0 - (-8.0 * dt).exp());
    // Пружины считаем мелкими шагами: на долгом кадре (подвисание) явная схема разлетается.
    let substeps = (dt.min(0.25) * 240.0).ceil().clamp(1.0, 60.0) as usize;
    let h = dt.min(0.25) / substeps as f32;
    // Отставание: пружина на изменение взгляда.
    let look = Vec2::new(p.yaw, p.pitch);
    if let Some(last) = state.last_look {
        let mut d = look - last;
        d.x = (d.x + std::f32::consts::PI).rem_euclid(TAU) - std::f32::consts::PI;
        let kick = d.clamp_length_max(0.25);
        // Критически задемпфированная пружина к нулю, толчок — от поворота.
        state.lag_vel += kick * 9.0;
        for _ in 0..substeps {
            let accel = -state.lag * 120.0 - state.lag_vel * 20.0;
            state.lag_vel += accel * h;
            state.lag = (state.lag + state.lag_vel * h).clamp_length_max(0.35);
        }
    }
    state.last_look = Some(look);
    // Шаг.
    let flat = Vec2::new(p.velocity.x, p.velocity.z).length();
    let walk_target = if p.grounded { (flat / 3.0).min(1.3) } else { 0.0 };
    state.walk += (walk_target - state.walk) * (1.0 - (-6.0 * dt).exp());
    state.bob += flat / crate::rig::step_cycle(flat.max(0.5)) * std::f32::consts::PI * dt;
    // Прыжок и приземление качают факел вверх-вниз.
    let jolt = (-p.velocity.y * 0.004).clamp(-0.03, 0.03);
    for _ in 0..substeps {
        state.bounce_vel += (-state.bounce * 90.0 - state.bounce_vel * 14.0) * h;
        state.bounce = (state.bounce + state.bounce_vel * h + jolt * h * 4.0).clamp(-0.06, 0.06);
    }
    // На всякий случай: сломанное число не должно уносить факел из кадра навсегда.
    if !(state.lag.is_finite() && state.lag_vel.is_finite() && state.bounce.is_finite() && state.bounce_vel.is_finite()) {
        (state.lag, state.lag_vel, state.bounce, state.bounce_vel) = (Vec2::ZERO, Vec2::ZERO, 0.0, 0.0);
    }
    let (grip, axis) = view_pose(&state, t);
    let shown = state.shown;
    if let Ok((mut tf, mut vis)) = torch.single_mut() {
        tf.translation = grip;
        tf.rotation = Quat::from_rotation_arc(Vec3::Y, axis);
        vis.set_if_neq(if shown > 0.001 { Visibility::Inherited } else { Visibility::Hidden });
    }
    if let Ok(mut fire) = socket.single_mut() {
        // Факел зажигают, как только он в руке: огниво или огонь рядом (решает сервер).
        let burning = held && !swimming;
        if burning && !fire.burning {
            fire.lit = 0.0;
        }
        fire.burning = burning;
        // Прогорая, факел сникает: пламя ниже, свет слабее; в последние полминуты чадит.
        fire.fuel = fuel_look(state.fuel_left);
    }
    grip_out.0 = (shown > 0.05).then_some((grip, axis));
}

#[allow(clippy::type_complexity)]
fn debug_view_torch(
    time: Res<Time>,
    mut next: Local<f32>,
    torch: Query<(Entity, &Visibility, &InheritedVisibility, &GlobalTransform, Option<&ChildOf>), With<ViewTorch>>,
    cams: Query<(Entity, &GlobalTransform, &Camera), With<PlayerCamera>>,
    lights: Query<(&TorchLight, &Visibility, &InheritedVisibility, &PointLight)>,
    state: Res<ViewTorchState>,
) {
    if time.elapsed_secs() < *next {
        return;
    }
    *next = time.elapsed_secs() + 3.0;
    for (e, v, iv, g, p) in &torch {
        info!("факел-отладка: {e} {v:?} {iv:?} at {} parent {:?} shown {}", g.translation(), p.map(|p| p.parent()), state.shown);
    }
    for (e, g, c) in &cams {
        info!("факел-отладка: камера {e} at {} active {}", g.translation(), c.is_active);
    }
    for (l, v, iv, pl) in &lights {
        if l.own && !l.fill {
            info!("факел-отладка: свой свет {v:?} {iv:?} {} лм", pl.intensity);
        }
    }
}

/// Снимки своего факела за одну загрузку: `MRPG_TORCH_SHOTS="имя:поза:поворот°:наклон°;…"`
/// (позы: `rest`, `high`, `windup`, `strike`, `guard`, `walk`), кадры — в `MRPG_TOUR_DIR`.
/// Первый снимок через `MRPG_TOUR_FRAMES` кадров (по умолчанию 150) после того, как факел в руке, следующие — через 14.
fn torch_shots(
    mut commands: Commands,
    mut local: Query<(&mut LocalPlayer, &mut LocalFighter)>,
    mut state: ResMut<ViewTorchState>,
    mut step: Local<(usize, u32, Option<f32>)>,
    mut exit: MessageWriter<AppExit>,
) {
    let Ok((mut p, mut f)) = local.single_mut() else { return };
    // Ждём, пока факел окажется в руке и разгорится.
    if step.0 == 0 && state.held < 4.0 {
        step.1 = 0;
        return;
    }
    let spec = std::env::var("MRPG_TORCH_SHOTS").unwrap_or_default();
    let shots: Vec<Vec<&str>> = spec.split(';').map(|v| v.split(':').map(str::trim).collect::<Vec<_>>()).filter(|v| v.len() >= 2).collect();
    let (i, n, yaw0) = &mut *step;
    let base_yaw = *yaw0.get_or_insert(p.yaw);
    *n += 1;
    let Some(shot) = shots.get(*i) else {
        if *n > 20 {
            exit.write(AppExit::Success);
        }
        return;
    };
    let deg = |k: usize| shot.get(k).and_then(|v| v.parse::<f32>().ok()).unwrap_or(0.0).to_radians();
    p.yaw = base_yaw + deg(2);
    p.pitch = deg(3);
    let pose = shot[1];
    state.shot_high = pose == "high";
    if pose == "walk" {
        state.walk = 1.0;
        state.bob += 0.35;
    }
    let spec = match pose {
        "windup" => "windup:th:0.9",
        "strike" => "strike:th:0.5",
        "guard" => "guard:x:0.9",
        _ => "idle",
    };
    if let Some(a) = crate::combat::showcase_action(spec, f.fighter.weapon) {
        f.fighter.action = a;
        f.fighter.guard_held = pose == "guard";
    }
    let first: u32 = std::env::var("MRPG_TOUR_FRAMES").ok().and_then(|s| s.parse().ok()).unwrap_or(150);
    let dir = std::env::var("MRPG_TOUR_DIR").unwrap_or_else(|_| ".".into());
    if *n >= if *i == 0 { first } else { 14 } {
        info!("факел: снимок {}", shot[0]);
        commands.spawn(bevy::render::view::screenshot::Screenshot::primary_window()).observe(bevy::render::view::screenshot::save_to_disk(format!("{dir}/{}.png", shot[0])));
        *i += 1;
        *n = 0;
    }
}

/// `MRPG_RIG_DEBUG=1`: раз в 2 с — детали ближайшего к камере человека (цвет, видимость).
#[allow(clippy::type_complexity)]
fn debug_rig_parts(
    time: Res<Time>,
    mut next: Local<f32>,
    cameras: Query<(&GlobalTransform, &Camera), With<Camera3d>>,
    roots: Query<(Entity, &GlobalTransform, &Children), With<crate::rig::Rig>>,
    parts: Query<(&crate::crowd_lod::PartLod, &Visibility, &InheritedVisibility, &ViewVisibility, &MeshMaterial3d<StandardMaterial>, Has<bevy::mesh::morph::MeshMorphWeights>, &Mesh3d)>,
    materials: Res<Assets<StandardMaterial>>,
) {
    if time.elapsed_secs() < *next {
        return;
    }
    *next = time.elapsed_secs() + 2.0;
    let Some(cam) = crate::graphics::active_camera(&cameras) else { return };
    let c = cam.translation();
    let Some((root, g, children)) = roots.iter().min_by(|a, b| a.1.translation().distance(c).total_cmp(&b.1.translation().distance(c))) else { return };
    info!("риг-отладка: {root} в {:.1} м", g.translation().distance(c));
    for ch in children.iter() {
        if let Ok((lod, v, iv, vv, m, morph, mesh)) = parts.get(ch) {
            let col = materials.get(&m.0).map(|m| m.base_color.to_srgba().to_u8_array());
            info!("  деталь {ch} {lod:?} {v:?} inh={} view={} morph={morph} mesh={:?} цвет={col:?}", iv.get(), vv.get(), mesh.0.id());
        }
    }
}

/// Снимки жителей с факелами (с `MRPG_CAM`, без входа на сервер): `MRPG_TORCH_NPC_SHOTS=n` —
/// камера ожидания по очереди находит n носителей факела ближе всего к себе и снимает каждого
/// спереди, сбоку и снизу, следя за ним, пока он идёт. Кадры — `MRPG_TOUR_DIR/npc<i>_<вид>.png`.
#[allow(clippy::type_complexity)]
fn torch_npc_shots(
    mut commands: Commands,
    mut cams: Query<&mut Transform, With<crate::client::WaitingCamera>>,
    fires: Query<(Entity, &TorchFire, &GlobalTransform)>,
    mut st: Local<(u32, usize, Vec<Entity>, Vec3, Vec<Vec3>)>,
    level: Option<Res<crate::collision::LevelColliders>>,
    mut exit: MessageWriter<AppExit>,
) {
    let want: usize = std::env::var("MRPG_TORCH_NPC_SHOTS").ok().and_then(|s| s.parse().ok()).unwrap_or(3);
    let first: u32 = std::env::var("MRPG_TOUR_FRAMES").ok().and_then(|s| s.parse().ok()).unwrap_or(60);
    let dir = std::env::var("MRPG_TOUR_DIR").unwrap_or_else(|_| ".".into());
    let Ok(mut cam) = cams.single_mut() else { return };
    let (n, k, picks, origin, last) = &mut *st;
    *n += 1;
    if *n < first {
        *origin = cam.translation;
        return;
    }
    if picks.is_empty() {
        // `MRPG_TORCH_KIND=wall` — настенные факелы вместо жителей.
        let kind = if std::env::var("MRPG_TORCH_KIND").as_deref() == Ok("wall") { FireKind::Wall } else { FireKind::Hand };
        let mut v: Vec<(Entity, f32)> = fires.iter().filter(|(_, f, _)| f.kind == kind).map(|(e, _, g)| (e, g.translation().distance(*origin))).collect();
        v.sort_by(|a, b| a.1.total_cmp(&b.1));
        // Разные места: не ближе 8 м к уже выбранному.
        let mut spread: Vec<(Entity, f32)> = Vec::new();
        for (e, d) in v {
            let p = fires.get(e).map(|x| x.2.translation()).unwrap_or_default();
            if spread.iter().all(|(o, _)| fires.get(*o).map(|x| x.2.translation().distance(p)).unwrap_or(99.0) > 8.0) {
                spread.push((e, d));
            }
        }
        let v = spread;
        if !v.is_empty() || *n % 40 == 0 {
            info!("факелы: {} в мире, ближайшие {:?}", v.len(), v.iter().take(want).map(|x| x.1).collect::<Vec<_>>());
        }
        if v.is_empty() {
            // Никого в поле зрения: поворачиваемся и ждём (жители видны только в конусе взгляда).
            if *n < first + 600 {
                cam.rotate_y(0.25);
                return;
            }
            exit.write(AppExit::Success);
            return;
        }
        picks.extend(v.iter().take(want).map(|x| x.0));
        last.extend(picks.iter().map(|e| fires.get(*e).map(|x| x.2.translation()).unwrap_or(*origin)));
        *n = first;
    }
    let views = ["front", "side", "below"];
    let Some(&who) = picks.get(*k / views.len()) else {
        // Последний кадр должен успеть записаться.
        if *n > first + 20 {
            exit.write(AppExit::Success);
        }
        return;
    };
    // Житель ушёл из вида или убрал факел — берём ближайший факел там же (часто тот же житель;
    // в облаке кадр идёт секунды, и за перенос камеры житель успевает уйти на десятки метров).
    let (who, fire, g) = match fires.get(who) {
        Ok(x) => x,
        Err(_) => {
            let at = last[*k / views.len()];
            let near = fires.iter().filter(|(_, f, g)| f.kind == FireKind::Hand && g.translation().distance(at) < 30.0).min_by(|a, b| a.2.translation().distance(at).total_cmp(&b.2.translation().distance(at)));
            match near {
                Some(x) => {
                    picks[*k / views.len()] = x.0;
                    x
                }
                None => {
                    // Житель мог пересоздаться (вышел из вида и вернулся) — подождём.
                    if *n > first + 60 {
                        info!("факел: житель {} пропал", *k / views.len());
                        *k += views.len() - *k % views.len();
                        *n = first;
                    }
                    return;
                }
            }
        }
    };
    last[*k / views.len()] = g.translation();
    let head = g.translation();
    let view = *k % views.len();
    // Настенный: смотрим со стороны улицы (вдоль выноса скобы), на сам факел.
    let wall = fire.holder_axis.map(|ax| Vec2::new(ax.x, ax.z)).filter(|o| o.length() > 0.01);
    let body = if wall.is_some() { head - Vec3::Y * 0.25 } else { head - Vec3::Y * 0.75 };
    let a = match wall {
        Some(o) => o.y.atan2(o.x) + [-0.75, 0.6, 0.15][view],
        None => (who.index_u32() as f32) * 1.3 + view as f32 * 2.1,
    };
    let dist = match (wall.is_some(), view == 2) {
        (true, true) => 1.6,
        (true, false) => 2.6,
        (false, true) => 2.4,
        (false, false) => 3.3,
    };
    // Ищем точку, откуда житель виден (не из стены): поворачиваем и приближаемся.
    let place = |a: f32, d: f32| {
        let mut eye = body + Vec3::new(a.cos(), 0.0, a.sin()) * d;
        let ground = crate::level::ground_y(eye.x, eye.z).max(body.y - 1.6);
        eye.y = if view == 2 { ground + 0.3 } else { ground + 1.65 };
        eye
    };
    let clear = |eye: Vec3| level.as_ref().is_none_or(|l| crate::combat::line_of_sight(l, head - Vec3::Y * 0.2, eye) && crate::combat::line_of_sight(l, eye, eye + Vec3::Y * 0.3));
    let eye = [1.0, 0.75, 0.5]
        .iter()
        .flat_map(|k| (0..16).map(move |i| (a + [0.0, 0.4, -0.4, 0.8, -0.8, 1.2, -1.2, 1.6, -1.6, 2.0, -2.0, 2.4, -2.4, 2.8, -2.8, 3.14][i], dist * k)))
        .map(|(a, d)| place(a, d))
        .find(|e| clear(*e))
        .unwrap_or_else(|| place(a, dist));
    *cam = Transform::from_translation(eye).looking_at(if view == 2 { head - Vec3::Y * 0.3 } else { body }, Vec3::Y);
    // Первый снимок после большого переноса камеры выходит чёрным — ждём его дольше.
    if *n >= first + if *k == 0 { 40 } else { 12 } {
        let name = format!("npc{}_{}", *k / views.len(), views[view]);
        info!("факел: снимок {name}, камера {:.2} смотрит на {:.2}", cam.translation, head);
        commands.spawn(bevy::render::view::screenshot::Screenshot::primary_window()).observe(bevy::render::view::screenshot::save_to_disk(format!("{dir}/{name}.png")));
        *k += 1;
        *n = first;
    }
}

// ---------------------------------------------------------------------------------------------
// Факел в руке другого игрока
// ---------------------------------------------------------------------------------------------

#[derive(Component)]
struct RemoteTorch;

fn remote_torches(
    mut commands: Commands,
    models: Option<Res<crate::icons::ItemModels>>,
    remotes: Query<(Entity, &crate::client::RemoteActor, &Children)>,
    mut torches: Query<&mut Transform, With<RemoteTorch>>,
    time: Res<Time>,
) {
    let (Some(models), Some(base)) = (models, torch_base()) else { return };
    let now = time.elapsed_secs();
    for (e, r, children) in &remotes {
        let want = r.holds_torch();
        let have = children.iter().find(|c| torches.contains(*c));
        match (want, have) {
            (true, None) => {
                commands.entity(e).with_children(|c| {
                    c.spawn((RemoteTorch, Transform::default(), Visibility::default())).with_children(|t| {
                        t.spawn((WorldAssetRoot(models.get(base)), model_in_hand()));
                        t.spawn((TorchFire::new(FireKind::Hand, r.id as u32), Transform::from_xyz(0.0, HEAD_ABOVE_GRIP, 0.0), Visibility::default()));
                    });
                });
            }
            (false, Some(t)) => commands.entity(t).despawn(),
            (true, Some(t)) => {
                if let Ok(mut tf) = torches.get_mut(t) {
                    let (grip, axis) = crate::client::torch_hold(&r.motion(now));
                    tf.translation = grip;
                    tf.rotation = Quat::from_rotation_arc(Vec3::Y, axis);
                }
            }
            (false, None) => {}
        }
    }
}

/// Факел в руке жителя (`life_client::PropSlot`): модель и огонь. Начало слота — кулак, +Y — ось.
pub fn spawn_hand_torch(commands: &mut Commands, slot: Entity, models: &crate::icons::ItemModels, seed: u32) {
    let Some(base) = torch_base() else { return };
    commands.entity(slot).with_children(|t| {
        t.spawn((WorldAssetRoot(models.get(base)), model_in_hand()));
        t.spawn((TorchFire::new(FireKind::Hand, seed), Transform::from_xyz(0.0, HEAD_ABOVE_GRIP, 0.0), Visibility::default()));
    });
}

// ---------------------------------------------------------------------------------------------
// Звук: треск своего факела и вспышка при зажигании
// ---------------------------------------------------------------------------------------------

fn torch_sounds(
    mut commands: Commands,
    bank: Option<Res<crate::audio::Bank>>,
    ears: Option<Res<crate::audio::Ears>>,
    socket: Query<(Entity, &TorchFire), With<ViewTorchSocket>>,
    mut live: Local<Option<Entity>>,
    mut was: Local<bool>,
    mut out: MessageWriter<crate::audio::Sfx>,
    mut emitters: Query<&mut crate::audio::Emitter>,
) {
    let (Some(bank), Some(ears)) = (bank, ears) else { return };
    let Ok((e, fire)) = socket.single() else { return };
    if fire.burning && !*was {
        out.write(crate::audio::Sfx::ui("flame_burst").gain(0.45).pitch(1.15));
    }
    *was = fire.burning;
    match *live {
        None if fire.burning && ears.valid => {
            if let Some(h) = bank.ambient.get("fire") {
                let em = crate::audio::Emitter { at: Some(Vec3::ZERO), follow: Some(e), gain: 0.32, near: 0.8, range: 8.0, channel: crate::audio::Channel::Sfx, fade: 0.0 };
                *live = Some(crate::audio::spawn_loop(&mut commands, h.clone(), em, &ears));
            }
        }
        Some(l) => {
            if let Ok(mut em) = emitters.get_mut(l) {
                em.fade = fire.lit;
            }
            if !fire.burning && fire.lit <= 0.0 {
                commands.entity(l).despawn();
                *live = None;
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn torch_items_exist_and_go_to_left_hand() {
        let t = torch_base().expect("нет «Факел»");
        assert_eq!(t.base().slot, Some(crate::items::EquipSlot::OffHand));
        assert_ne!(t.base().shape, crate::items::ItemShape::Shield, "факел — не щит");
        assert!(ItemBaseId::find(BURNT).is_some());
        assert!(ItemBaseId::find(FIRE_STEEL).is_some());
        assert!(crate::worn::has_model(t), "у факела своя модель");
    }

    #[test]
    fn view_torch_stays_in_frame_and_in_reach() {
        let mut s = ViewTorchState { shown: 1.0, ..default() };
        for (high, pull, ward, walk) in [(0.0, 0.0, 0.0, 0.0), (1.0, 0.0, 0.0, 0.0), (0.0, 1.0, 0.0, 1.0), (0.0, 0.0, 1.0, 1.3)] {
            s.high = high;
            s.pull = pull;
            s.ward = ward;
            s.walk = walk;
            for i in 0..20 {
                s.bob = i as f32 * 0.7;
                let (g, a) = view_pose(&s, i as f32 * 0.37);
                assert!(g.distance(SHOULDER_L) <= 0.561, "{g}");
                // Перед камерой и голова выше кулака.
                assert!(g.z < -0.2 && a.y > 0.5, "{g} {a}");
                let head = g + a * HEAD_ABOVE_GRIP;
                // Голова факела — в левой половине кадра или у центра, не за спиной.
                assert!(head.x < 0.05 && head.z < -0.3, "{head}");
            }
        }
        // Убранный — ниже кадра.
        s.shown = 0.0;
        let (g, _) = view_pose(&s, 0.0);
        assert!(g.y < -0.6);
    }

    #[test]
    fn torch_dims_as_it_burns() {
        let full = fuel_look(crate::torch_server::BURN_SECS);
        let half = fuel_look(crate::torch_server::BURN_SECS * 0.5);
        let end = fuel_look(5.0);
        assert!((full - 1.0).abs() < 1e-4, "{full}");
        assert!(half < full - 0.1 && half > 0.6, "{half}");
        assert!(end < half && end >= 0.12, "{end}");
        assert_eq!(fuel_line(crate::torch_server::BURN_SECS), "Новый: горит около двух часов");
        assert_eq!(fuel_line(180.0), "Огня хватит ещё на 1 ч");
        assert_eq!(fuel_line(30.0), "Огня хватит ещё минут на 10");
    }

    #[test]
    fn flicker_stays_in_range() {
        for i in 0..2000 {
            let f = flicker(i as f32 * 0.013, 3.7);
            assert!((0.5..=1.15).contains(&f), "{f}");
        }
    }
}

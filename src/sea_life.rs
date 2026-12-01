//! Рыбы у берегов Херсонеса: кефаль и ставрида в толще воды, барабуля у дна, бычки лежат на
//! камнях и перебегают рывками, зеленушки кружат у скал. Стайки шарахаются от пловца.
//!
//! Модели и атлас сделаны в Blender (`tools/models/blender_fish.py` → `models/fish.glb`,
//! `textures/fish_atlas.png`); взмахи хвоста — в вершинном шейдере (`shaders/sea_life.wesl`),
//! он же качает водоросли (`seabed.rs`). По сети ничего не ходит: рыбы у каждого игрока свои,
//! как птицы и дым. `MRPG_FISH=0` выключает рыб, `MRPG_FAUNA_SHOT` (снимки) подводит стайки к камере.

use crate::level::WATER_Y;
use bevy::asset::embedded_asset;
use bevy::light::NotShadowCaster;
use bevy::pbr::{ExtendedMaterial, MaterialExtension};
use bevy::prelude::*;
use bevy::render::render_resource::{AsBindGroup, ShaderType};
use bevy::shader::ShaderRef;

pub struct SeaLifePlugin;

impl Plugin for SeaLifePlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "shaders/sea_life.wesl");
        app.add_plugins(MaterialPlugin::<SeaLifeMaterial>::default())
            .add_systems(Startup, load_fish)
            .add_systems(Update, (spawn_sea_life, swim_schools));
    }
}

pub type SeaLifeMaterial = ExtendedMaterial<StandardMaterial, SeaLifeExt>;

#[derive(ShaderType, Clone, Copy, Debug, Default, Reflect)]
pub struct SeaLifeUniform {
    /// x — 0: водоросли, 1: рыба; y — сила качания; z — частота.
    pub mode: Vec4,
}

#[derive(Asset, AsBindGroup, Reflect, Debug, Clone, Default)]
pub struct SeaLifeExt {
    #[uniform(100)]
    pub life: SeaLifeUniform,
}

impl MaterialExtension for SeaLifeExt {
    fn vertex_shader() -> ShaderRef {
        "embedded://medieval_rpg/shaders/sea_life.wesl".into()
    }
    fn prepass_vertex_shader() -> ShaderRef {
        "embedded://medieval_rpg/shaders/sea_life.wesl".into()
    }
}

/// Простой генератор (одинаковый у всех игроков: водоросли растут в одних и тех же местах).
struct Rng(u64);

impl Rng {
    fn f(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 40) as f32 / (1u64 << 24) as f32
    }
    fn range(&mut self, a: f32, b: f32) -> f32 {
        a + (b - a) * self.f()
    }
}

// ---------------------------------------------------------------------------------------------
// Меши

/// Вид рыбы (модели — tools/models/blender_fish.py, сделаны в Blender).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FishKind {
    /// Кефаль-лобан: серебристая, свинцовая спина в тёмных полосках; стаи в толще.
    Mullet,
    /// Ставрида: сине-зелёная спина, серебряные бока, вильчатый хвост; стаи побольше.
    Scad,
    /// Барабуля: розово-красная с золотыми полосками, у самого дна.
    RedMullet,
    /// Бычок-кругляк: пёстрый, большеголовый; лежит на дне и перебегает рывками.
    Goby,
    /// Зеленушка: высокая зелёная в крапинах, кружит у камней и зарослей.
    Wrasse,
}

impl FishKind {
    pub const ALL: [FishKind; 5] = [FishKind::Mullet, FishKind::Scad, FishKind::RedMullet, FishKind::Goby, FishKind::Wrasse];

    pub fn key(self) -> &'static str {
        match self {
            FishKind::Mullet => "mullet",
            FishKind::Scad => "scad",
            FishKind::RedMullet => "red_mullet",
            FishKind::Goby => "goby",
            FishKind::Wrasse => "wrasse",
        }
    }

    /// Длина взрослой рыбы, м.
    fn length(self) -> f32 {
        match self {
            FishKind::Mullet => 0.42,
            FishKind::Scad => 0.24,
            FishKind::RedMullet => 0.2,
            FishKind::Goby => 0.15,
            FishKind::Wrasse => 0.2,
        }
    }

    /// Сколько рыб в стайке.
    fn count(self) -> usize {
        match self {
            FishKind::Scad => 18,
            FishKind::Mullet => 9,
            FishKind::RedMullet => 6,
            FishKind::Goby => 5,
            FishKind::Wrasse => 4,
        }
    }

    /// Держится у самого дна (барабуля, бычок).
    fn bottom(self) -> bool {
        matches!(self, FishKind::RedMullet | FishKind::Goby)
    }
}

/// Материал рыбы (тот же шейдер, взмахи хвоста): атлас запечён в Blender, чешуя блестит.
pub fn fish_material(atlas: Handle<Image>) -> SeaLifeMaterial {
    ExtendedMaterial {
        base: StandardMaterial { base_color: Color::srgb(0.62, 0.66, 0.66), base_color_texture: Some(atlas), perceptual_roughness: 0.5, reflectance: 0.3, double_sided: true, cull_mode: None, ..default() },
        extension: SeaLifeExt { life: SeaLifeUniform { mode: Vec4::new(1.0, 0.06, 9.0, 0.0) } },
    }
}

/// Модели рыб: `models/fish.glb` и атлас `textures/fish_atlas.png` (оба сделаны в Blender,
/// `tools/models/blender_fish.py`). Ресурс живёт, пока модели грузятся.
pub const FISH_MODEL_PATH: &str = "models/fish.glb";
#[derive(Resource)]
struct FishModels(Handle<bevy::gltf::Gltf>, Handle<Image>);

fn load_fish(mut commands: Commands, server: Res<AssetServer>) {
    if std::env::var("MRPG_FISH").is_ok_and(|v| v == "0") {
        return;
    }
    let (model, atlas) = (server.load(FISH_MODEL_PATH), server.load("textures/fish_atlas.png"));
    crate::loading::track(&model);
    crate::loading::track(&atlas);
    commands.insert_resource(FishModels(model, atlas));
}

// ---------------------------------------------------------------------------------------------
// Раскладка

/// Стайка рыб: центр бродит у дна, рыбы держатся вокруг.
#[derive(Component)]
struct School {
    kind: FishKind,
    /// Бычок сидит на дне и перебегает рывками: когда следующий рывок.
    dart: f32,
    center: Vec3,
    heading: f32,
    speed: f32,
    /// Куда стайка плывёт сейчас.
    goal: Vec3,
    seed: u64,
    /// Испуг 0..1 (рядом пловец).
    fright: f32,
}

#[derive(Component)]
struct Fish {
    school: Entity,
    /// Место в стайке (смещение от центра) и своя фаза.
    slot: Vec3,
    phase: f32,
    vel: Vec3,
}

const SCHOOLS_PER_KIND: usize = 3;
/// Стайки живут в кругу этого радиуса вокруг камеры (дальше их всё равно не видно).
const SCHOOL_RANGE: f32 = 70.0;

#[allow(clippy::too_many_arguments)]
fn spawn_sea_life(
    mut commands: Commands,
    models: Option<Res<FishModels>>,
    sea: Option<Res<crate::water::SeaLevel>>,
    server: Res<AssetServer>,
    gltfs: Res<Assets<bevy::gltf::Gltf>>,
    gltf_meshes: Res<Assets<bevy::gltf::GltfMesh>>,
    mut mats: ResMut<Assets<SeaLifeMaterial>>,
) {
    let (Some(models), Some(_)) = (models, sea) else { return };
    if matches!(server.get_load_state(&models.0), Some(bevy::asset::LoadState::Failed(_))) {
        warn!("нет {FISH_MODEL_PATH} — рыб не будет");
        commands.remove_resource::<FishModels>();
        return;
    }
    if !server.is_loaded_with_dependencies(&models.0) {
        return;
    }
    let Some(gltf) = gltfs.get(&models.0) else { return };
    let fish_mat = mats.add(fish_material(models.1.clone()));
    let mut seed = 1u64;
    let mut kinds = 0;
    for kind in FishKind::ALL {
        let name = format!("fish.{}", kind.key());
        let Some(mesh) = gltf.named_meshes.get(name.as_str()).and_then(|h| gltf_meshes.get(h)).and_then(|m| m.primitives.first()).map(|p| p.mesh.clone()) else {
            warn!("в {FISH_MODEL_PATH} нет {name}");
            continue;
        };
        kinds += 1;
        for _ in 0..SCHOOLS_PER_KIND {
            seed += 1;
            let school = commands
                .spawn((School { kind, dart: 0.0, center: Vec3::new(0.0, -1000.0, 0.0), heading: 0.0, speed: 0.6, goal: Vec3::ZERO, seed, fright: 0.0 }, Transform::default(), Visibility::Hidden))
                .id();
            let mut r = Rng(seed * 7919 + 3);
            for _ in 0..kind.count() {
                // Ставрида — плотной стайкой, бычки и зеленушки — поодиночке в паре метров друг от друга.
                let spread = match kind {
                    FishKind::Scad => Vec3::new(1.3, 0.4, 1.3),
                    FishKind::Goby => Vec3::new(2.6, 0.0, 2.6),
                    FishKind::Wrasse => Vec3::new(2.4, 0.5, 2.4),
                    _ => Vec3::new(1.9, 0.6, 1.9),
                };
                let slot = Vec3::new(r.range(-1.0, 1.0), r.range(-1.0, 1.0), r.range(-1.0, 1.0)) * spread;
                let size = kind.length() * r.range(0.8, 1.2);
                commands.spawn((
                    Fish { school, slot, phase: r.f() * 10.0, vel: Vec3::ZERO },
                    bevy::mesh::MeshTag::new((r.f() * 1023.0) as u32),
                    Mesh3d(mesh.clone()),
                    MeshMaterial3d(fish_mat.clone()),
                    Transform::from_xyz(0.0, -1000.0, 0.0).with_scale(Vec3::splat(size)),
                    Visibility::Hidden,
                    NotShadowCaster,
                ));
            }
        }
    }
    info!("Море: рыбы — {kinds} видов");
    commands.remove_resource::<FishModels>();
}

/// Выше этого рыбы не поднимаются (м, мир).
const TOP: f32 = WATER_Y - 1.2;

/// Случайная точка в воде рядом с `near` на подходящей виду глубине (или None).
fn water_spot(r: &mut Rng, near: Vec3, radius: f32, kind: FishKind) -> Option<Vec3> {
    for i in 0..14 {
        let a = r.range(0.0, std::f32::consts::TAU);
        let d = radius * r.f().sqrt();
        let p = Vec2::new(near.x + a.cos() * d, near.z + a.sin() * d);
        let ground = crate::level::ground_y(p.x, p.y);
        let depth = WATER_Y - ground;
        if depth < 1.6 || !crate::water::is_water(p.x, p.y) {
            continue;
        }
        // Бычки — на камнях и гальке, зеленушки — у скал и зарослей (первые попытки ищут их).
        let ground_kind = crate::seabed::ground_at(p.x, p.y).map(|(g, _)| g);
        let picky = i < 9;
        match kind {
            FishKind::Goby if picky && ground_kind.is_none_or(|g| g.sand > 0.5) => continue,
            FishKind::Wrasse if picky && ground_kind.is_none_or(|g| g.rock < 0.4) => continue,
            _ => {}
        }
        // Барабуля — у самого дна, бычок лежит на дне, кефаль и ставрида — в толще.
        let above = match kind {
            FishKind::RedMullet => r.range(0.25, 0.6),
            FishKind::Goby => 0.03,
            FishKind::Wrasse => r.range(0.4, 1.4).min((depth - 0.7).max(0.4)),
            _ => r.range(0.6, (depth - 0.7).max(0.7)),
        };
        // Под самой поверхностью рыбы сверху блестят на солнце, как обрывки бумаги: держатся глубже.
        return Some(Vec3::new(p.x, (ground + above).min(TOP), p.y));
    }
    None
}

#[allow(clippy::type_complexity)]
fn swim_schools(
    time: Res<Time>,
    cams: Query<(&GlobalTransform, &Camera), With<Camera3d>>,
    swimmers: Query<&Transform, (With<crate::player::LocalPlayer>, Without<Fish>, Without<School>)>,
    mut schools: Query<(Entity, &mut School)>,
    mut fish: Query<(&mut Fish, &mut Transform, &mut Visibility), Without<School>>,
) {
    let dt = time.delta_secs().min(0.1);
    if dt <= 0.0 {
        return;
    }
    let Some((cam, cam_fwd)) = cams.iter().find(|(_, c)| c.is_active).or_else(|| cams.iter().next()).map(|(t, _)| (t.translation(), t.forward().as_vec3())) else { return };
    // Камера далеко от моря — рыбы спят.
    let near_sea = crate::water::is_water(cam.x, cam.z) || (cam.y < 25.0 && [(12.0, 0.0), (-12.0, 0.0), (0.0, 12.0), (0.0, -12.0), (30.0, 0.0), (-30.0, 0.0), (0.0, 30.0), (0.0, -30.0)].iter().any(|(dx, dz)| crate::water::is_water(cam.x + dx, cam.z + dz)));
    // На съёмке камера летает отдельно от игрока: его не пугаемся (иначе стая у камеры
    // разбегается, едва появившись).
    let player = swimmers.iter().next().map(|t| t.translation + Vec3::Y * 1.0).filter(|_| std::env::var_os("MRPG_FAUNA_SHOT").is_none());
    let t = time.elapsed_secs();
    let mut centers: std::collections::HashMap<Entity, (Vec3, f32, f32, bool, FishKind)> = default();
    for (e, mut s) in &mut schools {
        let mut r = Rng(s.seed.wrapping_mul(6364136223846793005).wrapping_add((t * 0.37) as u64) | 1);
        let shot_far = std::env::var_os("MRPG_FAUNA_SHOT").is_some() && cam.y < WATER_Y && s.center.distance(cam) > 10.0;
        let far = s.center.distance(cam) > SCHOOL_RANGE || s.center.y < -500.0 || shot_far;
        if !near_sea {
            s.center.y = -1000.0;
            centers.insert(e, (s.center, s.heading, s.fright, false, s.kind));
            continue;
        }
        if far {
            // Новая стайка появляется в стороне, вне прямой видимости через густую воду.
            // Для съёмки (MRPG_FAUNA_SHOT) стайки появляются перед камерой, в нескольких метрах.
            let shot = std::env::var_os("MRPG_FAUNA_SHOT").is_some() && cam.y < WATER_Y;
            let flat = Vec3::new(cam_fwd.x, 0.0, cam_fwd.z).normalize_or(Vec3::NEG_Z);
            let (near, radius, min) = if shot { (cam + cam_fwd * 4.5, 2.0, 2.5) } else { (cam, SCHOOL_RANGE * 0.8, 18.0) };
            if let Some(mut p) = water_spot(&mut r, near, radius, s.kind).filter(|p| p.distance(cam) > min) {
                s.goal = p;
                if shot && !matches!(s.kind, FishKind::Goby | FishKind::RedMullet) {
                    // В кадре стайка идёт на уровне взгляда и поперёк него.
                    let ground = crate::level::ground_y(p.x, p.z);
                    p.y = near.y.clamp(ground + 0.5, TOP);
                    let side = Vec3::new(-flat.z, 0.0, flat.x) * if r.f() < 0.5 { 5.0 } else { -5.0 };
                    s.goal = p + side;
                }
                s.center = p;
            }
        }
        if s.center.distance(s.goal) < 1.5 || r.f() < dt * 0.05 {
            if let Some(g) = water_spot(&mut r, s.center, 14.0, s.kind) {
                s.goal = g;
            }
        }
        // На съёмке стайки кружат перед камерой, в паре метров от точки взгляда.
        if std::env::var_os("MRPG_FAUNA_SHOT").is_some() && cam.y < WATER_Y && !matches!(s.kind, FishKind::Goby | FishKind::RedMullet) {
            let a = t * 0.25 + s.seed as f32 * 1.7;
            let c = cam + cam_fwd * 4.5;
            let g = Vec3::new(c.x + a.cos() * 2.2, s.center.y, c.z + a.sin() * 2.2);
            if crate::water::is_water(g.x, g.z) {
                s.goal = g;
            }
        }
        // Пловец рядом — стайка уходит прочь, быстро.
        let mut to = s.goal - s.center;
        if let Some(pl) = player {
            let d = s.center - pl;
            if d.length() < 5.0 {
                s.fright = 1.0;
                to = Vec3::new(d.x, 0.0, d.z).normalize_or(Vec3::X) * 4.0;
            }
        }
        s.fright = (s.fright - dt * 0.4).max(0.0);
        let want = to.normalize_or_zero();
        let yaw_want = (-want.x).atan2(-want.z);
        let mut dy = yaw_want - s.heading;
        dy = (dy + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
        s.heading += dy.clamp(-1.5 * dt, 1.5 * dt) * (1.0 + 2.0 * s.fright);
        s.speed = match s.kind {
            // Бычки почти стоят на месте (перебегают по одному), зеленушки неспешно кружат у камней.
            FishKind::Goby => 0.06 + 1.2 * s.fright,
            FishKind::Wrasse => 0.25 + 1.8 * s.fright,
            _ => 0.5 + 2.6 * s.fright,
        };
        let fwd = Quat::from_rotation_y(s.heading) * Vec3::NEG_Z;
        let mut next = s.center + (fwd * s.speed + Vec3::Y * want.y * 0.3) * dt;
        // Не выходим на берег и не всплываем.
        let ground = crate::level::ground_y(next.x, next.z);
        if !crate::water::is_water(next.x, next.z) || WATER_Y - ground < 1.2 {
            s.goal = s.center - fwd * 6.0;
            next = s.center;
        }
        next.y = next.y.min(TOP).max((ground + 0.25).min(TOP));
        s.center = next;
        centers.insert(e, (s.center, s.heading, s.fright, true, s.kind));
    }
    for (mut f, mut tf, mut vis) in &mut fish {
        let Some(&(c, heading, fright, live, kind)) = centers.get(&f.school) else { continue };
        if !live {
            vis.set_if_neq(Visibility::Hidden);
            continue;
        }
        let rot = Quat::from_rotation_y(heading);
        if kind == FishKind::Goby {
            // Бычок лежит на дне и время от времени перебегает рывком на полметра-метр.
            let period = 2.5 + (f.phase * 0.37).fract() * 4.0;
            let hop = ((t + f.phase * 3.0) / period).floor();
            let mut hr = Rng((hop as i64 as u64).wrapping_mul(2654435761) ^ ((f.phase * 1000.0) as u64) | 1);
            let jump = Vec3::new(hr.range(-0.8, 0.8), 0.0, hr.range(-0.8, 0.8));
            let mut target = c + rot * (f.slot * (1.0 + 0.6 * fright)) + jump;
            target.y = crate::level::ground_y(target.x, target.z) + 0.02;
            if target.y > WATER_Y - 0.4 || tf.translation.y < -500.0 || tf.translation.distance(target) > 8.0 {
                tf.translation = target;
                f.vel = Vec3::ZERO;
            }
            let k = 1.0 - (-9.0 * dt).exp();
            let want_v = (target - tf.translation) * 7.0;
            let dv = (want_v.clamp_length_max(2.2) - f.vel) * k;
            f.vel += dv;
            tf.translation += f.vel * dt;
            tf.translation.y = tf.translation.y.max(crate::level::ground_y(tf.translation.x, tf.translation.z) + 0.02);
            let flat = Vec3::new(f.vel.x, 0.0, f.vel.z);
            if flat.length_squared() > 0.04 {
                let look = Transform::IDENTITY.looking_to(flat.normalize(), Vec3::Y).rotation;
                tf.rotation = tf.rotation.slerp(look, 1.0 - (-10.0 * dt).exp());
            }
            vis.set_if_neq(Visibility::Inherited);
            continue;
        }
        // Рыба гуляет вокруг своего места в стайке; испуганная стайка сжимается.
        let wobble = Vec3::new((t * 0.7 + f.phase).sin() * 0.35, (t * 0.5 + f.phase * 1.3).sin() * 0.15, (t * 0.6 + f.phase * 0.7).cos() * 0.35);
        let target = c + rot * (f.slot * (1.0 - 0.4 * fright) + wobble);
        let ground = crate::level::ground_y(target.x, target.z);
        let target = Vec3::new(target.x, target.y.min(WATER_Y - 0.35).max((ground + 0.15).min(WATER_Y - 0.35)), target.z);
        if tf.translation.y < -500.0 || tf.translation.distance(target) > 8.0 {
            tf.translation = target;
            f.vel = Vec3::ZERO;
        }
        let k = 1.0 - (-3.0 * dt).exp();
        let want_v = (target - tf.translation) * 2.0;
        let dv = (want_v - f.vel) * k;
        f.vel += dv;
        tf.translation += f.vel * dt;
        // Смотрит, куда плывёт (или туда же, что стайка, когда стоит).
        let dir = if f.vel.length_squared() > 0.01 { f.vel.normalize() } else { rot * Vec3::NEG_Z };
        let look = Transform::IDENTITY.looking_to(dir, Vec3::Y).rotation;
        tf.rotation = tf.rotation.slerp(look, 1.0 - (-6.0 * dt).exp());
        vis.set_if_neq(Visibility::Inherited);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fish_model_has_every_kind() {
        let glb = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/models/fish.glb")).expect("нет fish.glb");
        let n = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
        let json = std::str::from_utf8(&glb[20..20 + n]).unwrap();
        for kind in FishKind::ALL {
            assert!(json.contains(&format!("\"fish.{}\"", kind.key())), "нет fish.{}", kind.key());
        }
        assert!(json.contains("TEXCOORD_1"), "нет второй развёртки (изгиб хвоста)");
        assert!(std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/textures/fish_atlas.png")).exists());
    }

    #[test]
    fn every_fish_finds_water_along_the_coast() {
        for kind in FishKind::ALL {
            let mut r = Rng(77);
            let found = (0..60).filter_map(|i| water_spot(&mut r, Vec3::new(-300.0 + i as f32 * 12.0, WATER_Y, -235.0), 25.0, kind)).count();
            assert!(found > 5, "{kind:?}: {found}");
        }
    }
}

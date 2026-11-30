//! Морское дно у берегов Херсонеса: какой где грунт и какие водоросли на нём растут.
//!
//! Грунт (скала, галька, песок) считается одной и той же функцией здесь и в шейдере рельефа
//! (`shaders/surface.wesl`, `seabed_mix`): шум перенесён один в один, поэтому заросли стоят
//! там, где шейдер рисует нужный грунт. Пояса — как у юго-западного Крыма:
//! - у уреза и на камнях до 2–3 м — ульва (морской салат);
//! - на скале и валунах до 10 м — цистозира, главный «лес» Чёрного моря;
//! - на песке с 1,5 м — луга зостеры (морской травы);
//! - глубже 5 м, в тени камней — красная филлофора.
//!
//! Заросли строятся кусками вокруг камеры (как трава, `vegetation.rs`): карточки из атласа
//! `textures/vegetation/seaweed_atlas.png` (tools/vegetation/build_seaweed_atlas.py), качание —
//! вершинный шейдер подводной жизни (`shaders/sea_life.wesl`).

use crate::level::WATER_Y;
use crate::sea_life::{SeaLifeExt, SeaLifeMaterial, SeaLifeUniform};
use bevy::asset::RenderAssetUsages;
use bevy::light::NotShadowCaster;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::pbr::ExtendedMaterial;
use bevy::prelude::*;
use std::collections::HashMap;

// ---------------------------------------------------------------------------------------------
// Шум, одинаковый с шейдером (hash21 / vnoise / fbm из surface.wesl)

fn fract(x: f32) -> f32 {
    x - x.floor()
}

fn hash21(p: Vec2) -> f32 {
    let mut q = Vec2::new(fract(p.x * 123.34), fract(p.y * 456.21));
    let d = q.dot(q + Vec2::splat(45.32));
    q += Vec2::splat(d);
    fract(q.x * q.y)
}

fn vnoise(p: Vec2) -> f32 {
    let i = p.floor();
    let f = p - i;
    let u = f * f * (Vec2::splat(3.0) - 2.0 * f);
    let a = hash21(i);
    let b = hash21(i + Vec2::new(1.0, 0.0));
    let c = hash21(i + Vec2::new(0.0, 1.0));
    let d = hash21(i + Vec2::new(1.0, 1.0));
    let ab = a + (b - a) * u.x;
    let cd = c + (d - c) * u.x;
    ab + (cd - ab) * u.y
}

/// Тот же `fbm`, что в шейдере рельефа.
pub fn fbm(p: Vec2) -> f32 {
    let mut v = 0.0;
    let mut a = 0.5;
    let mut q = p;
    for _ in 0..4 {
        v += a * vnoise(q);
        q = q * 2.03 + Vec2::new(1.7, 9.2);
        a *= 0.5;
    }
    v
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Грунт в точке дна: доли скалы и песка (остальное — галька с ракушей).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ground {
    pub rock: f32,
    pub sand: f32,
}

/// Грунт по глубине (м от поверхности) и крутизне (1 − n.y). Та же формула — в шейдере.
pub fn ground_mix(x: f32, z: f32, depth: f32, slope: f32) -> Ground {
    let p = Vec2::new(x, z);
    // Скала: плиты и гряды известняка пятнами, на крутом — сплошь; у самого берега гуще
    // (валунные поля под обрывами).
    let rn = fbm(p * 0.045 + Vec2::new(3.1, 7.7)) + (fbm(p * 0.31) - 0.5) * 0.18;
    let shallow = (1.0 - smoothstep(0.5, 2.5, depth)) * 0.06;
    let rock = smoothstep(0.53, 0.66, rn + slope * 1.1 + shallow);
    // Песок: поляны в бухтах и глубже, где волна не выносит его к берегу.
    let sn = fbm(p * 0.028 + Vec2::new(11.3, 2.9)) + (fbm(p * 0.5) - 0.5) * 0.1;
    let sand = smoothstep(0.4, 0.58, sn + smoothstep(1.5, 6.0, depth) * 0.16 - slope * 1.5) * (1.0 - rock);
    Ground { rock, sand }
}

/// Грунт в точке карты (или None, если тут не море).
pub fn ground_at(x: f32, z: f32) -> Option<(Ground, f32)> {
    if !crate::water::is_water(x, z) {
        return None;
    }
    let y = crate::level::ground_y(x, z);
    let depth = WATER_Y - y;
    if depth < 0.3 {
        return None;
    }
    let (gx, gz) = (crate::level::ground_y(x + 0.5, z) - crate::level::ground_y(x - 0.5, z), crate::level::ground_y(x, z + 0.5) - crate::level::ground_y(x, z - 0.5));
    let ny = 1.0 / (1.0 + gx * gx + gz * gz).sqrt();
    Some((ground_mix(x, z, depth, 1.0 - ny), depth))
}

// ---------------------------------------------------------------------------------------------
// Заросли

/// Вид водоросли (номер — клетка атласа).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Weed {
    Cystoseira = 0,
    Zostera = 1,
    Ulva = 2,
    Phyllophora = 3,
}

/// Что растёт в точке (с поправкой на случай `roll` 0..1): вид и густота (0..1). `patch` —
/// крупные пятна зарослей (десятки метров), `clump` — куртины внутри пятна (два-четыре метра):
/// в середине куртины гуще и выше, к краю реже и ниже, между куртинами голый грунт.
pub fn weed_at(g: Ground, depth: f32, patch: f32, clump: f32, roll: f32) -> Option<(Weed, f32)> {
    if depth < 0.6 {
        return None;
    }
    let pebble = (1.0 - g.rock - g.sand).max(0.0);
    // Зостера: луга куртинами с плавными краями (поляны песка между ними).
    let meadow = smoothstep(0.44, 0.66, clump * 0.75 + patch * 0.45);
    let zostera = g.sand * smoothstep(1.2, 2.2, depth) * (1.0 - smoothstep(9.0, 12.0, depth)) * meadow;
    // Цистозира: кусты кучками на камне, в центре кучки — крупные.
    let bush = smoothstep(0.45, 0.66, clump);
    let cysto = (g.rock * 0.85 + pebble * 0.1) * (1.0 - smoothstep(9.0, 13.0, depth)) * smoothstep(0.36, 0.5, patch) * bush;
    let ulva = (g.rock * 0.45 + pebble * 0.25) * (1.0 - smoothstep(1.8, 3.2, depth)) * smoothstep(0.4, 0.6, patch) * smoothstep(0.35, 0.6, 1.0 - clump);
    let phyllo = (g.rock * 0.5 + pebble * 0.3) * smoothstep(4.5, 7.0, depth) * smoothstep(0.6, 0.72, 1.0 - clump);
    let total = zostera + cysto + ulva + phyllo;
    if total <= 0.0 || roll > total.min(0.95) {
        return None;
    }
    let mut r = roll / total.min(0.95) * total;
    for (w, k) in [(Weed::Zostera, zostera), (Weed::Cystoseira, cysto), (Weed::Ulva, ulva), (Weed::Phyllophora, phyllo)] {
        if r < k {
            return Some((w, k.min(1.0)));
        }
        r -= k;
    }
    None
}

const CHUNK: f32 = 12.0;
/// До какого расстояния от камеры растут заросли (под водой видно метров на 25).
const RADIUS: f32 = 44.0;
const STEP: f32 = 0.42;

#[derive(Resource, Default)]
struct Weeds {
    chunks: HashMap<(i32, i32), Entity>,
    material: Option<Handle<SeaLifeMaterial>>,
    next: f32,
}

fn hash2(x: i32, z: i32, s: u32) -> f32 {
    let mut h = (x as u32).wrapping_mul(374761393).rotate_left(13) ^ (z as u32).wrapping_mul(668265263) ^ s.wrapping_mul(2246822519).rotate_left(7);
    h = (h ^ (h >> 16)).wrapping_mul(0x85eb_ca6b);
    h = (h ^ (h >> 13)).wrapping_mul(0xc2b2_ae35);
    h ^= h >> 16;
    (h & 0xFFFFFF) as f32 / 16777216.0
}

/// Есть ли в куске хоть немного моря.
fn chunk_has_sea(k: (i32, i32)) -> bool {
    let x0 = k.0 as f32 * CHUNK;
    let z0 = k.1 as f32 * CHUNK;
    (0..3).any(|i| (0..3).any(|j| {
        let (x, z) = (x0 + (i as f32 + 0.5) * CHUNK / 3.0, z0 + (j as f32 + 0.5) * CHUNK / 3.0);
        crate::water::is_water(x, z) && crate::level::ground_y(x, z) < WATER_Y - 0.6
    }))
}

/// Размеры карточки вида: (ширина, высота) м — и разброс.
fn size_of(w: Weed, a: f32, b: f32) -> (f32, f32) {
    match w {
        Weed::Cystoseira => (0.5 + a * 0.45, 0.35 + b * b * 0.7),
        Weed::Zostera => (0.4 + a * 0.3, 0.5 + b * b * 0.7),
        Weed::Ulva => (0.35 + a * 0.25, 0.16 + b * 0.16),
        Weed::Phyllophora => (0.5 + a * 0.3, 0.3 + b * 0.25),
    }
}

/// Меш зарослей на куске дна: скрещённые карточки, низ — по нарисованному дну.
/// Куртины: шум в два-четыре метра.
fn clump_at(x: f32, z: f32) -> f32 {
    fbm(Vec2::new(x, z) * 0.32 + Vec2::new(17.9, 4.2)) * 0.7 + fbm(Vec2::new(x, z) * 0.9 + Vec2::new(3.3, 8.1)) * 0.3
}

pub fn weed_chunk(k: (i32, i32)) -> Option<Mesh> {
    let x0 = k.0 as f32 * CHUNK;
    let z0 = k.1 as f32 * CHUNK;
    let n = (CHUNK / STEP).ceil() as i32;
    let (mut pos, mut nrm, mut col, mut uv0, mut uv1, mut idx) = (Vec::<[f32; 3]>::new(), Vec::<[f32; 3]>::new(), Vec::<[f32; 4]>::new(), Vec::<[f32; 2]>::new(), Vec::<[f32; 2]>::new(), Vec::<u32>::new());
    for iz in 0..n {
        for ix in 0..n {
            let gx = (x0 / STEP) as i32 + ix;
            let gz = (z0 / STEP) as i32 + iz;
            // Сдвиг шире клетки: иначе растения стоят по сетке ровными рядами.
            let x = x0 + (ix as f32 + hash2(gx, gz, 1) * 1.8 - 0.4) * STEP;
            let z = z0 + (iz as f32 + hash2(gx, gz, 2) * 1.8 - 0.4) * STEP;
            let Some((g, depth)) = ground_at(x, z) else { continue };
            let patch = fbm(Vec2::new(x, z) * 0.12 + Vec2::new(5.3, 1.1));
            let clump = clump_at(x, z);
            let Some((w, dens)) = weed_at(g, depth, patch, clump, hash2(gx, gz, 3)) else { continue };
            // На краю луга зостера не рассыпана поодиночке, а редеет кучками.
            if w == Weed::Zostera && dens < 0.75 && fbm(Vec2::new(x, z) * 1.5 + Vec2::new(9.4, 2.2)) < 0.62 - dens * 0.55 {
                continue;
            }
            let (mut wd, mut h) = size_of(w, hash2(gx, gz, 6), hash2(gx, gz, 7));
            // В середине куртины растения выше и пышнее, к краю — мельче.
            let core = smoothstep(0.1, 0.8, dens);
            h *= 0.45 + 0.85 * core;
            wd *= 0.7 + 0.45 * core;
            let cell = w as usize;
            let (cu, cv) = ((cell % 2) as f32 * 0.5, (cell / 2) as f32 * 0.5);
            let quads = if w == Weed::Cystoseira || (w == Weed::Zostera && hash2(gx, gz, 13) < 0.4) { 3 } else { 2 };
            // Наклон всего растения: по течению (общий снос) и чуть в свою сторону.
            let la = hash2(gx, gz, 14) * std::f32::consts::TAU;
            let lean_amt = match w {
                Weed::Zostera => 0.12 + 0.4 * hash2(gx, gz, 15),
                Weed::Cystoseira => 0.05 + 0.2 * hash2(gx, gz, 15),
                _ => 0.04 + 0.1 * hash2(gx, gz, 15),
            };
            let tilt = (Vec3::new(la.cos(), 0.0, la.sin()) * 0.6 + Vec3::new(0.78, 0.0, 0.62) * 0.4) * lean_amt * h;
            let phase = hash2(gx, gz, 5);
            let yaw0 = hash2(gx, gz, 8) * std::f32::consts::TAU;
            let shade = 0.8 + hash2(gx, gz, 9) * 0.4;
            // Глубже — темнее и холоднее (меньше красного света); на мелководье ярче.
            let deep = smoothstep(1.0, 9.0, depth);
            // Под водой свет сине-зелёный, и золотисто-бурая цистозира в нём сереет: цвет
            // в вершинах возвращает ей охру, зостере — сочную зелень.
            let base = match w {
                Weed::Cystoseira => Vec3::new(1.3, 1.02, 0.5),
                Weed::Zostera => Vec3::new(1.05, 1.05, 0.7),
                Weed::Ulva => Vec3::new(1.05, 1.1, 0.75),
                Weed::Phyllophora => Vec3::new(1.25, 0.85, 0.85),
            };
            let tint = base * Vec3::new(1.0 - 0.2 * deep, 1.0 - 0.08 * deep, 1.0) * shade * 0.9;
            let flex_k = (h / 0.6).clamp(0.3, 1.8);
            for q in 0..quads {
                let a = yaw0 + q as f32 * std::f32::consts::PI / quads as f32 + (hash2(gx + q, gz - q, 10) - 0.5) * 0.4;
                let dir = Vec3::new(a.cos(), 0.0, a.sin());
                let side_n = Vec3::new(-a.sin(), 0.0, a.cos());
                // Ленты зостеры клонятся по течению, кусты стоят.
                let lean = if w == Weed::Zostera { 0.35 } else { 0.12 };
                let back = side_n * (hash2(gx - q, gz + q, 11) - 0.5) * 2.0 * lean * h;
                let flip = hash2(gx + 3 * q, gz, 12) < 0.5;
                let start = pos.len() as u32;
                const ROWS: u32 = 4;
                for row in 0..=ROWS {
                    let t = row as f32 / ROWS as f32;
                    for (s, u) in [(-0.5f32, 0.0f32), (0.5, 1.0)] {
                        let px = x + dir.x * s * wd + (back.x + tilt.x) * t * t;
                        let pz = z + dir.z * s * wd + (back.z + tilt.z) * t * t;
                        let gy = crate::level::mesh_y(px, pz);
                        pos.push([px, gy - 0.03 + h * t, pz]);
                        let nn = (Vec3::Y * 0.6 + side_n * if q % 2 == 0 { 0.4 } else { -0.4 }).normalize();
                        nrm.push(nn.to_array());
                        let lift = 0.62 + 0.38 * t.sqrt();
                        col.push([tint.x * lift, tint.y * lift, tint.z * lift, 1.0]);
                        let uu = if flip { 1.0 - u } else { u };
                        uv0.push([cu + 0.004 + uu * 0.492, cv + 0.497 - t * 0.494]);
                        uv1.push([t.powf(1.4) * flex_k, phase]);
                    }
                }
                for row in 0..ROWS {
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

pub struct SeabedPlugin;

impl Plugin for SeabedPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Weeds>().add_systems(Update, update_weeds);
    }
}

fn update_weeds(
    mut commands: Commands,
    time: Res<Time>,
    mut weeds: ResMut<Weeds>,
    cameras: Query<(&GlobalTransform, &Camera), With<Camera3d>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut mats: ResMut<Assets<SeaLifeMaterial>>,
    mut images: ResMut<Assets<Image>>,
) {
    if std::env::var("MRPG_WEEDS").as_deref() == Ok("0") || crate::level::active() != crate::level::LevelKind::Chersonesus {
        return;
    }
    let now = time.elapsed_secs();
    if now < weeds.next {
        return;
    }
    weeds.next = now + 0.2;
    let Some(cam) = cameras.iter().find(|(_, c)| c.is_active).or_else(|| cameras.iter().next()).map(|(t, _)| t.translation()) else { return };
    let material = weeds
        .material
        .get_or_insert_with(|| {
            let atlas = crate::vegetation::load_image(&mut images, "textures/vegetation/seaweed_atlas.png", true, true);
            mats.add(ExtendedMaterial {
                base: StandardMaterial {
                    base_color: Color::WHITE,
                    base_color_texture: Some(atlas),
                    alpha_mode: AlphaMode::Mask(0.45),
                    double_sided: false,
                    cull_mode: None,
                    perceptual_roughness: 0.75,
                    reflectance: 0.2,
                    // Тонкие слоевища просвечивают.
                    diffuse_transmission: 0.3,
                    ..default()
                },
                // Медленная зыбь у дна.
                extension: SeaLifeExt { life: SeaLifeUniform { mode: Vec4::new(0.0, 0.16, 0.75, 0.0) } },
            })
        })
        .clone();
    let center = |k: (i32, i32)| Vec2::new((k.0 as f32 + 0.5) * CHUNK, (k.1 as f32 + 0.5) * CHUNK);
    let cam2 = Vec2::new(cam.x, cam.z);
    // Высоко над морем зарослей всё равно не видно.
    let high = cam.y > WATER_Y + 40.0;
    let keys: Vec<_> = weeds.chunks.keys().copied().collect();
    for k in keys {
        if high || center(k).distance(cam2) > RADIUS + CHUNK {
            if let Some(e) = weeds.chunks.remove(&k) {
                commands.entity(e).despawn();
            }
        }
    }
    if high {
        return;
    }
    let (cx, cz) = ((cam.x / CHUNK).floor() as i32, (cam.z / CHUNK).floor() as i32);
    let r = (RADIUS / CHUNK).ceil() as i32;
    let mut todo: Vec<((i32, i32), f32)> = Vec::new();
    for dz in -r..=r {
        for dx in -r..=r {
            let k = (cx + dx, cz + dz);
            let d = center(k).distance(cam2);
            if d <= RADIUS && !weeds.chunks.contains_key(&k) {
                todo.push((k, d));
            }
        }
    }
    todo.sort_by(|a, b| a.1.total_cmp(&b.1));
    for (k, _) in todo.into_iter().take(3) {
        let mesh = if chunk_has_sea(k) { weed_chunk(k) } else { None };
        let e = match mesh {
            Some(m) => commands.spawn((Mesh3d(meshes.add(m)), MeshMaterial3d(material.clone()), Transform::IDENTITY, NotShadowCaster)).id(),
            None => commands.spawn(Transform::IDENTITY).id(),
        };
        weeds.chunks.insert(k, e);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn noise_matches_shader_range() {
        let mut lo: f32 = 1.0;
        let mut hi: f32 = 0.0;
        for i in 0..2000 {
            let v = fbm(Vec2::new(i as f32 * 0.37, i as f32 * 0.11 - 40.0));
            lo = lo.min(v);
            hi = hi.max(v);
        }
        assert!(lo > 0.0 && hi < 1.0 && hi - lo > 0.4, "{lo} {hi}");
    }

    #[test]
    fn every_weed_grows_somewhere_along_the_coast() {
        let mut seen: HashMap<Weed, usize> = HashMap::new();
        let mut grounds = (0, 0, 0);
        let mut z = -900.0;
        while z < 900.0 {
            let mut x = -900.0;
            while x < 900.0 {
                if let Some((g, depth)) = ground_at(x, z) {
                    if g.rock > 0.5 {
                        grounds.0 += 1;
                    } else if g.sand > 0.5 {
                        grounds.1 += 1;
                    } else {
                        grounds.2 += 1;
                    }
                    let patch = fbm(Vec2::new(x, z) * 0.12 + Vec2::new(5.3, 1.1));
                    let clump = clump_at(x, z);
                    for roll in [0.05, 0.25, 0.5, 0.75] {
                        if let Some((w, _)) = weed_at(g, depth, patch, clump, roll) {
                            *seen.entry(w).or_default() += 1;
                        }
                    }
                }
                x += 3.0;
            }
            z += 3.0;
        }
        for w in [Weed::Cystoseira, Weed::Zostera, Weed::Ulva, Weed::Phyllophora] {
            assert!(seen.get(&w).copied().unwrap_or(0) > 200, "{w:?}: {seen:?}");
        }
        assert!(grounds.0 > 500 && grounds.1 > 500 && grounds.2 > 500, "скала/песок/галька: {grounds:?}");
    }

    #[test]
    fn a_shore_chunk_has_weeds() {
        // Где-нибудь вдоль берега у города кусок с зарослями найдётся.
        let found = (-40..40).any(|i| (-40..40).any(|j| chunk_has_sea((i, j)) && weed_chunk((i, j)).is_some_and(|m| m.count_vertices() > 500)));
        assert!(found);
    }
}

#[cfg(test)]
mod spots {
    use super::*;

    /// Места для снимков: `cargo test --bin medieval_rpg seabed::spots -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn print_shot_spots() {
        let mut found: Vec<(String, Vec3)> = Vec::new();
        let mut z = -400.0;
        while z < 600.0 {
            let mut x = -500.0;
            while x < 600.0 {
                if let Some((g, depth)) = ground_at(x, z) {
                    let kind = if g.rock > 0.7 { "скала" } else if g.sand > 0.7 { "песок" } else { "галька" };
                    if (2.0..7.0).contains(&depth) && found.iter().filter(|(k, _)| k == kind).count() < 6 && found.iter().all(|(_, p)| p.distance(Vec3::new(x, 0.0, z)) > 60.0) {
                        found.push((kind.to_string(), Vec3::new(x, WATER_Y - depth, z)));
                    }
                }
                x += 7.0;
            }
            z += 7.0;
        }
        for (k, p) in found {
            println!("{k}: {p}");
        }
    }
}


//! Дойдёт ли тень меша до того, что видно в кадре.
//!
//! Каскад теней солнца — коробка вокруг своего куска кадра, намного больше самого куска: кадр —
//! клин в сторону взгляда, а в коробку попадает и всё, что сбоку и за спиной. Bevy рисует в карту
//! теней всю коробку, хотя тени оттуда в кадр не попадают. То же с огнём: у факела шесть граней
//! куба, а камера видит землю только под частью из них.
//!
//! Проверка точная. Меш не нужен, если он целиком за одной из граней кадра, а свет, летя дальше,
//! уходит от этой грани наружу: тогда за ней вся его тень. Точка тени берётся в карте чуть в
//! стороне (сдвиг по нормали и размытие края), поэтому грани раздвинуты на запас. Тени в кадре те
//! же.
//!
//! `MRPG_SHADOW_REACH=0` — рисовать всю коробку, как раньше (для замеров «до/после»).

use bevy::camera::primitives::{Aabb, Frustum};
use bevy::camera::visibility::RenderLayers;
use bevy::math::{Affine3A, Vec3A, Vec4};
use bevy::prelude::*;

/// Включена ли проверка (`MRPG_SHADOW_REACH=0` — нет).
pub fn enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !std::env::var("MRPG_SHADOW_REACH").is_ok_and(|v| v.trim() == "0"))
}

/// Наибольшее расстояние точек меша внутрь от грани `plane` (отрицательное — меш весь снаружи).
#[inline]
fn depth_inside(plane: Vec4, center: Vec4, aabb: &Aabb, affine: &Affine3A) -> f32 {
    plane.dot(center) + aabb.relative_radius(&Vec3A::from_vec4(plane), &affine.matrix3)
}

/// Грани куска кадра, которые не пускают в него тени от солнца.
#[derive(Clone, Debug, Default)]
pub struct SunReach {
    planes: [Vec4; 6],
    count: usize,
}

impl SunReach {
    /// Кусок кадра от `near` до `far` метров перед камерой; `to` — куда летит свет, `margin` —
    /// на сколько метров в стороне от точки кадра читается карта теней.
    pub fn new(frustum: &Frustum, camera: &GlobalTransform, (near, far): (f32, f32), to: Vec3A, margin: f32) -> Self {
        let forward = Vec3A::from(*camera.forward());
        let at = forward.dot(camera.translation_vec3a());
        let sides = [0, 1, 2, 3].map(|i| frustum.half_spaces[i].normal_d());
        let mut out = SunReach::default();
        for plane in sides.into_iter().chain([forward.extend(-at - near), (-forward).extend(at + far)]) {
            // Свет, летящий от грани внутрь кадра, приносит тень и снаружи — такая грань не в счёт.
            if Vec3A::from_vec4(plane).dot(to) <= 0.0 {
                out.planes[out.count] = plane + Vec4::W * margin;
                out.count += 1;
            }
        }
        out
    }

    /// Тень меша в этот кусок кадра точно не попадает.
    #[inline]
    pub fn misses(&self, aabb: &Aabb, affine: &Affine3A) -> bool {
        let center = affine.transform_point3a(aabb.center).extend(1.0);
        self.planes[..self.count].iter().any(|&p| depth_inside(p, center, aabb, affine) < 0.0)
    }
}

/// Насколько шире грани куба берём то, что под ней видно: край тени размыт, и точка у края грани
/// читает и соседнюю.
const FACE_WIDER: f32 = 1.06;

/// Огонь (точечный свет) и кадр одной камеры.
#[derive(Clone, Debug)]
pub struct LampReach {
    light: Vec3A,
    range: f32,
    margin: f32,
    /// Бока, верх, низ и ближняя грань кадра, раздвинутые на запас, и глубина света за каждой.
    planes: [(Vec4, f32); 5],
    /// Глаз и рёбра кадра (только у перспективной камеры).
    cone: Option<(Vec3A, [Vec3A; 4])>,
}

impl LampReach {
    pub fn new(frustum: &Frustum, camera: &GlobalTransform, light: Vec3A, range: f32) -> Self {
        // Сдвиг по нормали и размытие растут с расстоянием до огня: это доли процента от него.
        let margin = 0.05 + 0.02 * range;
        let planes = [0, 1, 2, 3, 4].map(|i| {
            let p = frustum.half_spaces[i].normal_d() + Vec4::W * margin;
            (p, p.dot(light.extend(1.0)))
        });
        let [left, right, top, bottom] = [0, 1, 2, 3].map(|i| frustum.half_spaces[i].normal());
        let forward = Vec3A::from(*camera.forward());
        // У ортогональной камеры бока параллельны, и рёбра не сходятся в глаз.
        let cone = (left.dot(right) > -0.9999 && top.dot(bottom) > -0.9999).then(|| {
            let edges = [(left, top), (top, right), (right, bottom), (bottom, left)].map(|(a, b)| {
                let e = a.cross(b).normalize_or_zero();
                if e.dot(forward) < 0.0 { -e } else { e }
            });
            (camera.translation_vec3a(), edges)
        });
        LampReach { light, range, margin, planes, cone }
    }

    /// Тень меша от этого огня в кадр точно не попадает.
    #[inline]
    pub fn misses(&self, aabb: &Aabb, affine: &Affine3A) -> bool {
        let center = affine.transform_point3a(aabb.center).extend(1.0);
        self.planes.iter().any(|&(p, light)| {
            let d = depth_inside(p, center, aabb, affine);
            // Меш снаружи и не ближе к грани, чем огонь: лучи за ним уходят ещё дальше.
            d < 0.0 && d <= light
        })
    }

    /// Под гранью куба, что смотрит вдоль оси `axis`, в кадре точно ничего не видно.
    pub fn face_misses(&self, axis: Vec3A) -> bool {
        let u = Vec3A::new(axis.y.abs(), axis.z.abs(), axis.x.abs());
        let v = axis.cross(u);
        // Всё освещённое под гранью — внутри пирамиды от огня до дальности света.
        let corners = [(1.0, 1.0), (1.0, -1.0), (-1.0, 1.0), (-1.0, -1.0)].map(|(a, b)| self.light + (axis + (u * a + v * b) * FACE_WIDER) * self.range);
        if self.planes.iter().any(|&(p, light)| light < 0.0 && corners.iter().all(|c| p.dot(c.extend(1.0)) < 0.0)) {
            return true;
        }
        // Или весь кадр — по другую сторону одного из боков этой пирамиды.
        let Some((eye, edges)) = &self.cone else { return false };
        [u, -u, v, -v].into_iter().any(|side| {
            let n = axis * FACE_WIDER - side;
            n.dot(*eye - self.light) + self.margin * n.length() < 0.0 && edges.iter().all(|e| n.dot(*e) <= 0.0)
        })
    }
}

/// Кадры включённых 3D-камер, которые видят слои `mask`, для огня в точке `light`.
pub fn lamp_views<'a>(cameras: impl Iterator<Item = (&'a Camera, &'a Frustum, &'a GlobalTransform, Option<&'a RenderLayers>)>, mask: &RenderLayers, light: Vec3A, range: f32) -> Vec<LampReach> {
    cameras
        .filter(|(camera, _, _, layers)| camera.is_active && layers.unwrap_or_default().intersects(mask))
        .map(|(_, frustum, transform, _)| LampReach::new(frustum, transform, light, range))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::camera::primitives::CUBE_MAP_FACES;
    use bevy::camera::{CameraProjection, PerspectiveProjection};

    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> f32 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 40) as f32 / (1u64 << 24) as f32
        }
        fn range(&mut self, a: f32, b: f32) -> f32 {
            a + (b - a) * self.next()
        }
        fn vec(&mut self, r: f32) -> Vec3A {
            Vec3A::new(self.range(-r, r), self.range(-r, r), self.range(-r, r))
        }
        fn rotation(&mut self) -> Quat {
            Quat::from_euler(EulerRot::YXZ, self.range(-3.1, 3.1), self.range(-1.4, 1.4), self.range(-3.1, 3.1))
        }
    }

    fn camera(rng: &mut Rng) -> (GlobalTransform, Frustum, PerspectiveProjection) {
        let at = rng.vec(20.0);
        let turn = Quat::from_euler(EulerRot::YXZ, rng.range(-3.1, 3.1), rng.range(-0.9, 0.9), 0.0);
        let transform = GlobalTransform::from(Transform::from_translation(at.into()).with_rotation(turn));
        let projection = PerspectiveProjection { fov: rng.range(0.6, 1.7), aspect_ratio: rng.range(0.8, 2.2), near: 0.1, far: 450.0, ..default() };
        let frustum = projection.compute_frustum(&transform);
        (transform, frustum, projection)
    }

    fn mesh(rng: &mut Rng, spread: f32) -> (Aabb, Affine3A) {
        let half = Vec3A::new(rng.range(0.05, 4.0), rng.range(0.05, 4.0), rng.range(0.05, 4.0));
        let aabb = Aabb { center: rng.vec(1.0), half_extents: half };
        (aabb, Affine3A::from_rotation_translation(rng.rotation(), rng.vec(spread).into()))
    }

    fn point_in(rng: &mut Rng, aabb: &Aabb, affine: &Affine3A) -> Vec3A {
        affine.transform_point3a(aabb.center + aabb.half_extents * rng.vec(1.0))
    }

    /// Видна ли точка камере на глубине от `near` до `far`.
    fn seen(p: Vec3A, t: &GlobalTransform, proj: &PerspectiveProjection, near: f32, far: f32) -> bool {
        let v = t.affine().inverse().transform_point3a(p);
        let h = (proj.fov * 0.5).tan() * -v.z;
        (near..=far).contains(&-v.z) && v.y.abs() <= h && v.x.abs() <= h * proj.aspect_ratio
    }

    /// Ни один отброшенный меш не бросает тень в свой кусок кадра, а отбрасывается много.
    #[test]
    fn sun_shadows_in_the_frame_are_kept() {
        let mut rng = Rng(0x1234_5678_9abc_def1);
        let (mut culled, mut total) = (0, 0);
        for _ in 0..4000 {
            let (t, frustum, proj) = camera(&mut rng);
            let to = (Vec3A::new(rng.range(-1.0, 1.0), rng.range(-1.2, -0.05), rng.range(-1.0, 1.0))).normalize();
            let near = rng.range(0.0, 30.0);
            let far = near + rng.range(5.0, 60.0);
            let reach = SunReach::new(&frustum, &t, (near, far), to, 0.5);
            let (aabb, affine) = mesh(&mut rng, 60.0);
            total += 1;
            if !reach.misses(&aabb, &affine) {
                continue;
            }
            culled += 1;
            for _ in 0..200 {
                let q = point_in(&mut rng, &aabb, &affine) + to * rng.range(0.0, 150.0);
                assert!(!seen(q, &t, &proj, near, far), "тень отброшенного меша видна в кадре");
            }
        }
        assert!(culled * 2 > total, "отброшено всего {culled} из {total}");
    }

    #[test]
    fn lamp_shadows_in_the_frame_are_kept() {
        let mut rng = Rng(0x0dd_ba11_c0de_5eed);
        let (mut culled, mut total, mut faces) = (0, 0, 0);
        for _ in 0..4000 {
            let (t, frustum, proj) = camera(&mut rng);
            let light = t.translation_vec3a() + rng.vec(14.0);
            let range = rng.range(4.0, 14.0);
            let reach = LampReach::new(&frustum, &t, light, range);
            let affine = Affine3A::from_rotation_translation(rng.rotation(), (light + rng.vec(range * 0.6)).into());
            let aabb = Aabb { center: Vec3A::ZERO, half_extents: Vec3A::new(rng.range(0.05, 2.0), rng.range(0.05, 2.0), rng.range(0.05, 2.0)) };
            total += 1;
            if reach.misses(&aabb, &affine) {
                culled += 1;
                for _ in 0..200 {
                    // Тень: дальше меша по лучу от огня, но не дальше, чем огонь светит.
                    let ray = point_in(&mut rng, &aabb, &affine) - light;
                    let q = light + ray * rng.range(1.0, (range / ray.length().max(1e-3)).max(1.0));
                    assert!(!seen(q, &t, &proj, 0.0, 450.0), "тень отброшенного меша видна в кадре");
                }
            }
            for face in &CUBE_MAP_FACES {
                let axis = Vec3A::from(face.target);
                if !reach.face_misses(axis) {
                    continue;
                }
                faces += 1;
                for _ in 0..60 {
                    let dir = rng.vec(1.0).normalize_or_zero();
                    let along = dir.dot(axis);
                    // Лучи под этой гранью: ось куба — самая длинная.
                    if along < dir.abs().max_element() - 1e-4 {
                        continue;
                    }
                    let q = light + dir * rng.range(0.0, range);
                    assert!(!seen(q, &t, &proj, 0.0, 450.0), "под отброшенной гранью есть видимая точка");
                }
            }
        }
        assert!(culled * 4 > total, "отброшено всего {culled} из {total}");
        assert!(faces > total, "отброшено всего {faces} граней на {total} огней");
    }

    /// Меш между солнцем и кадром (за верхней гранью) остаётся: его тень падает в кадр.
    #[test]
    fn a_roof_above_the_view_still_casts() {
        let t = GlobalTransform::from(Transform::from_xyz(0.0, 1.7, 0.0));
        let proj = PerspectiveProjection { fov: 1.0, aspect_ratio: 1.6, near: 0.1, far: 450.0, ..default() };
        let frustum = proj.compute_frustum(&t);
        let down = Vec3A::new(0.0, -1.0, 0.0);
        let reach = SunReach::new(&frustum, &t, (0.0, 30.0), down, 0.5);
        let aabb = Aabb { center: Vec3A::ZERO, half_extents: Vec3A::splat(0.5) };
        let at = |x: f32, y: f32, z: f32| Affine3A::from_translation(Vec3::new(x, y, z));
        assert!(!reach.misses(&aabb, &at(0.0, 40.0, -10.0)), "крыша над видимой землёй");
        assert!(reach.misses(&aabb, &at(0.0, 40.0, 10.0)), "крыша за спиной");
        assert!(reach.misses(&aabb, &at(0.0, 0.0, -40.0)), "дальше своего куска кадра");
        assert!(reach.misses(&aabb, &at(0.0, -20.0, -10.0)), "под землёй: свет уходит вниз");
    }
}

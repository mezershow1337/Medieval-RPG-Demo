//! Дальние тени солнца рисуются через кадр — и остаются теми же.
//!
//! Тени солнца — карты глубины (каскады): ближние для первых метров кадра, дальние для улиц и крыш
//! вдали. Дороже всех дальний — в его коробку попадает полгорода, — а от кадра к кадру в нём почти
//! ничего не меняется: дома стоят, и Bevy двигает карту только целыми её точками, так что стена
//! ложится в те же точки карты, что и раньше.
//!
//! Поэтому дальний каскад рисуется в одном кадре, а в следующем берётся прежний: та же карта и та же
//! матрица, с которой она нарисована. Тени всего, что стоит, те же до точки. Тень того, кто идёт,
//! отстаёт на один кадр — на пару сантиметров; каскад начинается не ближе [`NEAR`], и там это
//! меньше точки экрана.
//!
//! Прежний каскад годится, только если закрывает весь свой кусок нового кадра и в нём есть всё, что
//! бросает туда тень (камера могла повернуться, [`Drawn::covers`]), — а нет, рисуется новый, как
//! всегда. Чтобы годился почти всегда, каскад рисуется с запасом на поворот камеры: по глубине и по
//! мешам за краем кадра ([`Turns::margin`]). Точка карты от запаса не крупнеет.
//!
//! `MRPG_CASCADE_TURNS=0` — все каскады в каждом кадре, как у Bevy (для замеров «до/после»).

use bevy::light::cascade::Cascade;
use bevy::light::{CascadeShadowConfig, Cascades, SimulationLightSystems};
use bevy::math::Vec3A;
use bevy::pbr::{LightEntity, ViewLightEntities, ViewShadowBindings};
use bevy::platform::collections::{HashMap, HashSet};
use bevy::prelude::*;
use bevy::render::extract_resource::{ExtractResource, ExtractResourcePlugin};
use bevy::render::render_resource::TextureId;
use bevy::render::renderer::render_system;
use bevy::render::view::{ExtractedView, RetainedViewEntity};
use bevy::render::{Render, RenderApp, RenderSystems};
use std::sync::atomic::{AtomicBool, Ordering};

/// Каскад, кусок кадра которого начинается ближе, рисуется в каждом кадре, м. С этого расстояния шаг
/// идущего человека за кадр (2 см) — меньше половины точки экрана.
const NEAR: f32 = 25.0;

pub struct CascadeTurnsPlugin;

impl Plugin for CascadeTurnsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Turns>();
        if std::env::var("MRPG_CASCADE_TURNS").is_ok_and(|v| v.trim() == "0") {
            info!("Тени солнца: все каскады в каждом кадре (MRPG_CASCADE_TURNS=0)");
            return;
        }
        app.add_plugins(ExtractResourcePlugin::<Turns>::default()).add_systems(
            PostUpdate,
            take_turns.after(SimulationLightSystems::UpdateDirectionalLightCascades).before(SimulationLightSystems::UpdateLightFrusta),
        );
        if let Some(render) = app.get_sub_app_mut(RenderApp) {
            render.add_systems(Render, skip_held.in_set(RenderSystems::Render).before(render_system));
        }
    }
}

static OFF: AtomicBool = AtomicBool::new(false);

/// Все каскады в каждом кадре, как раньше, — для снимка сравнения (`MRPG_TOUR_AB=far`).
pub fn set_off(off: bool) {
    OFF.store(off, Ordering::Relaxed);
}

/// Какие каскады в этом кадре прежние.
#[derive(Resource, ExtractResource, Clone, Default)]
#[extract_app(RenderApp)]
pub struct Turns {
    held: HashSet<RetainedViewEntity>,
    margins: HashMap<RetainedViewEntity, f32>,
}

impl Turns {
    /// Запас каскада на поворот камеры, м: тени мешей, которые ложатся так близко от куска кадра, в нём
    /// тоже нужны — в следующем кадре их может стать видно.
    pub fn margin(&self, light: Entity, view: Entity, cascade: usize) -> f32 {
        self.margins.get(&key(light, view, cascade)).copied().unwrap_or(0.0)
    }
}

/// Имя каскада — то же, что даёт ему `prepare_lights` в Bevy.
fn key(light: Entity, view: Entity, cascade: usize) -> RetainedViewEntity {
    RetainedViewEntity::new(light.into(), Some(view.into()), cascade as u32)
}

/// Нарисованный каскад.
struct Drawn {
    cascade: Cascade,
    /// Углы его куска кадра.
    corners: [Vec3A; 8],
    margin: f32,
}

impl Drawn {
    /// Каскад `cascade` Bevy с запасом по глубине: его дальняя и ближняя грани стоят вплотную к куску
    /// кадра, и любой поворот вывел бы из коробки что-нибудь видное.
    fn new(cascade: &Cascade, corners: [Vec3A; 8], margin: f32) -> Self {
        let depth = cascade.clip_from_cascade.z_axis.z.recip() + 2.0 * margin;
        let mut c = cascade.clone();
        c.clip_from_cascade.z_axis.z = depth.recip();
        // Начало каскада — на его ближней грани: отодвигаем к солнцу.
        let toward_sun = cascade.world_from_cascade.z_axis * margin;
        c.world_from_cascade.w_axis += toward_sun;
        // Глубина точки — единица минус её расстояние от ближней грани в долях всей глубины.
        let squeeze = c.clip_from_cascade.z_axis.z / cascade.clip_from_cascade.z_axis.z;
        let row = cascade.clip_from_world.row(2) * squeeze + Vec4::W * (1.0 - squeeze - margin * c.clip_from_cascade.z_axis.z);
        for (i, v) in row.to_array().into_iter().enumerate() {
            c.clip_from_world.col_mut(i).z = v;
        }
        Self { cascade: c, corners, margin }
    }

    /// Закрывает ли карта весь новый кусок кадра (углы `corners`) и нарисовано ли в ней всё, что
    /// бросает туда тень. Солнце за кадр почти не сдвигается, а перевели часы — нужен новый.
    fn covers(&self, corners: &[Vec3A; 8], fresh: &Cascade) -> bool {
        let sun = |c: &Cascade| c.world_from_cascade.z_axis.truncate();
        // Две точки карты с краю — на размытие края тени.
        let edge = 1.0 - 2.0 * self.cascade.texel_size * self.cascade.clip_from_cascade.x_axis.x;
        self.cascade.texel_size == fresh.texel_size
            && sun(&self.cascade).dot(sun(fresh)) > 0.99999
            && moved(&self.corners, corners) <= self.margin
            && corners.iter().all(|&c| {
                let p = self.cascade.clip_from_world.project_point3a(c);
                p.x.abs() <= edge && p.y.abs() <= edge && (0.0..=1.0).contains(&p.z)
            })
    }
}

/// Насколько сдвинулся кусок кадра: дальше любого его угла не сдвинется ни одна его точка.
fn moved(from: &[Vec3A; 8], to: &[Vec3A; 8]) -> f32 {
    from.iter().zip(to).map(|(a, b)| a.distance(*b)).fold(0.0, f32::max)
}

/// Каскады по очереди: чётные — в чётных кадрах, нечётные — в нечётных.
fn take_turns(
    cams: Query<(&GlobalTransform, &Projection), With<Camera3d>>,
    mut lights: Query<(Entity, &DirectionalLight, &CascadeShadowConfig, &mut Cascades)>,
    mut last: Local<HashMap<RetainedViewEntity, (Drawn, [Vec3A; 8], bool)>>,
    mut frame: Local<usize>,
    mut turns: ResMut<Turns>,
) {
    *frame = frame.wrapping_add(1);
    turns.held.clear();
    turns.margins.clear();
    let mut before = std::mem::take(&mut *last);
    if OFF.load(Ordering::Relaxed) {
        return;
    }
    for (light, sun, config, mut cascades) in &mut lights {
        if !sun.shadow_maps_enabled {
            continue;
        }
        for (&view, list) in &mut cascades.cascades {
            let Ok((camera, projection)) = cams.get(view) else { continue };
            if list.len() != config.bounds.len() {
                continue;
            }
            for (i, cascade) in list.iter_mut().enumerate().skip(1) {
                // Кусок кадра — тот же, по какому каскад строит Bevy.
                let near = config.bounds[i - 1] * (1.0 - config.overlap_proportion);
                if near < NEAR {
                    continue;
                }
                let corners = projection.get_frustum_corners(-near, -config.bounds[i]).map(|c| camera.affine().transform_point3a(c));
                let k = key(light, view, i);
                let old = before.remove(&k);
                // Следующий кадр сдвинется примерно на столько же, что и этот.
                let step = old.as_ref().map_or(0.0, |(_, at, _)| moved(at, &corners));
                let margin = 0.5 + 2.0 * step.min(50.0);
                turns.margins.insert(k, margin);
                let (drawn, held) = match old {
                    Some((drawn, _, false)) if (*frame + i) % 2 == 1 && drawn.covers(&corners, cascade) => (drawn, true),
                    _ => (Drawn::new(cascade, corners, margin), false),
                };
                *cascade = drawn.cascade.clone();
                if held {
                    turns.held.insert(k);
                }
                last.insert(k, (drawn, corners, held));
            }
        }
    }
}

/// Прежний каскад не рисуется: его карта с прошлого кадра цела. Список каскадов камеры читают только
/// проходы теней (и отсечение мешей для них), а всё остальное для каскада уже сделано, как всегда.
fn skip_held(
    turns: Res<Turns>,
    mut cams: Query<(&mut ViewLightEntities, &ViewShadowBindings)>,
    views: Query<(&LightEntity, &ExtractedView)>,
    mut maps: Local<HashMap<(TextureId, usize), (RetainedViewEntity, Mat4)>>,
) {
    let before = std::mem::take(&mut *maps);
    // Слои карты у камер общие: вторая камера рисует в них же.
    let single = cams.iter().len() == 1;
    for (mut lights, bindings) in &mut cams {
        let texture = bindings.directional_light_depth_texture.id();
        let mut layer = 0;
        lights.lights.retain(|&e| {
            let Ok((LightEntity::Directional { .. }, view)) = views.get(e) else { return true };
            let now = (view.retained_view_entity, view.clip_from_world.unwrap_or_default());
            let held = single && turns.held.contains(&now.0) && before.get(&(texture, layer)) == Some(&now);
            maps.insert((texture, layer), now);
            layer += 1;
            !held
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::camera::CameraProjection;

    /// Каскад солнца над кадром камеры — как строит Bevy (`calculate_cascade`).
    fn cascade(sun: Quat, corners: &[Vec3A; 8]) -> Cascade {
        let world_from_light = Mat4::from_quat(sun);
        let light = corners.map(|c| world_from_light.transpose().transform_point3a(c));
        let (min, max) = light.iter().fold((Vec3A::MAX, Vec3A::MIN), |(a, b), c| (a.min(*c), b.max(*c)));
        let diameter = (corners[0] - corners[6]).length().max((corners[4] - corners[6]).length()).ceil();
        let texel = diameter / 2048.0;
        let center = Vec3A::new((0.5 * (min.x + max.x) / texel).floor() * texel, (0.5 * (min.y + max.y) / texel).floor() * texel, max.z);
        let clip_from_cascade = Mat4::from_cols(
            Vec4::new(2.0 / diameter, 0.0, 0.0, 0.0),
            Vec4::new(0.0, 2.0 / diameter, 0.0, 0.0),
            Vec4::new(0.0, 0.0, (max.z - min.z).recip(), 0.0),
            Vec4::new(0.0, 0.0, 1.0, 1.0),
        );
        let world_from_cascade = world_from_light * Mat4::from_translation(center.into());
        Cascade { world_from_cascade, clip_from_cascade, clip_from_world: clip_from_cascade * world_from_cascade.inverse(), texel_size: texel }
    }

    fn slice(yaw: f32, at: Vec3) -> [Vec3A; 8] {
        let proj = PerspectiveProjection { fov: 80f32.to_radians(), aspect_ratio: 16.0 / 9.0, ..default() };
        let cam = Transform::from_translation(at).with_rotation(Quat::from_euler(EulerRot::YXZ, yaw, -0.1, 0.0));
        proj.get_frustum_corners(-26.0, -90.0).map(|c| cam.compute_affine().transform_point3a(c))
    }

    /// Каскад с запасом кладёт стену в те же точки карты, что и каскад Bevy, а глубина в нём та же с
    /// точностью до запаса.
    #[test]
    fn margin_keeps_texels() {
        let sun = Transform::default().looking_to(Vec3::new(0.5, -0.6, 0.3), Vec3::Y).rotation;
        let corners = slice(0.7, Vec3::new(180.0, 3.0, -20.0));
        let bevy = cascade(sun, &corners);
        let ours = Drawn::new(&bevy, corners, 6.0).cascade;
        let depth = bevy.clip_from_cascade.z_axis.z.recip();
        for p in corners.into_iter().chain([Vec3A::new(150.0, 12.0, -60.0)]) {
            let (a, b) = (bevy.clip_from_world.project_point3a(p), ours.clip_from_world.project_point3a(p));
            assert_eq!((a.x, a.y), (b.x, b.y));
            // От ближней грани, м.
            assert!(((1.0 - b.z) * (depth + 12.0) - (1.0 - a.z) * depth - 6.0).abs() < 1e-2, "{a} {b}");
            // Матрица целиком — та же, что из частей (по ней меши отбирает видеокарта).
            let c = (ours.clip_from_cascade * ours.world_from_cascade.inverse()).project_point3a(p);
            assert!(b.distance(c) < 1e-4, "{b} {c}");
        }
    }

    /// Камера стоит или плавно поворачивается — прежний каскад годится почти всегда; прыгнула или
    /// солнце переставили — нет.
    #[test]
    fn held_cascade_covers_next_frame() {
        let sun = |az: f32, el: f32| Transform::default().looking_to(-Vec3::new(az.cos() * el.cos(), el.sin(), az.sin() * el.cos()), Vec3::Y).rotation;
        let (mut still, mut turning, mut n) = (0, 0, 0);
        for i in 0..400 {
            let (yaw, s) = (i as f32 * 0.37, sun(i as f32 * 0.71, 0.25 + (i % 9) as f32 * 0.1));
            let at = Vec3::new(180.0, 3.0, -20.0);
            // Поворот на 1° за кадр; шагов два: по первому берётся запас.
            let now = [0.0f32, 1.0, 2.0].map(|a| slice(yaw + a.to_radians(), at));
            let drawn = Drawn::new(&cascade(s, &now[1]), now[1], 0.5 + 2.0 * moved(&now[0], &now[1]));
            assert!(moved(&now[1], &now[2]) <= drawn.margin);
            still += usize::from(drawn.covers(&now[1], &cascade(s, &now[1])));
            turning += usize::from(drawn.covers(&now[2], &cascade(s, &now[2])));
            n += 1;
            let jump = slice(yaw + 0.5, at);
            assert!(!drawn.covers(&jump, &cascade(s, &jump)));
            let turned = sun(i as f32 * 0.71 + 0.02, 0.25 + (i % 9) as f32 * 0.1);
            assert!(!drawn.covers(&now[1], &cascade(turned, &now[1])));
        }
        assert!(still * 100 >= n * 97 && turning * 100 >= n * 93, "стоит {still}, поворачивается {turning} из {n}");
    }
}

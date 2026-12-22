//! Ступени упрощения мелочи уровня для дали (см. `level::build_decor_meshes`). У клетки мелочи
//! есть полная геометрия и одна-две упрощённые копии с допуском `error` (на столько метров
//! поверхность, нормали и развёртка могут отойти от исходных). Какая ступень видна, решает
//! расстояние от камеры до ближней точки рамки клетки: ступень включается там, где её допуск
//! меньше полпикселя при текущих угле обзора и высоте кадра. Так подмена не видна,
//! а вдали видеокарта не тратит время на треугольники мельче пикселя (у каждого такого
//! треугольника она красит четыре пикселя ради одного).
//!
//! Клетка — одна сущность: ступень меняется подменой меша в `Mesh3d`. Раньше каждая ступень была
//! своей сущностью с `VisibilityRange`, и 15 тыс. таких копий процессор проверял каждый кадр на
//! каждом виде; к тому же Bevy пересобирает всю таблицу дальностей, когда меняется хоть одна
//! (а люди и вещи появляются и пропадают почти каждый кадр). Ступень одна на все виды — по
//! ближней камере: тени солнца Bevy и так считал от камеры.
//!
//! `MRPG_LOD_FORCE=1` (или 2) — для проверки: всюду показывать эту ступень (огрехи упрощения
//! видны вблизи, если они есть).

use bevy::math::Vec3A;
use bevy::prelude::*;

/// Ошибка ступени на экране — не больше стольких пикселей.
pub const MAX_PX: f32 = 0.5;

/// Клетка мелочи со ступенями упрощения; в `Mesh3d` — меш ступени, что видна сейчас.
#[derive(Component, Clone, Debug)]
pub struct DetailLod {
    /// Меши ступеней: 0 — полная геометрия. Пустая ступень (вся мелочь клетки мельче допуска) —
    /// `None`: дальше клетка не видна.
    meshes: Vec<Option<Handle<Mesh>>>,
    /// Допуски ступеней 1.., м, по возрастанию.
    errors: Vec<f32>,
    /// Докуда клетка тянется по осям от начала координат меша (оно около середины клетки), м.
    half: Vec3A,
}

impl DetailLod {
    /// `full` — полная геометрия, `steps` — (допуск, меш) упрощённых копий по возрастанию допуска.
    pub fn new(full: Handle<Mesh>, steps: Vec<(f32, Option<Handle<Mesh>>)>, half: Vec3) -> Self {
        let mut meshes = vec![Some(full)];
        let mut errors = Vec::with_capacity(steps.len());
        for (e, m) in steps {
            errors.push(e);
            meshes.push(m);
        }
        DetailLod { meshes, errors, half: half.into() }
    }

    /// Расстояние от глаза до ближней точки рамки клетки; `to_eye` — от начала координат меша к
    /// глазу.
    fn nearest(&self, to_eye: Vec3A) -> f32 {
        (to_eye.abs() - self.half).max(Vec3A::ZERO).length()
    }

    /// Ступень, если ближняя точка клетки в `d` м от глаза, а пиксель кадра виден под углом `px`
    /// (рад): последняя, чей допуск там не больше [`MAX_PX`] пикселя.
    pub fn level_at(&self, d: f32, px: f32) -> usize {
        if let Some(f) = forced() {
            return (f as usize).min(self.errors.len());
        }
        self.errors.iter().take_while(|&&e| d * MAX_PX * px >= e).count()
    }
}

/// `MRPG_LOD_FORCE`: показать всюду одну ступень (для проверки).
fn forced() -> Option<u8> {
    static FORCED: std::sync::OnceLock<Option<u8>> = std::sync::OnceLock::new();
    *FORCED.get_or_init(|| std::env::var("MRPG_LOD_FORCE").ok().and_then(|v| v.trim().parse().ok()))
}

pub struct DetailLodPlugin;

impl Plugin for DetailLodPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            PostUpdate,
            apply_detail_lod
                .after(bevy::transform::TransformSystems::Propagate)
                .before(bevy::camera::visibility::VisibilitySystems::VisibilityPropagate),
        );
    }
}

pub type Cameras<'w, 's> = Query<'w, 's, (&'static Camera, &'static Projection, &'static GlobalTransform), With<Camera3d>>;

/// Глаза активных 3D-камер и угол пикселя (рад) у самой «зоркой» из них (узкий обзор, высокий
/// кадр); `None` — смотреть некому.
pub fn viewers(cameras: &Cameras) -> Option<(Vec<Vec3A>, f32)> {
    let mut eyes: Vec<Vec3A> = Vec::with_capacity(2);
    let mut px = f32::INFINITY;
    for (camera, projection, transform) in cameras {
        let Projection::Perspective(p) = projection else { continue };
        if !camera.is_active {
            continue;
        }
        let Some(size) = camera.physical_viewport_size() else { continue };
        px = px.min(2.0 * (p.fov * 0.5).tan() / size.y.max(1) as f32);
        eyes.push(transform.translation_vec3a());
    }
    (!eyes.is_empty()).then_some((eyes, px))
}

/// Ступени клеток: расстояние — до ближней камеры. Меш подменяется, только когда ступень сменилась.
fn apply_detail_lod(cameras: Cameras, mut lods: Query<(&DetailLod, &GlobalTransform, &mut Mesh3d, &mut Visibility)>) {
    let Some((eyes, px)) = viewers(&cameras) else { return };
    lods.par_iter_mut().for_each(|(lod, transform, mut mesh, mut visibility)| {
        let at = transform.translation_vec3a();
        let d = eyes.iter().map(|e| lod.nearest(*e - at)).fold(f32::INFINITY, f32::min);
        match &lod.meshes[lod.level_at(d, px)] {
            Some(h) => {
                if mesh.0 != *h {
                    mesh.0 = h.clone();
                }
                visibility.set_if_neq(Visibility::Inherited);
            }
            None => {
                visibility.set_if_neq(Visibility::Hidden);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Угол пикселя: 1080 строк, вертикальный обзор 80°.
    fn px_1080() -> f32 {
        2.0 * 40f32.to_radians().tan() / 1080.0
    }

    /// На любом расстоянии ступень с допуском `e` видна только там, где `e` у ближней точки
    /// клетки не больше полпикселя, а ступени идут по порядку, не возвращаясь назад.
    #[test]
    fn error_below_half_pixel_and_steps_in_order() {
        let px = px_1080();
        let lod = DetailLod::new(Handle::default(), vec![(0.02, Some(Handle::default())), (0.08, None)], Vec3::splat(8.0));
        let mut last = 0;
        for d in (0..4000).map(|i| i as f32 * 0.25) {
            let level = lod.level_at(d, px);
            assert!(level >= last, "на {d} м ступень {level} после {last}");
            last = level;
            if level > 0 {
                let e = lod.errors[level - 1];
                assert!(e / d <= MAX_PX * px * 1.0001, "ступень {level} на {d} м: {:.2} пикс.", e / d / px);
            }
        }
        assert_eq!(last, 2);
        // 1080 строк, обзор 80°: ступень 2 см — с ~26 м до ближней точки клетки, 8 см — с ~103 м.
        let first = |level: usize| (0..40000).map(|i| i as f32 * 0.025).find(|&d| lod.level_at(d, px) >= level).unwrap();
        assert!((first(1) - 25.7).abs() < 0.5, "ступень 1 с {} м", first(1));
        assert!((first(2) - 103.0).abs() < 1.0, "ступень 2 с {} м", first(2));
    }

    /// Расстояние — до ближней точки рамки: внутри неё 0, сбоку — по одной оси, от угла — по всем.
    #[test]
    fn distance_is_to_the_nearest_point_of_the_box() {
        let lod = DetailLod::new(Handle::default(), Vec::new(), Vec3::new(16.0, 4.0, 2.0));
        for (eye, d) in [
            (Vec3A::new(10.0, -3.0, 1.0), 0.0),
            (Vec3A::new(-26.0, 3.0, 0.0), 10.0),
            (Vec3A::new(19.0, 8.0, 14.0), 13.0),
        ] {
            assert!((lod.nearest(eye) - d).abs() < 1e-4, "{eye}: {}", lod.nearest(eye));
        }
    }

    /// Пропущенная ступень (копия вышла не легче предыдущей) не ломает порядок: с одной копией
    /// 8 см она включается там же, где включилась бы и в полном наборе.
    #[test]
    fn single_step_switches_at_its_own_error() {
        let px = px_1080();
        let lod = DetailLod::new(Handle::default(), vec![(0.08, Some(Handle::default()))], Vec3::splat(8.0));
        assert_eq!(lod.level_at(102.0, px), 0);
        assert_eq!(lod.level_at(104.0, px), 1);
        assert_eq!(lod.level_at(5000.0, px), 1);
    }
}

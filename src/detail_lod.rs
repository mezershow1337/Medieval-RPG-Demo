//! Ступени упрощения мелочи уровня для дали (см. `level::build_decor_meshes`). У клетки мелочи
//! есть полная геометрия и одна-две упрощённые копии с допуском `error` (на столько метров
//! поверхность, нормали и развёртка могут отойти от исходных). Какая ступень видна, решает
//! расстояние от камеры до середины клетки: ступень включается там, где её допуск у ближней
//! точки клетки меньше полпикселя при текущих угле обзора и высоте кадра. Так подмена не видна,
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
    /// Половина диагонали рамки клетки, м: ближняя точка клетки ближе середины на столько.
    radius: f32,
}

impl DetailLod {
    /// `full` — полная геометрия, `steps` — (допуск, меш) упрощённых копий по возрастанию допуска.
    pub fn new(full: Handle<Mesh>, steps: Vec<(f32, Option<Handle<Mesh>>)>, radius: f32) -> Self {
        let mut meshes = vec![Some(full)];
        let mut errors = Vec::with_capacity(steps.len());
        for (e, m) in steps {
            errors.push(e);
            meshes.push(m);
        }
        DetailLod { meshes, errors, radius }
    }

    /// Ступень на расстоянии `d` (м) от середины клетки, если пиксель кадра виден под углом
    /// `px` (рад): последняя, чей допуск у ближней точки клетки не больше [`MAX_PX`] пикселя.
    pub fn level_at(&self, d: f32, px: f32) -> usize {
        if let Some(f) = forced() {
            return (f as usize).min(self.errors.len());
        }
        self.errors.iter().take_while(|&&e| d >= self.start(e, px)).count()
    }

    /// Расстояние до середины клетки, с которого видна ступень с допуском `e`.
    fn start(&self, e: f32, px: f32) -> f32 {
        e / (MAX_PX * px) + self.radius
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

/// Ступени клеток по активным 3D-камерам: расстояние — до ближней камеры, угол пикселя — у самой
/// «зоркой» (узкий обзор, высокий кадр). Меш подменяется, только когда ступень сменилась.
fn apply_detail_lod(cameras: Query<(&Camera, &Projection, &GlobalTransform), With<Camera3d>>, mut lods: Query<(&DetailLod, &GlobalTransform, &mut Mesh3d, &mut Visibility)>) {
    let mut eyes: Vec<Vec3A> = Vec::with_capacity(2);
    let mut px = f32::INFINITY;
    for (camera, projection, transform) in &cameras {
        let Projection::Perspective(p) = projection else { continue };
        if !camera.is_active {
            continue;
        }
        let Some(size) = camera.physical_viewport_size() else { continue };
        px = px.min(2.0 * (p.fov * 0.5).tan() / size.y.max(1) as f32);
        eyes.push(transform.translation_vec3a());
    }
    if eyes.is_empty() {
        return;
    }
    lods.par_iter_mut().for_each(|(lod, transform, mut mesh, mut visibility)| {
        let at = transform.translation_vec3a();
        let d = eyes.iter().map(|e| e.distance(at)).fold(f32::INFINITY, f32::min);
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
        let lod = DetailLod::new(Handle::default(), vec![(0.02, Some(Handle::default())), (0.08, None)], 11.0);
        let mut last = 0;
        for d in (0..4000).map(|i| i as f32 * 0.25) {
            let level = lod.level_at(d, px);
            assert!(level >= last, "на {d} м ступень {level} после {last}");
            last = level;
            if level > 0 {
                let e = lod.errors[level - 1];
                let nearest = d - lod.radius;
                assert!(e / nearest <= MAX_PX * px * 1.0001, "ступень {level} на {d} м: {:.2} пикс.", e / nearest / px);
            }
        }
        assert_eq!(last, 2);
        // 1080 строк, обзор 80°: ступень 2 см — с ~37 м, 8 см — с ~114 м.
        let first = |level: usize| (0..40000).map(|i| i as f32 * 0.025).find(|&d| lod.level_at(d, px) >= level).unwrap();
        assert!((first(1) - 36.8).abs() < 0.5, "ступень 1 с {} м", first(1));
        assert!((first(2) - 114.0).abs() < 1.0, "ступень 2 с {} м", first(2));
    }

    /// Пропущенная ступень (копия вышла не легче предыдущей) не ломает порядок: с одной копией
    /// 8 см она включается там же, где включилась бы и в полном наборе.
    #[test]
    fn single_step_switches_at_its_own_error() {
        let px = px_1080();
        let lod = DetailLod::new(Handle::default(), vec![(0.08, Some(Handle::default()))], 11.0);
        assert_eq!(lod.level_at(113.0, px), 0);
        assert_eq!(lod.level_at(115.0, px), 1);
        assert_eq!(lod.level_at(5000.0, px), 1);
    }
}

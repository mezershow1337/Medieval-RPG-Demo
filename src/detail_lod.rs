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
//! Клеток больше десяти тысяч, а ступень меняется у единиц за секунду. Поэтому каждая клетка
//! проверяется, только когда глаз прошёл столько, что её ступень уже могла смениться ([`Due`]):
//! расстояние до неё меняется не быстрее, чем движется глаз.
//!
//! `MRPG_LOD_FORCE=1` (или 2) — для проверки: всюду показывать эту ступень (огрехи упрощения
//! видны вблизи, если они есть).

use bevy::math::Vec3A;
use bevy::prelude::*;
use std::cmp::Reverse;
use std::collections::BinaryHeap;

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

    /// Насколько глаз может сдвинуться, пока ступень `level` на расстоянии `d` точно не сменится, м.
    fn slack(&self, level: usize, d: f32, px: f32) -> f32 {
        if forced().is_some() {
            return f32::INFINITY;
        }
        slack(d, level, |k| self.errors.get(k).map(|e| e / (MAX_PX * px)))
    }
}

/// Насколько глаз на расстоянии `d` может сдвинуться, пока ступень `level` не сменится, м; `start(k)` —
/// с какого расстояния видна ступень `k + 1` (`None` — её нет). Чуть меньше точного: запас на
/// округления, ступень проверится немного раньше, чем сменится.
pub fn slack(d: f32, level: usize, start: impl Fn(usize) -> Option<f32>) -> f32 {
    let back = level.checked_sub(1).and_then(&start).map_or(f32::INFINITY, |s| d - s);
    let on = start(level).map_or(f32::INFINITY, |s| s - d);
    (back.min(on) * 0.999 - 0.01).max(0.0)
}

/// Кого когда проверять: путь глаза копится, и клетка (вещь) ждёт, пока он не дойдёт до её срока.
#[derive(Default)]
pub struct Due {
    /// Путь (биты f64: у неотрицательных чисел порядок тот же), с которого клетку пора проверить.
    heap: BinaryHeap<Reverse<(u64, Entity)>>,
    path: f64,
    eyes: Vec<Vec3A>,
    px: f32,
    /// Кому пора в этом кадре.
    pub now: Vec<Entity>,
    /// Сколько сроков копить, прежде чем пересчитать всё: у вещи в руках идущего человека срок
    /// каждый кадр новый, а пока глаз стоит, старые из очереди не уходят.
    limit: usize,
}

impl Due {
    /// Глаза на этот кадр. `true` — сменилось всё сразу (их число или угол пикселя): проверять
    /// всех заново.
    pub fn look(&mut self, eyes: &[Vec3A], px: f32) -> bool {
        let anew = self.eyes.len() != eyes.len() || self.px != px || self.heap.len() > self.limit;
        // Глаз может быть несколько; ближний к клетке сдвинулся не больше, чем самый быстрый.
        self.path += self.eyes.iter().zip(eyes).map(|(a, b)| a.distance(*b)).fold(0.0, f32::max) as f64;
        self.eyes.clear();
        self.eyes.extend_from_slice(eyes);
        self.px = px;
        self.now.clear();
        anew
    }

    /// Проверить всех заново.
    pub fn all(&mut self, everyone: impl Iterator<Item = Entity>) {
        self.heap.clear();
        self.now.extend(everyone);
        self.limit = self.now.len() * 4 + 1000;
    }

    /// Клетка проверена; через `slack` метров пути — снова.
    pub fn later(&mut self, cell: Entity, slack: f32) {
        if slack.is_finite() {
            self.heap.push(Reverse(((self.path + slack as f64).to_bits(), cell)));
        }
    }

    /// Кому пора — в `now`.
    pub fn collect(&mut self) {
        while let Some(&Reverse((at, cell))) = self.heap.peek() {
            if f64::from_bits(at) > self.path {
                break;
            }
            self.heap.pop();
            self.now.push(cell);
        }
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
#[allow(clippy::type_complexity)]
fn apply_detail_lod(
    cameras: Cameras,
    mut lods: Query<(Entity, &DetailLod, &GlobalTransform, &mut Mesh3d, &mut Visibility)>,
    fresh: Query<Entity, Or<(Added<DetailLod>, (With<DetailLod>, Changed<GlobalTransform>))>>,
    mut due: Local<Due>,
) {
    let Some((eyes, px)) = viewers(&cameras) else { return };
    let due = &mut *due;
    if due.look(&eyes, px) {
        due.all(lods.iter().map(|(cell, ..)| cell));
    } else {
        due.now.extend(&fresh);
        due.collect();
    }
    for i in 0..due.now.len() {
        // Клетки уже может не быть (сменился уровень).
        let Ok((cell, lod, transform, mut mesh, mut visibility)) = lods.get_mut(due.now[i]) else { continue };
        let at = transform.translation_vec3a();
        let d = eyes.iter().map(|e| lod.nearest(*e - at)).fold(f32::INFINITY, f32::min);
        let level = lod.level_at(d, px);
        due.later(cell, lod.slack(level, d, px));
        match &lod.meshes[level] {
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
    }
}

#[cfg(test)]
pub fn check_systems(world: &mut World) {
    IntoSystem::into_system(apply_detail_lod).initialize(world);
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

    /// Очередь ничего не пропускает: у каждой клетки на каждом шаге та же ступень, что и при
    /// проверке всех клеток подряд, — а проверок при этом в десятки раз меньше.
    #[test]
    fn due_cells_keep_the_right_step() {
        let px = px_1080();
        let mut world = World::new();
        let cells: Vec<(Entity, DetailLod, Vec3A)> = (0..400)
            .map(|i| {
                let at = Vec3A::new((i % 20) as f32 * 16.0, 0.0, (i / 20) as f32 * 16.0);
                let steps = [0.02, 0.08, 0.2].iter().take(1 + i % 3).map(|e| (*e, None)).collect();
                (world.spawn_empty().id(), DetailLod::new(Handle::default(), steps, Vec3::new(8.0, 1.0 + (i % 5) as f32, 8.0)), at)
            })
            .collect();
        let find = |e: Entity| cells.iter().find(|c| c.0 == e).unwrap();
        let mut shown: std::collections::HashMap<Entity, usize> = Default::default();
        let mut due = Due::default();
        let (mut checks, mut frames, mut switches) = (0, 0, 0);
        let mut eye = Vec3A::new(-60.0, 1.7, 40.0);
        for frame in 0..3000 {
            // Идём и бежим по кругу, иногда стоим, иногда прыжок (перенос игрока).
            let a = frame as f32 * 0.004;
            let speed = [0.0, 0.06, 0.15][frame / 100 % 3];
            eye += Vec3A::new(a.cos(), 0.1 * (a * 9.0).sin(), a.sin()) * speed;
            if frame % 700 == 699 {
                eye.x += 150.0;
            }
            if due.look(&[eye], px) {
                due.all(cells.iter().map(|c| c.0));
            } else {
                due.collect();
            }
            for i in 0..due.now.len() {
                let (e, lod, at) = find(due.now[i]);
                let d = lod.nearest(eye - *at);
                let level = lod.level_at(d, px);
                due.later(*e, lod.slack(level, d, px));
                switches += (shown.insert(*e, level) != Some(level)) as usize;
                checks += 1;
            }
            frames += 1;
            for (e, lod, at) in &cells {
                assert_eq!(shown[e], lod.level_at(lod.nearest(eye - *at), px), "кадр {frame}");
            }
        }
        assert!(switches > cells.len() * 2, "ступени почти не менялись ({switches}): проверка пуста");
        assert!(checks * 20 < frames * cells.len(), "проверок {checks} на {frames} кадров по {} клеток", cells.len());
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

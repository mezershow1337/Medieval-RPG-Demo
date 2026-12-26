//! Простая собственная физика персонажа: коробки (AABB) против статичных коробок уровня.
//! Используется и клиентом (движение), и сервером (проверка, что игрок не в стене).

use bevy::prelude::*;
use std::sync::Arc;

#[derive(Clone, Copy, Debug)]
pub struct Aabb {
    pub min: Vec3,
    pub max: Vec3,
}

const EPS: f32 = 0.001;

impl Aabb {
    pub fn new(min: Vec3, max: Vec3) -> Self {
        Self { min: min.min(max), max: min.max(max) }
    }

    pub fn overlaps(&self, other: &Aabb) -> bool {
        self.min.x < other.max.x - EPS
            && self.max.x > other.min.x + EPS
            && self.min.y < other.max.y - EPS
            && self.max.y > other.min.y + EPS
            && self.min.z < other.max.z - EPS
            && self.max.z > other.min.z + EPS
    }
}

/// Карта высот земли (холмы за стенами). Сетка с билинейной интерполяцией.
/// Всё, что ниже поверхности, — твёрдое.
#[derive(Clone, Debug)]
pub struct HeightField {
    /// Мировые X/Z угла сетки (индекс 0, 0).
    pub origin: Vec2,
    pub cell: f32,
    pub nx: usize,
    pub nz: usize,
    /// Высоты узлов, строка за строкой по Z: `data[iz * nx + ix]`.
    pub data: Vec<f32>,
    /// Прямоугольники (min, max по X/Z), где земли нет: там уровень строит свой пол из коробок.
    pub holes: Vec<(Vec2, Vec2)>,
    /// Скругление изломов, по узлам (0..1); пусто — земля строго билинейная. Там, где вес
    /// больше нуля, высота усредняется по соседним точкам в [`ROUND_STEP`] долях клетки: ребро
    /// между клетками превращается в плавный перегиб, и по нему же ходят персонажи.
    pub round: Vec<f32>,
    /// Земля за краем сетки (аналитическая высота): дальние горы, до которых можно дойти.
    /// `None` — за краем высота края сетки.
    pub beyond: Option<fn(f32, f32) -> f32>,
}

/// Шаг усреднения при скруглении изломов земли, в долях клетки (он же шаг мелкой сетки меша).
pub const ROUND_PARTS: usize = 4;

impl HeightField {
    pub fn node(&self, ix: usize, iz: usize) -> f32 {
        self.data[iz.min(self.nz - 1) * self.nx + ix.min(self.nx - 1)]
    }

    pub fn in_hole(&self, x: f32, z: f32) -> bool {
        self.holes.iter().any(|(a, b)| x > a.x && x < b.x && z > a.y && z < b.y)
    }

    /// Билинейная выборка сетки значений по узлам (высот или весов скругления).
    pub(crate) fn sample(&self, data: &[f32], x: f32, z: f32) -> f32 {
        let fx = ((x - self.origin.x) / self.cell).clamp(0.0, (self.nx - 1) as f32 - 0.001);
        let fz = ((z - self.origin.y) / self.cell).clamp(0.0, (self.nz - 1) as f32 - 0.001);
        let (ix, iz) = (fx as usize, fz as usize);
        let (tx, tz) = (fx - ix as f32, fz - iz as f32);
        let at = |jx: usize, jz: usize| data[jz.min(self.nz - 1) * self.nx + jx.min(self.nx - 1)];
        let a = at(ix, iz) * (1.0 - tx) + at(ix + 1, iz) * tx;
        let b = at(ix, iz + 1) * (1.0 - tx) + at(ix + 1, iz + 1) * tx;
        a * (1.0 - tz) + b * tz
    }

    /// Вес скругления изломов в точке (0 — земля строго билинейная).
    pub fn round_at(&self, x: f32, z: f32) -> f32 {
        if self.round.is_empty() { 0.0 } else { self.sample(&self.round, x, z) }
    }

    /// Лежит ли точка за краем сетки (там высоту даёт [`HeightField::beyond`]).
    pub fn outside(&self, x: f32, z: f32) -> bool {
        let (fx, fz) = ((x - self.origin.x) / self.cell, (z - self.origin.y) / self.cell);
        fx < 0.0 || fz < 0.0 || fx > (self.nx - 1) as f32 || fz > (self.nz - 1) as f32
    }

    pub fn height(&self, x: f32, z: f32) -> f32 {
        if let Some(f) = self.beyond
            && self.outside(x, z)
        {
            return f(x, z);
        }
        if self.in_hole(x, z) {
            return f32::NEG_INFINITY;
        }
        let base = self.sample(&self.data, x, z);
        let w = self.round_at(x, z);
        if w <= 0.0 {
            return base;
        }
        // Среднее с весами 1-2-1 по обеим осям: излом в одну линию становится тремя пологими.
        let r = self.cell / ROUND_PARTS as f32;
        let taps = [(-r, 0.25), (0.0, 0.5), (r, 0.25)];
        let mut s = 0.0;
        for (dz, wz) in taps {
            for (dx, wx) in taps {
                s += self.sample(&self.data, x + dx, z + dz) * wx * wz;
            }
        }
        base + (s - base) * w
    }
}

/// Сетка-ускоритель: какие коробки лежат в каждой клетке 8×8 м.
#[derive(Clone, Default)]
struct Grid {
    origin: Vec2,
    nx: i32,
    nz: i32,
    cells: Vec<Vec<u32>>,
    /// Очень большие коробки (пол на весь мир) проверяются всегда.
    big: Vec<u32>,
}

const GRID_CELL: f32 = 8.0;

impl Grid {
    fn build(boxes: &[Aabb]) -> Self {
        let mut min = Vec2::splat(f32::MAX);
        let mut max = Vec2::splat(f32::MIN);
        let is_big = |b: &Aabb| (b.max.x - b.min.x) * (b.max.z - b.min.z) > 64.0 * 64.0;
        for b in boxes.iter().filter(|b| !is_big(b)) {
            min = min.min(Vec2::new(b.min.x, b.min.z));
            max = max.max(Vec2::new(b.max.x, b.max.z));
        }
        if min.x > max.x {
            return Grid { big: (0..boxes.len() as u32).collect(), ..default() };
        }
        let nx = ((max.x - min.x) / GRID_CELL).ceil() as i32 + 1;
        let nz = ((max.y - min.y) / GRID_CELL).ceil() as i32 + 1;
        let mut grid = Grid { origin: min, nx, nz, cells: vec![Vec::new(); (nx * nz) as usize], big: Vec::new() };
        for (i, b) in boxes.iter().enumerate() {
            if is_big(b) {
                grid.big.push(i as u32);
                continue;
            }
            let (x0, z0, x1, z1) = grid.range(b);
            for z in z0..=z1 {
                for x in x0..=x1 {
                    grid.cells[(z * nx + x) as usize].push(i as u32);
                }
            }
        }
        grid
    }

    fn range(&self, b: &Aabb) -> (i32, i32, i32, i32) {
        let c = |v: f32, o: f32, n: i32| (((v - o) / GRID_CELL).floor() as i32).clamp(0, n - 1);
        (c(b.min.x, self.origin.x, self.nx), c(b.min.z, self.origin.y, self.nz), c(b.max.x, self.origin.x, self.nx), c(b.max.z, self.origin.y, self.nz))
    }
}

/// Все твёрдые коробки уровня (поле `.0`) плюс ускоритель поиска и карта высот.
/// Создавать через [`LevelColliders::new`]: после создания коробки не меняются.
/// Копия ничего не весит, данные у всех копий общие: их берут с собой фоновые потоки (`patches.rs`).
#[derive(Resource, Default, Clone)]
pub struct LevelColliders(pub Arc<Vec<Aabb>>, Accel);

#[derive(Clone, Default)]
struct Accel {
    grid: Arc<Grid>,
    ground: Option<Arc<HeightField>>,
    /// Двери: их коробки лежат в конце `.0` (с индекса `first`), открытая дверь не мешает.
    /// Флаги общие для всех копий ресурса и меняются без `&mut` (сервер и клиент держат
    /// по своему `LevelColliders`, состояние приходит по сети).
    doors: Arc<DoorFlags>,
}

#[derive(Default)]
struct DoorFlags {
    first: usize,
    open: Vec<std::sync::atomic::AtomicBool>,
    /// Открытые створки: коробки после закрытых (с индекса `leaf_first`), у каждой — номер двери;
    /// мешают, только пока дверь открыта и створки навешены (у недостроенного дома их нет).
    leaf_first: usize,
    leaf_of: Vec<u32>,
    leafless: Vec<std::sync::atomic::AtomicBool>,
    /// Тела жителей: коробки после дверей (с индекса `bodies_first`); погибший не мешает.
    bodies_first: usize,
    gone: Vec<std::sync::atomic::AtomicBool>,
    /// Переключаемые группы (стройки по стадиям, обстановка купленных домов): коробки после тел
    /// (с индекса `switch_first`), у каждой — номер группы; выключенная группа не мешает.
    switch_first: usize,
    switch_of: Vec<u32>,
    switch_on: Vec<std::sync::atomic::AtomicBool>,
}

/// Размеры тела персонажа. Позиция персонажа = точка у ног (центр по X/Z, низ по Y).
#[derive(Clone, Copy, Debug)]
pub struct Body {
    pub half_width: f32,
    pub height: f32,
}

impl Body {
    pub const STANDING: Body = Body { half_width: 0.3, height: 1.8 };
    pub const CROUCHING: Body = Body { half_width: 0.3, height: 1.2 };

    pub fn aabb_at(&self, feet: Vec3) -> Aabb {
        Aabb {
            min: feet - Vec3::new(self.half_width, 0.0, self.half_width),
            max: feet + Vec3::new(self.half_width, self.height, self.half_width),
        }
    }
}

#[derive(Default, Debug, Clone, Copy)]
pub struct MoveResult {
    pub grounded: bool,
    pub hit_ceiling: bool,
    pub blocked_x: bool,
    pub blocked_z: bool,
}

/// Максимальная высота ступеньки, на которую персонаж зашагивает сам.
pub const STEP_HEIGHT: f32 = 0.5;

impl LevelColliders {
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn new(boxes: Vec<Aabb>, ground: Option<HeightField>) -> Self {
        Self::with_doors(boxes, ground, Vec::new())
    }

    /// Коробки уровня плюс двери (коробка закрытой створки и открыта ли она сначала).
    /// Номер двери — её индекс в `doors`.
    pub fn with_doors(boxes: Vec<Aabb>, ground: Option<HeightField>, doors: Vec<(Aabb, bool)>) -> Self {
        Self::with_bodies(boxes, ground, doors, Vec::new())
    }

    /// То же плюс тела жителей (номер тела — индекс в `bodies`).
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn with_bodies(boxes: Vec<Aabb>, ground: Option<HeightField>, doors: Vec<(Aabb, bool)>, bodies: Vec<Aabb>) -> Self {
        Self::with_switches(boxes, ground, doors, bodies, Vec::new(), 0)
    }

    /// То же плюс переключаемые группы коробок: `(коробка, номер группы)`, групп — `groups`
    /// (все выключены, пока не включат [`LevelColliders::set_switch`]).
    pub fn with_switches(boxes: Vec<Aabb>, ground: Option<HeightField>, doors: Vec<(Aabb, bool)>, bodies: Vec<Aabb>, switches: Vec<(Aabb, u32)>, groups: usize) -> Self {
        Self::with_leaves(boxes, ground, doors, Vec::new(), bodies, switches, groups)
    }

    /// То же плюс коробки открытых створок: `(коробка, номер двери)` — твёрдые, пока дверь открыта.
    pub fn with_leaves(mut boxes: Vec<Aabb>, ground: Option<HeightField>, doors: Vec<(Aabb, bool)>, leaves: Vec<(Aabb, u32)>, bodies: Vec<Aabb>, switches: Vec<(Aabb, u32)>, groups: usize) -> Self {
        let first = boxes.len();
        let open = doors.iter().map(|(_, o)| std::sync::atomic::AtomicBool::new(*o)).collect();
        let leafless = doors.iter().map(|_| std::sync::atomic::AtomicBool::new(false)).collect();
        boxes.extend(doors.iter().map(|(a, _)| *a));
        let leaf_first = boxes.len();
        let leaf_of = leaves.iter().map(|(_, d)| *d).collect();
        boxes.extend(leaves.iter().map(|(a, _)| *a));
        let bodies_first = boxes.len();
        let gone = bodies.iter().map(|_| std::sync::atomic::AtomicBool::new(false)).collect();
        boxes.extend(bodies);
        let switch_first = boxes.len();
        let switch_of = switches.iter().map(|(_, g)| *g).collect();
        boxes.extend(switches.iter().map(|(a, _)| *a));
        let switch_on = (0..groups).map(|_| std::sync::atomic::AtomicBool::new(false)).collect();
        let grid = Grid::build(&boxes);
        LevelColliders(Arc::new(boxes), Accel { grid: Arc::new(grid), ground: ground.map(Arc::new), doors: Arc::new(DoorFlags { first, open, leaf_first, leaf_of, leafless, bodies_first, gone, switch_first, switch_of, switch_on }) })
    }

    /// Неподвижные коробки, которых нет в раскладке уровня, а ставятся позже (прилавки торговцев:
    /// их расставляют по уже готовым коллизиям). Лежат в самом конце `.0`, всегда твёрдые.
    /// Повторный вызов заменяет прежние; двери, тела и группы не трогает.
    pub fn set_extra(&mut self, extra: Vec<Aabb>) {
        let end = self.1.doors.switch_first + self.1.doors.switch_of.len();
        let same = self.0.len() - end == extra.len() && self.0[end..].iter().zip(&extra).all(|(a, b)| a.min == b.min && a.max == b.max);
        if same {
            return;
        }
        let boxes = Arc::make_mut(&mut self.0);
        boxes.truncate(end);
        boxes.extend(extra);
        self.1.grid = Arc::new(Grid::build(boxes));
    }

    /// Включить или выключить группу коробок.
    pub fn set_switch(&self, group: usize, on: bool) {
        if let Some(f) = self.1.doors.switch_on.get(group) {
            f.store(on, std::sync::atomic::Ordering::Relaxed);
        }
    }

    pub fn switch_on(&self, group: usize) -> bool {
        self.1.doors.switch_on.get(group).is_some_and(|f| f.load(std::sync::atomic::Ordering::Relaxed))
    }


    /// Житель погиб (его тело больше не загораживает проход) или на его место пришёл новый.
    pub fn set_body_gone(&self, id: usize, gone: bool) {
        if let Some(f) = self.1.doors.gone.get(id) {
            f.store(gone, std::sync::atomic::Ordering::Relaxed);
        }
    }

    /// Точка внутри стены (не считая живых людей): для отскока клинка.
    pub fn point_in_wall(&self, p: Vec3) -> Option<&Aabb> {
        let a = Aabb { min: p, max: p };
        let (bodies_first, switch_first) = (self.1.doors.bodies_first, self.1.doors.switch_first);
        self.near_ids(a).filter(|&i| i < bodies_first || i >= switch_first).map(|i| &self.0[i]).find(|c| p.cmpgt(c.min).all() && p.cmplt(c.max).all())
    }

    pub fn door_count(&self) -> usize {
        self.1.doors.open.len()
    }

    pub fn door_open(&self, id: usize) -> bool {
        self.1.doors.open.get(id).is_some_and(|f| f.load(std::sync::atomic::Ordering::Relaxed))
    }

    pub fn set_door_open(&self, id: usize, open: bool) {
        if let Some(f) = self.1.doors.open.get(id) {
            f.store(open, std::sync::atomic::Ordering::Relaxed);
        }
    }

    /// Коробка закрытой двери.
    pub fn door_box(&self, id: usize) -> Option<Aabb> {
        (id < self.door_count()).then(|| self.0[self.1.doors.first + id])
    }

    /// Коробки открытых створок двери (по месту, где створки встают, распахнувшись).
    pub fn door_leaf_boxes(&self, id: usize) -> impl Iterator<Item = Aabb> + '_ {
        let d = &self.1.doors;
        let k0 = d.leaf_of.partition_point(|&x| (x as usize) < id);
        let k1 = d.leaf_of.partition_point(|&x| (x as usize) <= id);
        (k0..k1).map(move |k| self.0[d.leaf_first + k])
    }

    /// Створок нет (недостроенный дом): открытая дверь — пустой проём.
    pub fn set_door_leafless(&self, id: usize, leafless: bool) {
        if let Some(f) = self.1.doors.leafless.get(id) {
            f.store(leafless, std::sync::atomic::Ordering::Relaxed);
        }
    }

    /// Открывает или закрывает все двери сразу (для проверок проходимости).
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn set_all_doors(&self, open: bool) {
        for id in 0..self.door_count() {
            self.set_door_open(id, open);
        }
    }

    /// Высота земли под точкой (минус бесконечность, если карты высот нет).
    pub fn ground_height(&self, x: f32, z: f32) -> f32 {
        self.1.ground.as_ref().map_or(f32::NEG_INFINITY, |g| g.height(x, z))
    }

    /// Вырезана ли тут земля карты высот (уровень строит там свою землю из коробок).
    pub fn in_ground_hole(&self, x: f32, z: f32) -> bool {
        self.1.ground.as_ref().is_some_and(|g| g.in_hole(x, z))
    }

    /// Есть ли над точкой (x, z) коробка, задевающая высоты `y0..y1` (кровля, перекрытие).
    /// Землю не смотрит: один проход по ближним коробкам — дёшево, годится для травы.
    pub fn box_over(&self, x: f32, z: f32, y0: f32, y1: f32) -> bool {
        let a = Aabb { min: Vec3::new(x, y0, z), max: Vec3::new(x, y1, z) };
        self.near(a).any(|c| x > c.min.x && x < c.max.x && z > c.min.z && z < c.max.z && c.max.y > y0 && c.min.y < y1)
    }

    /// Коробки, которые могут пересекаться с `a`.
    fn near<'a>(&'a self, a: Aabb) -> impl Iterator<Item = &'a Aabb> + 'a {
        self.near_ids(a).map(move |i| &self.0[i])
    }

    /// Номера коробок, которые могут пересекаться с `a`.
    fn near_ids<'a>(&'a self, a: Aabb) -> impl Iterator<Item = usize> + 'a {
        let g = &self.1.grid;
        let (x0, z0, x1, z1) = if g.cells.is_empty() { (0, 0, -1, -1) } else { g.range(&a) };
        let cells = (z0..=z1).flat_map(move |z| (x0..=x1).map(move |x| (z * g.nx + x) as usize));
        let doors = &self.1.doors;
        g.big
            .iter()
            .chain(cells.flat_map(move |c| g.cells[c].iter()))
            .filter(move |&&i| {
                let i = i as usize;
                if i < doors.first {
                    true
                } else if i < doors.leaf_first {
                    !doors.open.get(i - doors.first).is_some_and(|f| f.load(std::sync::atomic::Ordering::Relaxed))
                } else if i < doors.bodies_first {
                    let id = doors.leaf_of[i - doors.leaf_first] as usize;
                    let on = |v: &Vec<std::sync::atomic::AtomicBool>| v.get(id).is_some_and(|f| f.load(std::sync::atomic::Ordering::Relaxed));
                    on(&doors.open) && !on(&doors.leafless)
                } else if i < doors.switch_first {
                    !doors.gone.get(i - doors.bodies_first).is_some_and(|f| f.load(std::sync::atomic::Ordering::Relaxed))
                } else if let Some(g) = doors.switch_of.get(i - doors.switch_first) {
                    doors.switch_on.get(*g as usize).is_some_and(|f| f.load(std::sync::atomic::Ordering::Relaxed))
                } else {
                    // После групп — добавленные коробки (`set_extra`): твёрдые всегда.
                    true
                }
            })
            .map(|&i| i as usize)
    }

    /// Коробки (с учётом дверей), которые пересекаются с `a` — для физики предметов.
    pub fn boxes_touching(&self, a: Aabb) -> impl Iterator<Item = &Aabb> + '_ {
        self.near(a).filter(move |c| c.overlaps(&a))
    }

    /// Коробки, в которые может попасть точка (быстрее, чем перебор всего `.0`).
    #[allow(dead_code)]
    pub fn boxes_near(&self, p: Vec3) -> impl Iterator<Item = &Aabb> + '_ {
        let a = Aabb { min: p, max: p };
        self.near(a).filter(move |c| p.cmpgt(c.min).all() && p.cmplt(c.max).all())
    }

    /// Точка внутри твёрдого (стены или земли)? Для проверки линии видимости.
    pub fn point_solid(&self, p: Vec3) -> bool {
        if p.y < self.ground_height(p.x, p.z) {
            return true;
        }
        let a = Aabb { min: p, max: p };
        self.near(a).any(|c| p.cmpgt(c.min).all() && p.cmplt(c.max).all())
    }

    /// Попадает ли в твёрдое (стену или землю) хоть одна из точек `from + (to - from) * (i / steps)`,
    /// i = 1..steps-1 (концы не считаются). Ответ тот же, что у [`LevelColliders::point_solid`] в каждой
    /// точке, но коробки около отрезка перебираются один раз, а не для каждой точки.
    pub fn samples_hit_solid(&self, from: Vec3, to: Vec3, steps: usize) -> bool {
        if steps < 2 {
            return false;
        }
        let d = to - from;
        let at = |i: usize| from + d * (i as f32 / steps as f32);
        if self.1.ground.is_some() && (1..steps).any(|i| {
            let p = at(i);
            p.y < self.ground_height(p.x, p.z)
        }) {
            return true;
        }
        // Запас: точки, которые проверка внутри коробки сочтёт внутри, точно лежат в коробке,
        // раздутой на `PAD` (ошибка округления координат — доли миллиметра).
        const PAD: f32 = 0.01;
        let seg = Aabb { min: from.min(to) - Vec3::splat(PAD), max: from.max(to) + Vec3::splat(PAD) };
        let n = steps as f32;
        self.near(seg).any(|c| {
            if c.min.cmpge(seg.max).any() || c.max.cmple(seg.min).any() {
                return false;
            }
            // На каком участке отрезка (в долях 0..1) он идёт через раздутую коробку.
            let (mut t0, mut t1) = (0.0f32, 1.0f32);
            for a in 0..3 {
                let (lo, hi) = (c.min[a] - PAD, c.max[a] + PAD);
                if d[a] == 0.0 {
                    if from[a] <= lo || from[a] >= hi {
                        return false;
                    }
                    continue;
                }
                let (u, v) = ((lo - from[a]) / d[a], (hi - from[a]) / d[a]);
                t0 = t0.max(u.min(v));
                t1 = t1.min(u.max(v));
            }
            if t0 > t1 {
                return false;
            }
            // Точки этого участка (с запасом в одну) проверяем точно так же, как `point_solid`.
            let first = ((t0 * n).floor() as usize).max(1);
            let last = ((t1 * n).ceil() as usize + 1).min(steps - 1);
            (first..=last).any(|i| {
                let p = at(i);
                p.cmpgt(c.min).all() && p.cmplt(c.max).all()
            })
        })
    }

    pub fn body_is_free(&self, body: &Body, feet: Vec3) -> bool {
        if feet.y < self.ground_height(feet.x, feet.z) - 0.01 {
            return false;
        }
        let a = body.aabb_at(feet);
        !self.near(a).any(|c| c.overlaps(&a))
    }

    /// Двигает тело на `delta` с обработкой столкновений и автоматическим подъёмом на ступеньки.
    pub fn move_body(&self, body: &Body, feet: &mut Vec3, delta: Vec3, was_grounded: bool) -> MoveResult {
        let mut result = MoveResult::default();
        // Разбиваем движение на мелкие шаги, чтобы не пролетать сквозь тонкие стены.
        let max_component = delta.abs().max_element();
        let steps = ((max_component / 0.2).ceil() as usize).clamp(1, 64);
        let step = delta / steps as f32;
        let mut grounded = was_grounded;
        for _ in 0..steps {
            for axis in [0usize, 2] {
                if step[axis] == 0.0 {
                    continue;
                }
                if self.move_horizontal(body, feet, axis, step[axis], grounded) {
                    if axis == 0 {
                        result.blocked_x = true;
                    } else {
                        result.blocked_z = true;
                    }
                }
            }
            // По склону вниз: прижимаем к земле, чтобы не «подпрыгивать» на каждом шаге.
            if grounded && step.y <= 0.0 && self.1.ground.is_some() {
                let g = self.ground_height(feet.x, feet.z);
                if feet.y > g && feet.y - g < STEP_HEIGHT * 0.8 {
                    let snapped = Vec3::new(feet.x, g, feet.z);
                    // Если под ногами коробка (стоим на ступеньке), тело на уровне земли в неё упрётся.
                    if self.body_is_free(body, snapped) {
                        feet.y = g;
                    }
                }
            }
            if step.y != 0.0 {
                let (ground, ceiling) = self.move_vertical(body, feet, step.y);
                grounded = ground;
                result.grounded |= ground;
                result.hit_ceiling |= ceiling;
            }
        }
        result
    }

    /// Возвращает true, если движение по оси упёрлось в стену.
    fn move_horizontal(&self, body: &Body, feet: &mut Vec3, axis: usize, d: f32, grounded: bool) -> bool {
        let mut moved = *feet;
        moved[axis] += d;
        if self.body_is_free(body, moved) {
            *feet = moved;
            return false;
        }
        // Пробуем зашагнуть на ступеньку.
        if grounded {
            let mut lifted = moved;
            lifted.y += STEP_HEIGHT;
            let mut start_lifted = *feet;
            start_lifted.y += STEP_HEIGHT;
            if self.body_is_free(body, start_lifted) && self.body_is_free(body, lifted) {
                // Опускаем на поверхность ступеньки.
                let (_g, _c) = self.move_vertical(body, &mut lifted, -STEP_HEIGHT);
                *feet = lifted;
                return false;
            }
        }
        // Упираемся вплотную в препятствие.
        let a = body.aabb_at(moved);
        let mut limit = moved[axis];
        for c in self.near(a).filter(|c| c.overlaps(&a)) {
            if d > 0.0 {
                limit = limit.min(c.min[axis] - body.half_width - EPS);
            } else {
                limit = limit.max(c.max[axis] + body.half_width + EPS);
            }
        }
        // Не даём «отскочить» назад дальше исходной точки.
        let new = if d > 0.0 { limit.max(feet[axis]).min(moved[axis]) } else { limit.min(feet[axis]).max(moved[axis]) };
        let mut candidate = *feet;
        candidate[axis] = new;
        if self.body_is_free(body, candidate) {
            *feet = candidate;
        }
        true
    }

    /// Возвращает (стоит_на_земле, ударился_головой).
    fn move_vertical(&self, body: &Body, feet: &mut Vec3, d: f32) -> (bool, bool) {
        let mut moved = *feet;
        moved.y += d;
        let a = body.aabb_at(moved);
        let hits: Vec<&Aabb> = self.near(a).filter(|c| c.overlaps(&a)).collect();
        let ground = self.ground_height(moved.x, moved.z);
        if hits.is_empty() && moved.y >= ground {
            *feet = moved;
            return (false, false);
        }
        if d < 0.0 {
            let top = hits.iter().map(|c| c.max.y).fold(ground, f32::max);
            feet.y = top.min(feet.y);
            (true, false)
        } else {
            if hits.is_empty() {
                // Под землёй и движемся вверх: просто выталкиваем на поверхность.
                feet.y = ground;
                return (true, false);
            }
            let bottom = hits.iter().map(|c| c.min.y).fold(f32::MAX, f32::min);
            feet.y = (bottom - body.height - EPS).max(feet.y);
            (false, true)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn floor() -> LevelColliders {
        with(vec![])
    }

    fn with(extra: Vec<Aabb>) -> LevelColliders {
        let mut boxes = vec![Aabb::new(Vec3::new(-50.0, -1.0, -50.0), Vec3::new(50.0, 0.0, 50.0))];
        boxes.extend(extra);
        LevelColliders::new(boxes, None)
    }

    #[test]
    fn extra_boxes_block_and_can_be_replaced() {
        let floor = Aabb::new(Vec3::new(-50.0, -1.0, -50.0), Vec3::new(50.0, 0.0, 50.0));
        let door = (Aabb::new(Vec3::new(-10.0, 0.0, -1.0), Vec3::new(-9.8, 2.2, 1.0)), true);
        let switch = (Aabb::new(Vec3::new(10.0, 0.0, -1.0), Vec3::new(10.2, 2.0, 1.0)), 0);
        let mut level = LevelColliders::with_switches(vec![floor], None, vec![door], Vec::new(), vec![switch], 1);
        let copy = level.clone();
        let table = Aabb::new(Vec3::new(2.0, 0.0, -1.0), Vec3::new(2.7, 0.9, 1.0));
        let walk = |level: &LevelColliders| {
            let mut feet = Vec3::ZERO;
            for _ in 0..60 {
                level.move_body(&Body::STANDING, &mut feet, Vec3::new(0.1, -0.01, 0.0), true);
            }
            feet.x
        };
        assert!(walk(&level) > 5.0);
        level.set_extra(vec![table]);
        assert!(walk(&level) < 2.0, "сквозь прилавок не пройти и на него не зашагнуть");
        assert!(level.point_in_wall(Vec3::new(2.3, 0.5, 0.0)).is_some());
        // Двери и группы на месте и общие с копиями.
        copy.set_door_open(0, false);
        assert!(!level.body_is_free(&Body::STANDING, Vec3::new(-9.9, 0.0, 0.0)));
        assert!(level.body_is_free(&Body::STANDING, Vec3::new(10.1, 0.0, 0.0)));
        level.set_switch(0, true);
        assert!(!level.body_is_free(&Body::STANDING, Vec3::new(10.1, 0.0, 0.0)));
        // Замена, а не добавление: старый прилавок исчез.
        level.set_extra(vec![table]);
        level.set_extra(vec![Aabb::new(Vec3::new(-3.0, 0.0, -1.0), Vec3::new(-2.5, 0.9, 1.0))]);
        assert_eq!(level.0.len(), 4);
        assert!(walk(&level) > 5.0);
    }

    #[test]
    fn doors_block_only_when_closed() {
        let mut boxes = vec![Aabb::new(Vec3::new(-50.0, -1.0, -50.0), Vec3::new(50.0, 0.0, 50.0))];
        boxes.push(Aabb::new(Vec3::new(2.0, 0.0, -5.0), Vec3::new(2.2, 3.0, -0.6)));
        boxes.push(Aabb::new(Vec3::new(2.0, 0.0, 0.6), Vec3::new(2.2, 3.0, 5.0)));
        let level = LevelColliders::with_doors(boxes, None, vec![(Aabb::new(Vec3::new(2.05, 0.0, -0.6), Vec3::new(2.15, 2.2, 0.6)), false)]);
        let copy = level.clone();
        let walk = |level: &LevelColliders| {
            let mut feet = Vec3::ZERO;
            for _ in 0..100 {
                level.move_body(&Body::STANDING, &mut feet, Vec3::new(0.1, -0.01, 0.0), true);
            }
            feet.x
        };
        assert!(walk(&level) < 2.0);
        copy.set_door_open(0, true);
        assert!(level.door_open(0), "флаги общие у копий");
        assert!(walk(&level) > 5.0);
    }

    /// Перебор коробок один раз на отрезок даёт тот же ответ, что проверка каждой точки.
    #[test]
    fn segment_samples_match_point_checks() {
        let level = crate::level::city_colliders();
        // Часть дверей открыта: открытые створки не мешают ни так, ни так.
        for id in (0..level.door_count()).step_by(3) {
            level.set_door_open(id, true);
        }
        let mut seed = 0x9E37_79B9u32;
        let mut rnd = |lo: f32, hi: f32| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            lo + (hi - lo) * (seed as f32 / u32::MAX as f32)
        };
        let (mut hits, mut clear) = (0, 0);
        for k in 0..20_000 {
            let mut from = Vec3::new(rnd(-320.0, 320.0), rnd(-2.0, 12.0), rnd(-180.0, 190.0));
            // И ровно на уровне пола и этажей: точка на грани коробки — не внутри.
            if k % 7 == 0 {
                from.y = from.y.round();
            }
            let len = if k % 10 == 0 { rnd(30.0, 120.0) } else { rnd(0.0, 25.0) };
            // Каждый пятый отрезок — строго вдоль оси (там у проверки «внутри» самые тонкие места).
            let dir = match k % 5 {
                0 => Vec3::X,
                1 => Vec3::NEG_Z,
                _ => Vec3::new(rnd(-1.0, 1.0), rnd(-0.4, 0.4), rnd(-1.0, 1.0)).normalize_or(Vec3::X),
            };
            let to = from + dir * len;
            let steps = ((len / 0.15).ceil().max(1.0)) as usize;
            let by_points = (1..steps).any(|i| level.point_solid(from + (to - from) * (i as f32 / steps as f32)));
            assert_eq!(level.samples_hit_solid(from, to, steps), by_points, "{from} -> {to}");
            if by_points {
                hits += 1;
            } else {
                clear += 1;
            }
        }
        // Проверка осмысленная: есть и отрезки сквозь стены, и чистые.
        assert!(hits > 2000 && clear > 2000, "сквозь стены {hits}, чистых {clear}");
    }

    #[test]
    fn stands_on_floor() {
        let level = floor();
        let mut feet = Vec3::new(0.0, 1.0, 0.0);
        let mut grounded = false;
        for _ in 0..200 {
            grounded = level.move_body(&Body::STANDING, &mut feet, Vec3::new(0.0, -0.05, 0.0), grounded).grounded;
        }
        assert!(grounded);
        assert!(feet.y.abs() < 0.01, "feet.y = {}", feet.y);
    }

    #[test]
    fn blocked_by_wall() {
        let level = with(vec![Aabb::new(Vec3::new(2.0, 0.0, -5.0), Vec3::new(3.0, 3.0, 5.0))]);
        let mut feet = Vec3::ZERO;
        for _ in 0..100 {
            level.move_body(&Body::STANDING, &mut feet, Vec3::new(0.1, -0.01, 0.0), true);
        }
        assert!(feet.x <= 2.0 - 0.3 + 0.01 && feet.x > 1.5, "feet.x = {}", feet.x);
    }

    #[test]
    fn climbs_step() {
        let level = with(vec![Aabb::new(Vec3::new(2.0, 0.0, -5.0), Vec3::new(10.0, 0.4, 5.0))]);
        let mut feet = Vec3::ZERO;
        let mut grounded = true;
        for _ in 0..100 {
            grounded = level.move_body(&Body::STANDING, &mut feet, Vec3::new(0.1, -0.05, 0.0), grounded).grounded;
        }
        assert!(feet.x > 5.0 && (feet.y - 0.4).abs() < 0.01, "feet = {feet}");
    }

    #[test]
    fn does_not_climb_high_wall() {
        let level = with(vec![Aabb::new(Vec3::new(2.0, 0.0, -5.0), Vec3::new(10.0, 1.0, 5.0))]);
        let mut feet = Vec3::ZERO;
        let mut grounded = true;
        for _ in 0..100 {
            grounded = level.move_body(&Body::STANDING, &mut feet, Vec3::new(0.1, -0.05, 0.0), grounded).grounded;
        }
        assert!(feet.x < 2.0, "feet = {feet}");
    }

    #[test]
    fn walks_up_and_down_a_hill() {
        // Склон 1:4 вверх по X до высоты 8, потом вниз.
        let nx = 41;
        let data: Vec<f32> = (0..nx * nx).map(|i| {
            let x = (i % nx) as f32 * 2.0 - 40.0;
            (8.0 - x.abs() * 0.25).max(0.0)
        }).collect();
        let hf = HeightField { origin: Vec2::splat(-40.0), cell: 2.0, nx, nz: nx, data, holes: vec![], round: vec![], beyond: None };
        let level = LevelColliders::new(vec![], Some(hf));
        let mut feet = Vec3::new(-35.0, 0.0, 0.0);
        let mut grounded = true;
        let mut max_y: f32 = 0.0;
        for _ in 0..700 {
            grounded = level.move_body(&Body::STANDING, &mut feet, Vec3::new(0.1, -0.05, 0.0), grounded).grounded;
            max_y = max_y.max(feet.y);
            assert!(feet.y >= level.ground_height(feet.x, feet.z) - 0.02, "под землёй: {feet}");
        }
        assert!(feet.x > 30.0, "не прошёл через холм: {feet}");
        assert!(max_y > 7.0, "не поднялся на холм: {max_y}");
        assert!(grounded && feet.y < 1.5, "не спустился: {feet}");
        assert!(level.point_solid(Vec3::new(0.0, 5.0, 0.0)));
        assert!(!level.point_solid(Vec3::new(0.0, 9.0, 0.0)));
    }
}

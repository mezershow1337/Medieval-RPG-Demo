//! Что в городе закрыто от солнца: утварь, мебель и товары под крышами.
//!
//! Карта теней хранит только ближнюю к солнцу поверхность. Стол в комнате под крышей не попадает в
//! неё ни точкой, а рисовался в неё каждый кадр вместе со всей посудой: на улицах города таких
//! треугольников в тенях солнца половина. Здесь находится всё, что закрыто целиком: город
//! раскладывается на плоскость поперёк луча клетками по [`TEXEL`], в каждой остаётся ближняя к
//! солнцу стена или крыша, и меш закрыт, если за ней каждая клетка, которую задевает хоть одна
//! рамка его вещей. Карта теней без таких мешей та же, что с ними.
//!
//! Солнце ползёт медленно, поэтому кто закрыт, считается в фоне для каждых [`STEP`] игровых секунд, на
//! их начало и конец, и не рисуется то, что закрыто и там и там. Двери, люди и всё подвижное сюда
//! не входит: они ничего не закрывают и рисуются всегда.
//!
//! `MRPG_SUN_COVER=0` — рисовать в тени всё, как раньше (для замеров «до/после»).

use super::{DecorMesh, Mat};
use bevy::mesh::VertexAttributeValues;
use bevy::prelude::*;
use bevy::tasks::{AsyncComputeTaskPool, Task, block_on};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Клетка карты, м.
const TEXEL: f32 = 0.1;
/// Сторона плитки карты в клетках: карта считается плитками, и каждая помещается в кеш ядра.
const TILE: usize = 256;
/// На сколько рамки шире настоящих, м: луч проходит и мимо середины клетки, а стены и крыши у
/// упрощённых копий сдвинуты на пару сантиметров.
const GROW: f32 = 0.1;
/// Сколько рамок у меша, не больше: чем их больше, тем точнее видно, что он весь под крышей.
const HEAPS: usize = 16;
/// Через сколько игровых секунд считается новая сторона солнца. За это время оно проходит 1,25°, и
/// пятно света из окна в десяти метрах сдвигается на 20 см — не дальше, чем рамка с запасом
/// [`GROW`]: проскочить через вещь между двумя сторонами оно не успевает.
const STEP: f64 = 300.0;
/// Косинус наибольшего угла между светом и посчитанной стороной (1,9°: шаг и отставание солнца на
/// небе, `daylight`). Больше — солнце сменилось луной или время прыгнуло, и посчитанное не годится.
const NEAR: f32 = 0.99945;

/// Меш города: его номер в [`Cover`].
#[derive(Component, Clone, Copy)]
pub struct InTown(pub u32);

/// Рамки вещей меша — кучками, не больше [`HEAPS`]: пополам делится та, что занимает больше места.
pub(super) fn heaps(things: Vec<(Vec3, Vec3)>) -> Vec<(Vec3, Vec3)> {
    let around = |l: &[(Vec3, Vec3)]| l.iter().fold((Vec3::MAX, Vec3::MIN), |(a, b), x| (a.min(x.0), b.max(x.1)));
    let size = |(a, b): (Vec3, Vec3)| {
        let d = b - a;
        d.x * d.y + d.y * d.z + d.z * d.x
    };
    let mut heaps = vec![(around(&things), things)];
    while heaps.len() < HEAPS {
        let Some(k) = (0..heaps.len()).filter(|&k| heaps[k].1.len() > 1).max_by(|&a, &b| size(heaps[a].0).total_cmp(&size(heaps[b].0))) else { break };
        let ((a, b), mut head) = heaps.swap_remove(k);
        let axis = (b - a).max_position();
        head.sort_by(|x, y| (x.0[axis] + x.1[axis]).total_cmp(&(y.0[axis] + y.1[axis])));
        let tail = head.split_off(head.len() / 2);
        heaps.extend([(around(&head), head), (around(&tail), tail)]);
    }
    heaps.into_iter().map(|h| h.0).collect()
}

/// Стены, крыши и полы города и рамки того, что они закрывают.
#[derive(Default)]
pub struct Cover {
    pos: Vec<Vec3>,
    idx: Vec<[u32; 3]>,
    /// Рамка и чья она (номер меша).
    boxes: Vec<(Vec3, Vec3, u32)>,
    /// Сколько мешей.
    meshes: usize,
}

/// Плоскость поперёк луча.
struct Plane {
    to: Vec3,
    u: Vec3,
    v: Vec3,
}

impl Plane {
    fn new(to: Vec3) -> Self {
        let to = to.normalize();
        let u = to.any_orthonormal_vector();
        Plane { to, u, v: to.cross(u) }
    }

    /// Место на плоскости в клетках и высота к солнцу в метрах.
    fn at(&self, p: Vec3) -> Vec3 {
        Vec3::new(p.dot(self.u) / TEXEL, p.dot(self.v) / TEXEL, p.dot(self.to))
    }

    /// Прямоугольник рамки на плоскости, клетки.
    fn rect(&self, lo: Vec3, hi: Vec3) -> (Vec2, Vec2) {
        let (c, h) = (self.at((lo + hi) * 0.5).truncate(), (hi - lo) * 0.5);
        let r = Vec2::new(self.u.abs().dot(h), self.v.abs().dot(h)) / TEXEL;
        (c - r, c + r)
    }
}

impl Cover {
    /// Меши уровня — по порядку, номер меша — его место в `parts`.
    pub(super) fn new(parts: &[DecorMesh]) -> Self {
        let mut out = Cover { meshes: parts.len(), ..default() };
        for (id, p) in parts.iter().enumerate() {
            out.boxes.extend(p.things.iter().map(|b| (b.0, b.1, id as u32)));
            if !p.shell || matches!(p.mat, Mat::Water | Mat::Terrain | Mat::Leaves | Mat::Conifer | Mat::HerbGreen | Mat::HerbSilver | Mat::Glass) {
                continue;
            }
            // Копия с допуском 2 см легче, а запас [`GROW`] больше допуска.
            let mesh = p.lods.iter().find(|l| l.0 < 0.3 * GROW).map_or(Some(&p.mesh), |l| l.1.as_ref());
            let Some(mesh) = mesh else { continue };
            let (Some(VertexAttributeValues::Float32x3(pos)), Some(idx)) = (mesh.attribute(Mesh::ATTRIBUTE_POSITION), mesh.indices()) else { continue };
            let from = out.pos.len() as u32;
            out.pos.extend(pos.iter().map(|q| Vec3::from(*q) + p.origin));
            let mut idx = idx.iter().map(|i| from + i as u32);
            while let (Some(a), Some(b), Some(c)) = (idx.next(), idx.next(), idx.next()) {
                out.idx.push([a, b, c]);
            }
        }
        out
    }

    /// Сколько треугольников закрывают и сколько рамок проверяется.
    #[cfg(test)]
    pub(super) fn size(&self) -> (usize, usize) {
        (self.idx.len(), self.boxes.len())
    }

    /// Закрыт ли каждый меш, если смотреть со стороны `to` (на солнце).
    pub fn hidden(&self, to: Vec3) -> Vec<bool> {
        let mut hidden = vec![false; self.meshes];
        self.boxes.iter().for_each(|b| hidden[b.2 as usize] = true);
        if self.boxes.is_empty() {
            return hidden;
        }
        let plane = Plane::new(to);
        let grown: Vec<(Vec3, Vec3)> = self.boxes.iter().map(|b| (b.0 - GROW, b.1 + GROW)).collect();
        let rects: Vec<(Vec2, Vec2)> = grown.iter().map(|b| plane.rect(b.0, b.1)).collect();
        let (lo, hi) = rects.iter().fold((Vec2::MAX, Vec2::MIN), |(a, b), r| (a.min(r.0), b.max(r.1)));
        let lo = lo.floor();
        let side = TILE as f32;
        let (w, h) = (((hi.x - lo.x) / side) as usize + 1, ((hi.y - lo.y) / side) as usize + 1);
        // По плиткам: сперва рамки, потом треугольники — только в плитки, где есть рамки.
        let tiles_of = |a: Vec2, b: Vec2| {
            let (a, b) = ((a - lo) / side, (b - lo) / side);
            let clamp = |x: f32, n: usize| (x.max(0.0) as usize).min(n - 1);
            let outside = b.x < 0.0 || b.y < 0.0 || a.x >= w as f32 || a.y >= h as f32;
            let (x0, y0, x1, y1) = (clamp(a.x, w), clamp(a.y, h), clamp(b.x, w), clamp(b.y, h));
            (!outside).then_some((y0..=y1).flat_map(move |y| (x0..=x1).map(move |x| y * w + x))).into_iter().flatten()
        };
        let box_tiles = Bins::new(w * h, rects.len(), |i, put| tiles_of(rects[i].0, rects[i].1).for_each(put));
        let flat: Vec<Vec3> = self.pos.iter().map(|p| plane.at(*p)).collect();
        let tri_tiles = Bins::new(w * h, self.idx.len(), |i, put| {
            let [a, b, c] = self.idx[i].map(|v| flat[v as usize].truncate());
            tiles_of(a.min(b).min(c), a.max(b).max(c)).filter(|t| !box_tiles.of(*t).is_empty()).for_each(put);
        });
        let mut depth = vec![f32::MIN; TILE * TILE];
        for tile in 0..w * h {
            let boxes = box_tiles.of(tile);
            if boxes.iter().all(|&b| !hidden[self.boxes[b as usize].2 as usize]) {
                continue;
            }
            let corner = lo + Vec2::new((tile % w) as f32, (tile / w) as f32) * side;
            depth.fill(f32::MIN);
            for &t in tri_tiles.of(tile) {
                raster(&mut depth, self.idx[t as usize].map(|v| flat[v as usize] - corner.extend(0.0)));
            }
            for &b in boxes {
                let of = self.boxes[b as usize].2 as usize;
                if hidden[of] && !covered(&depth, &plane, corner, grown[b as usize], rects[b as usize]) {
                    hidden[of] = false;
                }
            }
        }
        hidden
    }
}

/// Что лежит в каждой плитке: номера подряд.
struct Bins {
    start: Vec<u32>,
    items: Vec<u32>,
}

impl Bins {
    fn new(bins: usize, n: usize, tiles: impl Fn(usize, &mut dyn FnMut(usize))) -> Self {
        let mut start = vec![0u32; bins + 1];
        for i in 0..n {
            tiles(i, &mut |t| start[t + 1] += 1);
        }
        for t in 0..bins {
            start[t + 1] += start[t];
        }
        let mut next = start.clone();
        let mut items = vec![0; start[bins] as usize];
        for i in 0..n {
            tiles(i, &mut |t| {
                items[next[t] as usize] = i as u32;
                next[t] += 1;
            });
        }
        Bins { start, items }
    }

    fn of(&self, t: usize) -> &[u32] {
        &self.items[self.start[t] as usize..self.start[t + 1] as usize]
    }
}

/// Треугольник в плитку: в каждой клетке остаётся ближнее к солнцу. Считаются только лицевые к
/// солнцу: изнанку односторонней стены видеокарта в тень не рисует.
fn raster(depth: &mut [f32], [a, b, c]: [Vec3; 3]) {
    let area = (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x);
    if area < 1e-6 {
        return;
    }
    let last = TILE as f32 - 1.0;
    let lo = (a.min(b).min(c).truncate() - 0.5).ceil().max(Vec2::ZERO);
    let hi = (a.max(b).max(c).truncate() - 0.5).floor().min(Vec2::splat(last));
    if lo.x > hi.x || lo.y > hi.y {
        return;
    }
    let inv = 1.0 / area;
    // Доли вершин a и b линейны по клеткам.
    let (ax, ay) = ((b.y - c.y) * inv, (c.x - b.x) * inv);
    let (bx, by) = ((c.y - a.y) * inv, (a.x - c.x) * inv);
    let (x0, x1) = (lo.x as usize, hi.x as usize);
    for y in lo.y as usize..=hi.y as usize {
        let (px, py) = (lo.x + 0.5 - c.x, y as f32 + 0.5 - c.y);
        let (mut wa, mut wb) = (ax * px + ay * py, bx * px + by * py);
        for d in &mut depth[y * TILE + x0..=y * TILE + x1] {
            if wa >= -1e-5 && wb >= -1e-5 && wa + wb <= 1.0 + 1e-5 {
                *d = d.max(c.z + wa * (a.z - c.z) + wb * (b.z - c.z));
            }
            wa += ax;
            wb += bx;
        }
    }
}

/// Закрыта ли часть рамки, попавшая в плитку: в каждой её клетке поверхность ближе к солнцу, чем
/// ближняя сторона рамки.
fn covered(depth: &[f32], plane: &Plane, corner: Vec2, (lo, hi): (Vec3, Vec3), (a, b): (Vec2, Vec2)) -> bool {
    let last = TILE as f32 - 1.0;
    let (a, b) = ((a - corner).floor().max(Vec2::ZERO), (b - corner).floor().min(Vec2::splat(last)));
    // Прямая через клетку: `o + to·t`; где она входит в рамку и где выходит к солнцу.
    let d = plane.to.to_array().map(|k| if k.abs() < 1e-4 { 1e-4f32.copysign(k) } else { k });
    let start = plane.u * ((corner.x + a.x + 0.5) * TEXEL) + plane.v * ((corner.y + a.y + 0.5) * TEXEL);
    let mut near = [0.0; 3];
    let mut far = [0.0; 3];
    let (mut dx, mut dy) = ([0.0; 3], [0.0; 3]);
    for k in 0..3 {
        let (n, f) = if d[k] > 0.0 { (lo[k], hi[k]) } else { (hi[k], lo[k]) };
        (near[k], far[k]) = ((n - start[k]) / d[k], (f - start[k]) / d[k]);
        (dx[k], dy[k]) = (-plane.u[k] * TEXEL / d[k], -plane.v[k] * TEXEL / d[k]);
    }
    let (w, h) = ((b.x - a.x) as i32 + 1, (b.y - a.y) as i32 + 1);
    for y in 0..h {
        let row = (a.y as usize + y as usize) * TILE + a.x as usize;
        for x in 0..w {
            let at = |t: &[f32; 3], k: usize| t[k] + dx[k] * x as f32 + dy[k] * y as f32;
            let enter = at(&near, 0).max(at(&near, 1)).max(at(&near, 2));
            let leave = at(&far, 0).min(at(&far, 1)).min(at(&far, 2));
            if enter <= leave && depth[row + x as usize] < leave {
                return false;
            }
        }
    }
    true
}

/// Посчитанная сторона.
struct Side {
    /// Номер шага, на начало которого она посчитана.
    of: i64,
    to: Vec3,
    hidden: Vec<bool>,
}

/// Кто закрыт от солнца сейчас.
#[derive(Resource)]
pub struct SunCover {
    cover: Arc<Cover>,
    sides: Vec<Side>,
    task: Option<Task<Side>>,
    /// Начало и конец этого шага и кто закрыт и там и там; `None` — ещё не посчитано.
    now: Option<(i64, [Vec3; 2], Vec<bool>)>,
}

impl SunCover {
    pub(super) fn new(parts: &[DecorMesh]) -> Self {
        SunCover { cover: Arc::new(Cover::new(parts)), sides: Vec::new(), task: None, now: None }
    }

    /// Закрытые меши (по номерам [`InTown`]), если свет идёт от `to`; `None` — для этой стороны
    /// ничего не посчитано, рисуется всё.
    pub fn hidden(&self, to: Vec3) -> Option<&[bool]> {
        let (_, ends, hidden) = self.now.as_ref().filter(|_| !OFF.load(Ordering::Relaxed))?;
        ends.iter().all(|e| e.dot(to) > NEAR).then_some(hidden.as_slice())
    }
}

static OFF: AtomicBool = AtomicBool::new(false);

/// В тени рисуется всё, как раньше, — для снимка сравнения (`MRPG_TOUR_AB=far`).
pub fn set_off(off: bool) {
    OFF.store(off, Ordering::Relaxed);
}

/// Включено ли (`MRPG_SUN_COVER=0` — нет).
pub(super) fn enabled() -> bool {
    !std::env::var("MRPG_SUN_COVER").is_ok_and(|v| v.trim() == "0")
}

static BUILDING: AtomicBool = AtomicBool::new(false);

/// Считается ли закрытое для этого часа (снимки и замеры ждут).
pub fn building() -> bool {
    BUILDING.load(Ordering::Relaxed)
}

pub struct CoverPlugin;

impl Plugin for CoverPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, follow_sun.run_if(resource_exists::<SunCover>));
    }
}

/// Считает в фоне стороны солнца на начало и конец этого шага и на конец следующего.
fn follow_sun(clock: Option<Res<crate::world_clock::WorldClock>>, mut sun: ResMut<SunCover>) {
    let Some(clock) = clock else { return };
    let now = (crate::daylight::sky_time(&clock) / STEP).floor() as i64;
    if sun.task.as_ref().is_some_and(|t| t.is_finished())
        && let Some(task) = sun.task.take()
    {
        let side = block_on(task);
        sun.sides.push(side);
    }
    sun.sides.retain(|s| (now..=now + 2).contains(&s.of));
    if sun.now.as_ref().is_none_or(|n| n.0 != now) {
        let side = |of: i64| sun.sides.iter().find(|s| s.of == of);
        let both = side(now).zip(side(now + 1)).map(|(a, b)| (now, [a.to, b.to], a.hidden.iter().zip(&b.hidden).map(|(a, b)| *a && *b).collect()));
        BUILDING.store(both.is_none(), Ordering::Relaxed);
        sun.now = both;
    }
    if sun.task.is_none()
        && let Some(of) = (now..=now + 2).find(|of| !sun.sides.iter().any(|s| s.of == *of))
    {
        let cover = sun.cover.clone();
        sun.task = Some(AsyncComputeTaskPool::get().spawn(async move {
            let to = crate::graphics::mood_at(of as f64 * STEP).sun;
            Side { of, to, hidden: cover.hidden(to) }
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quad(c: &mut Cover, p: [Vec3; 4]) {
        let n = c.pos.len() as u32;
        c.pos.extend(p);
        c.idx.extend([[n, n + 1, n + 2], [n, n + 2, n + 3]]);
    }

    /// Прямоугольник лицом вверх.
    fn roof(c: &mut Cover, a: Vec2, b: Vec2, y: f32) {
        quad(c, [Vec3::new(a.x, y, b.y), Vec3::new(b.x, y, b.y), Vec3::new(b.x, y, a.y), Vec3::new(a.x, y, a.y)]);
    }

    /// Навес 6 × 6 м на высоте 3 м и коробка под ним.
    fn canopy(at: Vec3) -> Cover {
        let mut c = Cover { meshes: 1, boxes: vec![(at - 0.3, at + 0.3, 0)], ..default() };
        roof(&mut c, Vec2::splat(-3.0), Vec2::splat(3.0), 3.0);
        c
    }

    #[test]
    fn a_roof_hides_what_is_under_it() {
        let c = canopy(Vec3::new(0.0, 1.0, 0.0));
        assert!(c.hidden(Vec3::Y)[0], "полдень: под серединой навеса темно");
        assert!(c.hidden(Vec3::new(0.3, 1.0, 0.2))[0], "солнце чуть сбоку — ещё темно");
        assert!(!c.hidden(Vec3::new(1.0, 0.4, 0.0))[0], "низкое солнце светит под навес");
        assert!(!c.hidden(Vec3::NEG_Y)[0], "снизу навес не закрывает");
        assert!(!canopy(Vec3::new(2.9, 1.0, 0.0)).hidden(Vec3::Y)[0], "у края навеса коробка торчит наружу");
        assert!(!canopy(Vec3::new(0.0, 3.0, 0.0)).hidden(Vec3::Y)[0], "коробка проходит сквозь навес");
        let mut ceiling = canopy(Vec3::new(0.0, 1.0, 0.0));
        ceiling.idx.iter_mut().for_each(|t| t.swap(0, 1));
        assert!(!ceiling.hidden(Vec3::Y)[0], "у потолка без крыши к солнцу изнанка — в карте теней его нет");
    }

    /// Дыра в крыше шириной в ладонь видна, где бы ни прошли границы плиток.
    #[test]
    fn a_hole_in_the_roof_lets_the_sun_in() {
        for shift in 0..40 {
            let x = shift as f32 * 1.37;
            let mut c = Cover { meshes: 1, boxes: vec![(Vec3::new(x - 1.0, 0.0, -1.0), Vec3::new(x + 1.0, 1.0, 1.0), 0)], ..default() };
            for (a, b) in [(x - 5.0, x + 0.3), (x + 0.55, x + 5.0)] {
                roof(&mut c, Vec2::new(a, -5.0), Vec2::new(b, 5.0), 3.0);
            }
            assert!(!c.hidden(Vec3::Y)[0], "дыра у {x} не замечена");
            roof(&mut c, Vec2::new(x + 0.2, -5.0), Vec2::new(x + 0.65, 5.0), 3.5);
            assert!(c.hidden(Vec3::Y)[0], "дыра у {x} заделана");
        }
    }

    /// Меш без вещей (земля, вода) рисуется всегда, даже под навесом.
    #[test]
    fn a_mesh_without_things_is_never_hidden() {
        let mut c = canopy(Vec3::new(0.0, 1.0, 0.0));
        c.meshes = 2;
        assert_eq!(c.hidden(Vec3::Y), [true, false]);
        c.boxes.clear();
        assert_eq!(c.hidden(Vec3::Y), [false, false]);
    }

    #[test]
    fn heaps_keep_every_thing_inside() {
        let at = |i: usize| Vec3::new((i * 37 % 101) as f32, (i * 13 % 7) as f32, (i * 61 % 89) as f32) * 0.2;
        for n in [1, 2, 15, 16, 17, 300] {
            let things: Vec<(Vec3, Vec3)> = (0..n).map(|i| (at(i), at(i) + Vec3::new(0.3, 0.1 + (i % 3) as f32, 0.2))).collect();
            let heaps = heaps(things.clone());
            assert_eq!(heaps.len(), n.min(HEAPS));
            for t in things {
                assert!(heaps.iter().any(|h| h.0.cmple(t.0).all() && h.1.cmpge(t.1).all()), "вещь {t:?} не в кучке");
            }
        }
    }

    /// Свет весь день рядом с посчитанными сторонами; всё рисуется только на смене солнца и луны.
    #[test]
    fn the_sun_stays_near_the_counted_sides() {
        let sun = |t: f64| crate::graphics::mood_at(t).sun.normalize();
        let day = 86400;
        let mut lost = 0;
        for t in (0..day).step_by(50) {
            let t = t as f64;
            let k = (t / STEP).floor();
            let c = SunCover { cover: default(), sides: Vec::new(), task: None, now: Some((k as i64, [sun(k * STEP), sun((k + 1.0) * STEP)], vec![true])) };
            // Свет на небе отстаёт от солнца не больше чем на четверть градуса — минуту.
            lost += [t, (t - 60.0).max(0.0)].iter().any(|t| c.hidden(sun(*t)).is_none()) as usize;
        }
        assert!(lost <= 24, "{lost} из {} раз", day / 50);
    }
}

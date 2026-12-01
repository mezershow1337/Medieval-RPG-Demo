//! Проверка геометрии уровня на недочёты (`medieval_rpg audit <папка>`):
//!
//! * **висит в воздухе** — детали (и группы касающихся друг друга деталей), которые ни через
//!   что не опираются на землю, стены или воду;
//! * **щель под вещью** — стоит на земле одним краем, а другой край на склоне висит;
//! * **земля сквозь настил** — рельеф проступает сквозь дорожку, мостовую, пол площадки;
//! * **мерцание** — две разные детали лежат гранями в одной плоскости (одного материала или
//!   одной ступени `depth_rank`), и видеокарта не может решить, какая ближе.
//!
//! Сравнивается то, что рисуется: настоящие треугольники рельефа и декора, а не формулы.
//! На выходе `report.txt`, `issues.json` и списки точек для обхода камерой (`tour_*.txt`,
//! формат `MRPG_TOUR`) — посмотреть каждое место глазами.

use super::{Layout, Mat, MeshBuilder};
use bevy::math::{Vec2, Vec3};
use std::collections::HashMap;
use std::fmt::Write as _;

/// Касание: ближе этого (м) — детали соприкасаются.
const TOUCH: f32 = 0.03;
/// Шаг сетки поиска (м).
const CELL: f32 = 1.0;

#[derive(Clone, Debug)]
pub struct Issue {
    pub kind: &'static str,
    pub mat: String,
    pub min: Vec3,
    pub max: Vec3,
    /// Насколько плохо: высота над опорой, ширина щели, площадь — по виду.
    pub size: f32,
    pub note: String,
}

impl Issue {
    fn center(&self) -> Vec3 {
        (self.min + self.max) * 0.5
    }
}

/// Деталь: связный кусок одного меша (или коробка уровня).
struct Part {
    mat: Mat,
    variant: u8,
    tris: Vec<[Vec3; 3]>,
    min: Vec3,
    max: Vec3,
}

fn is_ground(mat: Mat) -> bool {
    matches!(mat, Mat::Terrain | Mat::Earth)
}

fn skip(mat: Mat) -> bool {
    matches!(mat, Mat::Water | Mat::Coals | Mat::Glass)
}

/// Разбить меш на связные куски (вершины склеиваются по положению с точностью до миллиметра).
fn split(mat: Mat, mb: &MeshBuilder, out: &mut Vec<Part>) {
    let with_v: Vec<([Vec3; 3], u8)> = mb.triangles_with_variant().collect();
    let tris: Vec<[Vec3; 3]> = with_v.iter().map(|t| t.0).collect();
    let key = |p: Vec3| ((p.x * 1000.0).round() as i64, (p.y * 1000.0).round() as i64, (p.z * 1000.0).round() as i64);
    let mut ids: HashMap<(i64, i64, i64), usize> = HashMap::new();
    let mut parent: Vec<usize> = Vec::new();
    fn find(p: &mut [usize], mut i: usize) -> usize {
        while p[i] != i {
            p[i] = p[p[i]];
            i = p[i];
        }
        i
    }
    let mut tri_v = Vec::with_capacity(tris.len());
    for t in &tris {
        let v = t.map(|p| {
            let n = ids.len();
            *ids.entry(key(p)).or_insert_with(|| {
                parent.push(n);
                n
            })
        });
        let (a, b, c) = (find(&mut parent, v[0]), find(&mut parent, v[1]), find(&mut parent, v[2]));
        parent[b] = a;
        let c = find(&mut parent, c);
        parent[c] = a;
        tri_v.push(v[0]);
    }
    let mut groups: HashMap<usize, Vec<[Vec3; 3]>> = HashMap::new();
    let mut variant: HashMap<usize, u8> = HashMap::new();
    for ((t, v), (_, var)) in tris.iter().zip(tri_v).zip(&with_v) {
        let r = find(&mut parent, v);
        groups.entry(r).or_default().push(*t);
        variant.entry(r).or_insert(*var);
    }
    let variant: HashMap<u64, u8> = groups.iter().map(|(r, t)| (key3(t[0][0]), variant[r])).collect();
    let mut groups: Vec<_> = groups.into_values().collect();
    groups.sort_by(|a, b| a[0][0].x.total_cmp(&b[0][0].x).then(a[0][0].z.total_cmp(&b[0][0].z)));
    for tris in groups {
        let (mut min, mut max) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
        for p in tris.iter().flatten() {
            min = min.min(*p);
            max = max.max(*p);
        }
        let variant = variant.get(&key3(tris[0][0])).copied().unwrap_or(0);
        out.push(Part { mat, variant, tris, min, max });
    }
}

fn key3(p: Vec3) -> u64 {
    let q = |x: f32| ((x * 1000.0).round() as i64 as u64) & 0x1F_FFFF;
    (q(p.x) << 42) | (q(p.y) << 21) | q(p.z)
}

fn cuboid_tris(min: Vec3, max: Vec3) -> Vec<[Vec3; 3]> {
    let mut mb = MeshBuilder::default();
    mb.cuboid(min, max);
    mb.triangles().collect()
}

/// Высота нарисованного рельефа: по его треугольникам.
struct Ground {
    cells: HashMap<(i32, i32), Vec<[Vec3; 3]>>,
}

const GCELL: f32 = 4.0;

/// Выше рельефа на столько треугольник материала Earth — уже не земля (обмазка, конопатка).
const EARTH_LIFT: f32 = 1.5;

impl Ground {
    fn new(tris: impl Iterator<Item = [Vec3; 3]>) -> Ground {
        let mut cells: HashMap<(i32, i32), Vec<[Vec3; 3]>> = HashMap::new();
        for t in tris {
            let (lo, hi) = xz_box(&t, 0.0);
            for i in (lo.x / GCELL).floor() as i32..=(hi.x / GCELL).floor() as i32 {
                for j in (lo.y / GCELL).floor() as i32..=(hi.y / GCELL).floor() as i32 {
                    cells.entry((i, j)).or_default().push(t);
                }
            }
        }
        Ground { cells }
    }

    /// Высота самого верхнего треугольника рельефа над точкой (None — дыра или край карты).
    fn y(&self, x: f32, z: f32) -> Option<f32> {
        let tris = self.cells.get(&((x / GCELL).floor() as i32, (z / GCELL).floor() as i32))?;
        let mut best: Option<f32> = None;
        for t in tris {
            if let Some(y) = tri_y(t, x, z) {
                best = Some(best.map_or(y, |b: f32| b.max(y)));
            }
        }
        best
    }
}

fn xz_box(t: &[Vec3; 3], pad: f32) -> (Vec2, Vec2) {
    let lo = Vec2::new(t[0].x.min(t[1].x).min(t[2].x), t[0].z.min(t[1].z).min(t[2].z)) - Vec2::splat(pad);
    let hi = Vec2::new(t[0].x.max(t[1].x).max(t[2].x), t[0].z.max(t[1].z).max(t[2].z)) + Vec2::splat(pad);
    (lo, hi)
}

/// Высота треугольника над точкой (x, z), если точка в его проекции.
fn tri_y(t: &[Vec3; 3], x: f32, z: f32) -> Option<f32> {
    let (a, b, c) = (Vec2::new(t[0].x, t[0].z), Vec2::new(t[1].x, t[1].z), Vec2::new(t[2].x, t[2].z));
    let p = Vec2::new(x, z);
    let d = (b - a).perp_dot(c - a);
    if d.abs() < 1e-9 {
        return None;
    }
    let u = (p - a).perp_dot(c - a) / d;
    let v = (b - a).perp_dot(p - a) / d;
    if u < -1e-4 || v < -1e-4 || u + v > 1.0 + 1e-4 {
        return None;
    }
    Some(t[0].y + u * (t[1].y - t[0].y) + v * (t[2].y - t[0].y))
}

/// Расстояние от точки до треугольника.
fn point_tri(p: Vec3, t: &[Vec3; 3]) -> f32 {
    let (a, b, c) = (t[0], t[1], t[2]);
    let (ab, ac, ap) = (b - a, c - a, p - a);
    let (d1, d2) = (ab.dot(ap), ac.dot(ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return ap.length();
    }
    let bp = p - b;
    let (d3, d4) = (ab.dot(bp), ac.dot(bp));
    if d3 >= 0.0 && d4 <= d3 {
        return bp.length();
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let v = d1 / (d1 - d3);
        return (p - (a + ab * v)).length();
    }
    let cp = p - c;
    let (d5, d6) = (ab.dot(cp), ac.dot(cp));
    if d6 >= 0.0 && d5 <= d6 {
        return cp.length();
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let w = d2 / (d2 - d6);
        return (p - (a + ac * w)).length();
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        return (p - (b + (c - b) * w)).length();
    }
    let denom = 1.0 / (va + vb + vc);
    let (v, w) = (vb * denom, vc * denom);
    (p - (a + ab * v + ac * w)).length()
}

/// Пересекает ли отрезок треугольник.
fn seg_tri(p: Vec3, q: Vec3, t: &[Vec3; 3]) -> bool {
    let d = q - p;
    let (e1, e2) = (t[1] - t[0], t[2] - t[0]);
    let h = d.cross(e2);
    let a = e1.dot(h);
    if a.abs() < 1e-9 {
        return false;
    }
    let f = 1.0 / a;
    let s = p - t[0];
    let u = f * s.dot(h);
    if !(0.0..=1.0).contains(&u) {
        return false;
    }
    let qv = s.cross(e1);
    let v = f * d.dot(qv);
    if v < 0.0 || u + v > 1.0 {
        return false;
    }
    let k = f * e2.dot(qv);
    (0.0..=1.0).contains(&k)
}

fn overlap(a: (Vec3, Vec3), b: (Vec3, Vec3), pad: f32) -> bool {
    a.0.x <= b.1.x + pad && b.0.x <= a.1.x + pad && a.0.y <= b.1.y + pad && b.0.y <= a.1.y + pad && a.0.z <= b.1.z + pad && b.0.z <= a.1.z + pad
}

/// Касаются ли детали: вершина одной у грани другой или ребро одной пронзает грань другой.
fn touch(a: &Part, b: &Part) -> bool {
    let lo = a.min.max(b.min) - Vec3::splat(TOUCH);
    let hi = a.max.min(b.max) + Vec3::splat(TOUCH);
    let inside = |p: &Vec3| p.cmpge(lo).all() && p.cmple(hi).all();
    let near = |x: &Part, y: &Part| {
        let ys: Vec<&[Vec3; 3]> = y.tris.iter().filter(|t| overlap(tri_box(t), (lo, hi), TOUCH)).collect();
        if ys.is_empty() {
            return false;
        }
        for t in &x.tris {
            for p in t.iter().filter(|p| inside(p)) {
                if ys.iter().any(|u| point_tri(*p, u) < TOUCH) {
                    return true;
                }
            }
        }
        // Вершина внутри чужого тела (лямка в сумке, ножка в столешнице): лучи по трём осям,
        // нечётное число пересечений хотя бы по двум — внутри (у бруса без торцов вдоль его оси
        // луч ничего не пересекает).
        let (ylo, yhi) = (y.min, y.max);
        let mut checked = 0;
        for t in &x.tris {
            if y.tris.len() > 4000 {
                break;
            }
            for p in t.iter().filter(|p| p.cmpgt(ylo).all() && p.cmplt(yhi).all()) {
                checked += 1;
                if checked > 64 {
                    break;
                }
                let odd = [Vec3::X, Vec3::Y, Vec3::Z].iter().filter(|d| y.tris.iter().filter(|u| seg_tri(*p, *p + **d * 1000.0, u)).count() % 2 == 1).count();
                if odd >= 2 {
                    return true;
                }
            }
        }
        for t in x.tris.iter().filter(|t| overlap(tri_box(t), (lo, hi), 0.0)) {
            for (p, q) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                if ys.iter().any(|u| seg_tri(p, q, u)) {
                    return true;
                }
                // Касание серединой ребра (полоз под люлькой, брус на брусе крест-накрест):
                // вершины по обе стороны от чужой грани, а ребро лежит на ней.
                let n = ((p.distance(q) / 0.05).ceil() as usize).clamp(2, 16);
                for k in 1..n {
                    let m = p.lerp(q, k as f32 / n as f32);
                    if inside(&m) && ys.iter().any(|u| point_tri(m, u) < TOUCH) {
                        return true;
                    }
                }
            }
        }
        false
    };
    near(a, b) || near(b, a)
}

fn tri_box(t: &[Vec3; 3]) -> (Vec3, Vec3) {
    (t[0].min(t[1]).min(t[2]), t[0].max(t[1]).max(t[2]))
}

/// Проверить раскладку уровня.
/// Что рисованное проходит сквозь стоящего человека: для каждой точки ног — материал и середина
/// первого треугольника, который режет тело (стена, шкаф, лавка, бочка), или `None`.
/// Тело — столб радиуса `r` от колена до макушки; пол, ковры и низкие ступени под ногами не
/// считаются. Нужна проверке «жители не стоят внутри мебели и стен».
pub fn bodies_cut(layout: &Layout, feet: &[Vec3], r: f32) -> Vec<Option<(Mat, Vec3)>> {
    let mut tris: Vec<(Mat, [Vec3; 3])> = Vec::new();
    for (k, mb) in &layout.decor {
        if !is_ground(k.0) && !skip(k.0) {
            tris.extend(mb.triangles().map(|t| (k.0, t)));
        }
    }
    for b in layout.blocks.iter().chain(&layout.roofs) {
        let size = b.aabb.max - b.aabb.min;
        if skip(b.mat) || size.x > 300.0 || size.z > 300.0 {
            continue;
        }
        tris.extend(cuboid_tris(b.aabb.min, b.aabb.max).into_iter().map(|t| (b.mat, t)));
    }
    let mut grid: HashMap<(i32, i32), Vec<usize>> = HashMap::new();
    for (i, (_, t)) in tris.iter().enumerate() {
        let (lo, hi) = xz_box(t, r);
        for gx in (lo.x / CELL).floor() as i32..=(hi.x / CELL).floor() as i32 {
            for gz in (lo.y / CELL).floor() as i32..=(hi.y / CELL).floor() as i32 {
                grid.entry((gx, gz)).or_default().push(i);
            }
        }
    }
    let empty = Vec::new();
    feet.iter()
        .map(|&p| {
            let near = grid.get(&((p.x / CELL).floor() as i32, (p.z / CELL).floor() as i32)).unwrap_or(&empty);
            // Лучи от оси тела наружу на нескольких высотах и сама ось от колена до темени.
            let mut segs = vec![(p + Vec3::Y * 0.45, p + Vec3::Y * 1.65)];
            for h in [0.45, 0.8, 1.15, 1.5] {
                let c = p + Vec3::Y * h;
                for k in 0..8 {
                    let a = k as f32 * std::f32::consts::FRAC_PI_4;
                    segs.push((c, c + Vec3::new(a.cos(), 0.0, a.sin()) * r));
                }
            }
            near.iter().find_map(|&i| {
                let (m, t) = &tris[i];
                segs.iter().any(|(a, b)| seg_tri(*a, *b, t)).then(|| (*m, (t[0] + t[1] + t[2]) / 3.0))
            })
        })
        .collect()
}

/// Границы связной детали материала `mat`, к которой относится треугольник с серединой `at`
/// (для разбора: что именно режет тело). Ищет в радиусе 3 м.
#[cfg(test)]
pub fn part_box_at(layout: &Layout, mat: Mat, at: Vec3) -> Option<(Vec3, Vec3, usize)> {
    let mut parts = Vec::new();
    for (k, mb) in &layout.decor {
        if k.0 != mat {
            continue;
        }
        let mut near = MeshBuilder::default();
        for t in mb.triangles() {
            if t.iter().all(|p| p.distance(at) < 3.0) {
                near.tri(t[0], t[1], t[2], (t[1] - t[0]).cross(t[2] - t[0]));
            }
        }
        split(mat, &near, &mut parts);
    }
    parts.iter().find(|p| p.tris.iter().any(|t| ((t[0] + t[1] + t[2]) / 3.0).distance(at) < 1e-3)).map(|p| (p.min, p.max, p.tris.len()))
}

pub fn audit(layout: &Layout) -> Vec<Issue> {
    let started = std::time::Instant::now();
    let mut parts: Vec<Part> = Vec::new();
    let mut ground_tris: Vec<[Vec3; 3]> = Vec::new();
    // Земля для «земли сквозь настил» — без высоко поднятой обмазки (опорой она остаётся).
    let mut soil_tris: Vec<[Vec3; 3]> = Vec::new();
    let mut keys: Vec<_> = layout.decor.keys().copied().collect();
    keys.sort();
    for k in keys {
        let mb = &layout.decor[&k];
        if is_ground(k.0) {
            // Землёй (Earth) мажут и не землю: обмазка под кровлей избушки, конопатка в пазах
            // сруба. Высоко над рельефом это не земля — иначе верхние венцы под такой
            // кровлей считались «настилом, сквозь который проступает земля».
            for t in mb.triangles() {
                let c = (t[0] + t[1] + t[2]) / 3.0;
                if k.0 != Mat::Earth || c.y < super::ground_y(c.x, c.z) + EARTH_LIFT {
                    soil_tris.push(t);
                }
                ground_tris.push(t);
            }
        } else if !skip(k.0) {
            split(k.0, mb, &mut parts);
        }
    }
    let decor_parts = parts.len();
    for b in &layout.blocks {
        let size = b.aabb.max - b.aabb.min;
        if skip(b.mat) {
            continue;
        }
        // Плиты на весь мир (земля города) — это тоже земля: их верх.
        if size.x > 300.0 || size.z > 300.0 {
            let (lo, hi) = (b.aabb.min, b.aabb.max);
            let y = hi.y;
            for t in [[Vec3::new(lo.x, y, lo.z), Vec3::new(hi.x, y, lo.z), Vec3::new(hi.x, y, hi.z)], [Vec3::new(lo.x, y, lo.z), Vec3::new(hi.x, y, hi.z), Vec3::new(lo.x, y, hi.z)]] {
                ground_tris.push(t);
                soil_tris.push(t);
            }
            continue;
        }
        parts.push(Part { mat: b.mat, variant: b.variant, tris: cuboid_tris(b.aabb.min, b.aabb.max), min: b.aabb.min, max: b.aabb.max });
    }
    eprintln!("аудит: {} деталей декора, {} коробок, {} треугольников земли, {} растений", decor_parts, parts.len() - decor_parts, ground_tris.len(), layout.plants.len());
    let ground = Ground::new(ground_tris.iter().copied());
    let soil = Ground::new(soil_tris.into_iter());
    // Отладка: `MRPG_AUDIT_AT="x,y,z"` — что лежит рядом с точкой.
    if let Ok(v) = std::env::var("MRPG_AUDIT_AT") {
        for one in v.split(';') {
            let f: Vec<f32> = one.split(',').filter_map(|t| t.trim().parse().ok()).collect();
            let q = Vec3::new(f[0], f[1], f[2]);
            let r = f.get(3).copied().unwrap_or(0.8);
            eprintln!("== {q:?} ± {r}");
            for p in &parts {
                if overlap((p.min, p.max), (q - Vec3::splat(r), q + Vec3::splat(r)), 0.0) {
                    eprintln!("  {:?} v{} {:.3?} .. {:.3?} ({} тр.)", p.mat, p.variant, p.min, p.max, p.tris.len());
                }
            }
            eprintln!("  земля {:?}", ground.y(q.x, q.z));
        }
        std::process::exit(0);
    }
    let water = layout.water_y;
    let mut issues = Vec::new();

    // ---- Опора: от земли и воды по касаниям ----
    let mut grid: HashMap<(i32, i32), Vec<usize>> = HashMap::new();
    for (i, p) in parts.iter().enumerate() {
        let (x0, x1) = (((p.min.x - TOUCH) / CELL).floor() as i32, ((p.max.x + TOUCH) / CELL).floor() as i32);
        let (z0, z1) = (((p.min.z - TOUCH) / CELL).floor() as i32, ((p.max.z + TOUCH) / CELL).floor() as i32);
        // Огромные детали (стены города, полы на квартал) — в каждую клетку слишком дорого.
        if (x1 - x0 + 1) as i64 * (z1 - z0 + 1) as i64 > 40_000 {
            grid.entry((i32::MIN, i32::MIN)).or_default().push(i);
            continue;
        }
        for x in x0..=x1 {
            for z in z0..=z1 {
                grid.entry((x, z)).or_default().push(i);
            }
        }
    }
    let huge: Vec<usize> = grid.get(&(i32::MIN, i32::MIN)).cloned().unwrap_or_default();
    let grounded: Vec<bool> = parts
        .iter()
        .map(|p| {
            if water.is_some_and(|w| p.min.y <= w + 0.3) {
                return true;
            }
            p.tris.iter().flatten().any(|v| match ground.y(v.x, v.z) {
                Some(g) => v.y <= g + TOUCH,
                // Над дырой в рельефе (штольня, грот): считаем опорой то, что ниже окрестной земли.
                None => v.y <= super::ground_y(v.x, v.z) + TOUCH,
            })
        })
        .collect();
    eprintln!("аудит: опора на землю за {:.1} с", started.elapsed().as_secs_f32());
    // Цветы, грозди и плоды на кустах и деревьях (модели растений — не детали декора): что внутри
    // кроны, держится на ветках.
    let mut crowns: HashMap<(i32, i32), Vec<(Vec3, f32)>> = HashMap::new();
    for pl in &layout.plants {
        crowns.entry(((pl.pos.x / 8.0).floor() as i32, (pl.pos.z / 8.0).floor() as i32)).or_default().push((pl.pos, pl.height));
    }
    let in_crown = |p: &Part| {
        let c = (p.min + p.max) * 0.5;
        let (cx, cz) = ((c.x / 8.0).floor() as i32, (c.z / 8.0).floor() as i32);
        (-1..=1).any(|dx| {
            (-1..=1).any(|dz| {
                crowns.get(&(cx + dx, cz + dz)).is_some_and(|v| {
                    v.iter().any(|(pos, h)| {
                        let d = Vec2::new(c.x - pos.x, c.z - pos.z).length();
                        d <= 0.6 * h && c.y >= pos.y - 0.1 && c.y <= pos.y + 1.1 * h
                    })
                })
            })
        })
    };
    let grounded: Vec<bool> = grounded.into_iter().zip(&parts).map(|(g, p)| g || (p.tris.len() <= 400 && p.max.y - p.min.y < 1.0 && in_crown(p))).collect();

    // Поиск в ширину по касаниям, начиная с того, что стоит на земле.
    let n = parts.len();
    let mut supported = grounded.clone();
    let mut queue: Vec<usize> = (0..n).filter(|&i| supported[i]).collect();
    // Чтобы не считать касания у всех пар заранее: соседи детали ищутся, когда до неё дошла очередь,
    // и только среди ещё не опёртых.
    let neighbours = |i: usize, supported: &[bool]| -> Vec<usize> {
        let p = &parts[i];
        let mut cand: Vec<usize> = Vec::new();
        let (x0, x1) = (((p.min.x - TOUCH) / CELL).floor() as i32, ((p.max.x + TOUCH) / CELL).floor() as i32);
        let (z0, z1) = (((p.min.z - TOUCH) / CELL).floor() as i32, ((p.max.z + TOUCH) / CELL).floor() as i32);
        if (x1 - x0 + 1) as i64 * (z1 - z0 + 1) as i64 > 40_000 {
            cand = (0..parts.len()).collect();
        } else {
            for x in x0..=x1 {
                for z in z0..=z1 {
                    if let Some(v) = grid.get(&(x, z)) {
                        cand.extend(v.iter().copied());
                    }
                }
            }
            cand.extend(huge.iter().copied());
        }
        cand.sort_unstable();
        cand.dedup();
        cand.into_iter().filter(|&j| j != i && !supported[j] && overlap((p.min, p.max), (parts[j].min, parts[j].max), TOUCH) && touch(p, &parts[j])).collect()
    };
    while let Some(i) = queue.pop() {
        for j in neighbours(i, &supported) {
            if !supported[j] {
                supported[j] = true;
                queue.push(j);
            }
        }
    }
    eprintln!("аудит: опоры по касаниям за {:.1} с", started.elapsed().as_secs_f32());
    // Висящие — группами (касающиеся друг друга висят вместе).
    let floating: Vec<usize> = (0..n).filter(|&i| !supported[i]).collect();
    let mut group_of: HashMap<usize, usize> = HashMap::new();
    let mut groups: Vec<Vec<usize>> = Vec::new();
    for &i in &floating {
        if group_of.contains_key(&i) {
            continue;
        }
        let g = groups.len();
        let mut members = vec![i];
        group_of.insert(i, g);
        let mut k = 0;
        while k < members.len() {
            let a = members[k];
            for &j in &floating {
                if !group_of.contains_key(&j) && overlap((parts[a].min, parts[a].max), (parts[j].min, parts[j].max), TOUCH) && touch(&parts[a], &parts[j]) {
                    group_of.insert(j, g);
                    members.push(j);
                }
            }
            k += 1;
        }
        groups.push(members);
    }
    for g in &groups {
        let (mut min, mut max) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
        let mut mats: Vec<String> = Vec::new();
        for &i in g {
            min = min.min(parts[i].min);
            max = max.max(parts[i].max);
            let m = format!("{:?}", parts[i].mat);
            if !mats.contains(&m) {
                mats.push(m);
            }
        }
        let c = (min + max) * 0.5;
        // Что под ней: земля или ближайшая деталь.
        let below = ground.y(c.x, c.z).unwrap_or_else(|| super::ground_y(c.x, c.z));
        let gap = nearest_below(&parts, &grid, &huge, g, c, min.y).map_or(min.y - below, |y| (min.y - y).min(min.y - below));
        let clear = clearance(&parts, &grid, &huge, &ground, g, min, max);
        // Почти касается (щель в пару сантиметров) — глазу почти не видно, отдельным списком.
        let kind = if clear > 0.05 { "висит" } else { "почти касается" };
        issues.push(Issue {
            kind,
            mat: mats.join("+"),
            min,
            max,
            size: clear,
            note: format!("{} дет., {:.2}×{:.2}×{:.2} м, просвет до ближайшего {:.2} м, до опоры снизу {:.2} м", g.len(), max.x - min.x, max.y - min.y, max.z - min.z, clear, gap),
        });
    }
    eprintln!("аудит: {} висящих групп за {:.1} с", groups.len(), started.elapsed().as_secs_f32());

    // ---- Щель под вещью на склоне ----
    for (i, p) in parts.iter().enumerate() {
        if !grounded[i] || p.max.y - p.min.y > 6.0 || (p.max.x - p.min.x).max(p.max.z - p.min.z) > 20.0 {
            continue;
        }
        let mut worst = (0.0f32, Vec3::ZERO);
        let mut on_ground = false;
        for v in p.tris.iter().flatten().filter(|v| v.y < p.min.y + 0.02) {
            let Some(g) = ground.y(v.x, v.z) else { continue };
            let gap = v.y - g;
            if gap <= TOUCH {
                on_ground = true;
            }
            if gap > worst.0 {
                worst = (gap, *v);
            }
        }
        if !on_ground || worst.0 < 0.12 {
            continue;
        }
        // Под висящим углом может стоять что-то своё (подсыпка, ступень).
        let v = worst.1;
        let probe = Part { mat: p.mat, variant: 0, tris: vec![[v - Vec3::Y * worst.0, v - Vec3::new(0.01, 0.0, 0.0), v + Vec3::new(0.01, 0.0, 0.0)]], min: v - Vec3::new(0.01, worst.0, 0.01), max: v + Vec3::new(0.01, 0.0, 0.01) };
        let cell = ((v.x / CELL).floor() as i32, (v.z / CELL).floor() as i32);
        let held = grid.get(&cell).into_iter().flatten().chain(huge.iter()).any(|&j| j != i && overlap((probe.min, probe.max), (parts[j].min, parts[j].max), 0.0) && touch(&probe, &parts[j]));
        if held {
            continue;
        }
        issues.push(Issue {
            kind: "щель",
            mat: format!("{:?}", p.mat),
            min: p.min,
            max: p.max,
            size: worst.0,
            note: format!("стоит на склоне, угол в {:.2} м над землёй ({:.1}, {:.1}, {:.1})", worst.0, v.x, v.y, v.z),
        });
    }
    eprintln!("аудит: щели за {:.1} с", started.elapsed().as_secs_f32());

    // ---- Земля сквозь настил ----
    for p in &parts {
        let mut hits = 0usize;
        let mut worst = 0.0f32;
        let mut at = Vec3::ZERO;
        let mut area = 0.0f32;
        for t in &p.tris {
            let nrm = (t[1] - t[0]).cross(t[2] - t[0]);
            let a = nrm.length() * 0.5;
            if a < 1e-4 || nrm.normalize().y < 0.9 {
                continue;
            }
            // Только настил «на земле»: не выше полуметра над ней.
            let c = (t[0] + t[1] + t[2]) / 3.0;
            let Some(gc) = soil.y(c.x, c.z) else { continue };
            if c.y - gc > 0.5 || c.y - gc < -0.5 {
                continue;
            }
            area += a;
            let steps = ((a.sqrt() / 0.5).ceil() as usize).clamp(1, 24);
            for i in 0..=steps {
                for j in 0..=(steps - i) {
                    let (u, v) = (i as f32 / steps as f32, j as f32 / steps as f32);
                    let q = t[0] + (t[1] - t[0]) * u + (t[2] - t[0]) * v;
                    if let Some(g) = soil.y(q.x, q.z) {
                        let d = g - q.y;
                        if d > 0.004 {
                            hits += 1;
                            if d > worst {
                                worst = d;
                                at = q;
                            }
                        }
                    }
                }
            }
        }
        if hits >= 3 && area > 0.2 {
            issues.push(Issue {
                kind: "земля сквозь",
                mat: format!("{:?}", p.mat),
                min: at - Vec3::splat(0.5),
                max: at + Vec3::splat(0.5),
                size: worst,
                note: format!("рельеф выше настила до {:.0} см в {} точках (деталь {:.1}×{:.1} м)", worst * 100.0, hits, p.max.x - p.min.x, p.max.z - p.min.z),
            });
        }
    }
    eprintln!("аудит: настилы за {:.1} с", started.elapsed().as_secs_f32());

    // ---- Мерцание: грани разных деталей в одной плоскости ----
    // Ступень глубины как в `push_along_normals`: материал плюс вариант текстуры.
    let rank = |p: &Part| ((crate::graphics::depth_rank(p.mat) + crate::graphics::variant_push(p.variant)) * 1e6).round() as i32;
    let mut planes: HashMap<(i32, i32, i32, i32, i32), Vec<(usize, usize)>> = HashMap::new();
    for (i, p) in parts.iter().enumerate() {
        for (k, t) in p.tris.iter().enumerate() {
            let nrm = (t[1] - t[0]).cross(t[2] - t[0]);
            if nrm.length() < 1e-5 {
                continue;
            }
            let nrm = nrm.normalize();
            // Днища, стоящие на земле, снизу не видны никому.
            if nrm.y < -0.99 {
                let c = (t[0] + t[1] + t[2]) / 3.0;
                if c.y <= ground.y(c.x, c.z).unwrap_or_else(|| super::ground_y(c.x, c.z)) + 0.02 {
                    continue;
                }
            }
            let d = nrm.dot(t[0]);
            let q = |x: f32| (x * 50.0).round() as i32;
            planes.entry((rank(p), q(nrm.x), q(nrm.y), q(nrm.z), (d / 0.004).round() as i32)).or_default().push((i, k));
        }
    }
    let mut zf: HashMap<(usize, usize), (f32, Vec3)> = HashMap::new();
    for list in planes.values() {
        if list.len() < 2 || list.iter().all(|(i, _)| *i == list[0].0) {
            continue;
        }
        // Внутри плоскости — по клеткам.
        let mut cells: HashMap<(i32, i32, i32), Vec<(usize, usize)>> = HashMap::new();
        for &(i, k) in list {
            let c = (parts[i].tris[k][0] + parts[i].tris[k][1] + parts[i].tris[k][2]) / 3.0;
            cells.entry(((c.x / 2.0).floor() as i32, (c.y / 2.0).floor() as i32, (c.z / 2.0).floor() as i32)).or_default().push((i, k));
        }
        for (cell, here) in &cells {
            let mut near: Vec<(usize, usize)> = Vec::new();
            for dx in -1..=1 {
                for dy in -1..=1 {
                    for dz in -1..=1 {
                        if let Some(v) = cells.get(&(cell.0 + dx, cell.1 + dy, cell.2 + dz)) {
                            near.extend(v.iter().copied());
                        }
                    }
                }
            }
            for &(i, k) in here {
                for &(j, l) in &near {
                    // Один материал и вариант: текстура мировая, пикселы совпадают — не видно.
                    if j <= i || (parts[i].mat == parts[j].mat && parts[i].variant == parts[j].variant) {
                        continue;
                    }
                    let (a, b) = (&parts[i].tris[k], &parts[j].tris[l]);
                    let n1 = (a[1] - a[0]).cross(a[2] - a[0]).normalize();
                    let n2 = (b[1] - b[0]).cross(b[2] - b[0]).normalize();
                    // Глубины в 32 битах различают полмиллиметра на любом расстоянии в пределах карты.
                    if n1.dot(n2) < 0.999 || (n1.dot(a[0]) - n1.dot(b[0])).abs() > 0.0005 {
                        continue;
                    }
                    let ov = coplanar_overlap(a, b, n1);
                    if ov > 1e-4 {
                        let e = zf.entry((i, j)).or_insert((0.0, Vec3::ZERO));
                        e.0 += ov;
                        e.1 = (a[0] + a[1] + a[2]) / 3.0;
                    }
                }
            }
        }
    }
    for ((i, j), (area, at)) in zf {
        if area < 0.02 {
            continue;
        }
        issues.push(Issue {
            kind: "мерцание",
            mat: format!("{:?}+{:?}", parts[i].mat, parts[j].mat),
            min: at - Vec3::splat(0.5),
            max: at + Vec3::splat(0.5),
            size: area,
            note: format!("две детали гранями в одной плоскости, {:.2} м² (вокруг {:.1}, {:.1}, {:.1})", area, at.x, at.y, at.z),
        });
    }
    eprintln!("аудит: готово за {:.1} с, {} находок", started.elapsed().as_secs_f32(), issues.len());
    issues
}

/// Просвет: от вершин группы до ближайшей чужой детали или земли (не дальше 1 м).
fn clearance(parts: &[Part], grid: &HashMap<(i32, i32), Vec<usize>>, huge: &[usize], ground: &Ground, group: &[usize], min: Vec3, max: Vec3) -> f32 {
    let pad = 1.0;
    let (lo, hi) = (min - Vec3::splat(pad), max + Vec3::splat(pad));
    let mut others: Vec<usize> = Vec::new();
    for x in ((lo.x / CELL).floor() as i32)..=((hi.x / CELL).floor() as i32) {
        for z in ((lo.z / CELL).floor() as i32)..=((hi.z / CELL).floor() as i32) {
            if let Some(v) = grid.get(&(x, z)) {
                others.extend(v.iter().copied());
            }
        }
        if others.len() > 200_000 {
            break;
        }
    }
    others.extend(huge.iter().copied());
    others.sort_unstable();
    others.dedup();
    let tris: Vec<&[Vec3; 3]> = others
        .iter()
        .filter(|j| !group.contains(j) && overlap((parts[**j].min, parts[**j].max), (lo, hi), 0.0))
        .flat_map(|&j| parts[j].tris.iter())
        .filter(|t| overlap(tri_box(t), (lo, hi), 0.0))
        .collect();
    let verts: Vec<Vec3> = group.iter().flat_map(|&i| parts[i].tris.iter().flatten().copied()).collect();
    let stride = (verts.len() / 400).max(1);
    let mut best = pad;
    for v in verts.iter().step_by(stride) {
        if let Some(g) = ground.y(v.x, v.z) {
            best = best.min((v.y - g).max(0.0));
        }
        for t in &tris {
            best = best.min(point_tri(*v, t));
        }
    }
    best
}

/// Верх ближайшей детали прямо под группой.
fn nearest_below(parts: &[Part], grid: &HashMap<(i32, i32), Vec<usize>>, huge: &[usize], group: &[usize], c: Vec3, bottom: f32) -> Option<f32> {
    let cell = ((c.x / CELL).floor() as i32, (c.z / CELL).floor() as i32);
    let mut best: Option<f32> = None;
    for &j in grid.get(&cell).into_iter().flatten().chain(huge.iter()) {
        if group.contains(&j) {
            continue;
        }
        for t in &parts[j].tris {
            if let Some(y) = tri_y(t, c.x, c.z) {
                if y <= bottom + 0.01 {
                    best = Some(best.map_or(y, |b: f32| b.max(y)));
                }
            }
        }
    }
    best
}

/// Площадь пересечения двух треугольников в одной плоскости.
fn coplanar_overlap(a: &[Vec3; 3], b: &[Vec3; 3], n: Vec3) -> f32 {
    let u = n.any_orthonormal_vector();
    let v = n.cross(u);
    let flat = |t: &[Vec3; 3]| -> Vec<Vec2> {
        let mut p: Vec<Vec2> = t.iter().map(|p| Vec2::new(p.dot(u), p.dot(v))).collect();
        if (p[1] - p[0]).perp_dot(p[2] - p[0]) < 0.0 {
            p.swap(1, 2);
        }
        p
    };
    let mut poly = flat(a);
    let clip = flat(b);
    for e in 0..3 {
        let (c0, c1) = (clip[e], clip[(e + 1) % 3]);
        let side = |p: Vec2| (c1 - c0).perp_dot(p - c0);
        let mut out = Vec::new();
        for k in 0..poly.len() {
            let (p, q) = (poly[k], poly[(k + 1) % poly.len()]);
            let (sp, sq) = (side(p), side(q));
            if sp >= 0.0 {
                out.push(p);
            }
            if (sp >= 0.0) != (sq >= 0.0) {
                out.push(p + (q - p) * (sp / (sp - sq)));
            }
        }
        poly = out;
        if poly.len() < 3 {
            return 0.0;
        }
    }
    let mut area = 0.0;
    for k in 1..poly.len() - 1 {
        area += (poly[k] - poly[0]).perp_dot(poly[k + 1] - poly[0]);
    }
    area.abs() * 0.5
}

/// Склеить находки одного вида рядом друг с другом (в пределах `r` м).
pub fn cluster(issues: &[Issue], r: f32) -> Vec<Vec<usize>> {
    let mut out: Vec<Vec<usize>> = Vec::new();
    let mut centers: Vec<(&'static str, Vec3)> = Vec::new();
    for (i, it) in issues.iter().enumerate() {
        let c = it.center();
        match centers.iter().position(|(k, p)| *k == it.kind && p.distance(c) < r) {
            Some(g) => out[g].push(i),
            None => {
                centers.push((it.kind, c));
                out.push(vec![i]);
            }
        }
    }
    out
}

/// Где это на карте: ближайшее место из `places()`.
fn where_is(p: Vec3) -> String {
    let mut best = (f32::MAX, "");
    for pl in super::places() {
        let d = Vec2::new(pl.pos.x - p.x, pl.pos.z - p.z).length();
        if d < best.0 {
            best = (d, pl.name);
        }
    }
    format!("{} — {:.0} м", best.1, best.0)
}

/// Точка обхода: имя и камера (глаз, куда смотрит).
pub struct View {
    pub name: String,
    pub eye: Vec3,
    pub at: Vec3,
}

impl View {
    fn spec(&self) -> String {
        format!("{}:{:.1},{:.2},{:.1},{:.1},{:.2},{:.1}", self.name, self.eye.x, self.eye.y, self.eye.z, self.at.x, self.at.y, self.at.z)
    }
}

/// Обход всей карты для снимков: дороги и тропы через каждые `step` м, улицы и дворы города и
/// сёл сеткой, каждое место кругом, дикая земля редкой сеткой. Ракурсы чередуются: на уровне
/// глаз, низко у земли, сверху и сбоку, вниз под ноги — чтобы видеть вещи и снизу, и сверху.
pub fn survey(layout: &Layout, step: f32) -> Vec<(&'static str, Vec<View>)> {
    use crate::collision::Body;
    let level = super::colliders(layout);
    level.set_all_doors(true);
    let water = layout.water_y.unwrap_or(f32::MIN);
    // Где стоят ноги: земля или пол под точкой.
    let feet_at = |x: f32, z: f32| -> Option<Vec3> {
        let g = level.ground_height(x, z);
        if g < water + 0.2 {
            return None;
        }
        for lift in [0.05f32, 0.6, 1.2, 2.5] {
            let mut f = Vec3::new(x, g + lift, z);
            if !level.body_is_free(&Body::STANDING, f) {
                continue;
            }
            let mut grounded = false;
            for _ in 0..40 {
                grounded = level.move_body(&Body::STANDING, &mut f, Vec3::new(0.0, -0.15, 0.0), grounded).grounded;
                if grounded {
                    break;
                }
            }
            return Some(f);
        }
        None
    };
    let under_roof = |p: Vec3| layout.roofs.iter().any(|r| p.x > r.aabb.min.x && p.x < r.aabb.max.x && p.z > r.aabb.min.z && p.z < r.aabb.max.z && r.aabb.min.y > p.y + 1.0 && r.aabb.min.y < p.y + 12.0);
    let eye_free = |p: Vec3| !level.point_solid(p);
    let mut out: Vec<(&'static str, Vec<View>)> = Vec::new();

    // ---- Дороги и тропы ----
    let mut roads = Vec::new();
    let mut k = 0usize;
    for road in super::city::outside::roads().iter().chain(std::iter::once(&super::city::outside::fishing::trail())) {
        let mut acc = 0.0;
        for w in road.windows(2) {
            let (a, b) = (w[0], w[1]);
            let len = a.distance(b);
            if len < 0.01 {
                continue;
            }
            let dir = (b - a) / len;
            let side = Vec2::new(-dir.y, dir.x);
            let mut t = (step - acc).rem_euclid(step);
            while t < len {
                let p = a + dir * t;
                let Some(f) = feet_at(p.x, p.y) else {
                    t += step;
                    continue;
                };
                let fwd = Vec3::new(dir.x, 0.0, dir.y);
                let sd = Vec3::new(side.x, 0.0, side.y) * if k % 2 == 0 { 1.0 } else { -1.0 };
                let (eye, at) = match k % 5 {
                    // По дороге вперёд, на уровне глаз.
                    0 => (f + Vec3::Y * 1.7, f + fwd * 14.0 + Vec3::Y * 1.0),
                    // Низко над землёй — стыки настила и травы.
                    1 => (f + Vec3::Y * 0.45 - fwd * 1.0, f + fwd * 5.0),
                    // С обочины назад, чуть сверху.
                    2 => (f + sd * 6.0 + Vec3::Y * 3.5, f - fwd * 4.0),
                    // Сверху вниз.
                    3 => (f - fwd * 4.0 + Vec3::Y * 11.0, f + fwd * 4.0),
                    // По сторонам дороги (что стоит у обочины).
                    _ => (f + Vec3::Y * 1.7, f + sd * 12.0 + fwd * 4.0 + Vec3::Y * 0.5),
                };
                if eye_free(eye) {
                    roads.push(View { name: format!("road{k:04}"), eye, at });
                }
                k += 1;
                t += step;
            }
            acc = (acc + len).rem_euclid(step);
        }
    }
    out.push(("roads", roads));

    // ---- Места: кругом, сверху, изнутри ----
    let mut places = Vec::new();
    for pl in super::places() {
        let c = pl.pos;
        let r = pl.radius.clamp(6.0, 18.0);
        for (i, ang) in [0.4f32, 2.0, 3.6, 5.2].into_iter().enumerate() {
            let e = Vec2::new(c.x + ang.cos() * r, c.z + ang.sin() * r);
            let Some(f) = feet_at(e.x, e.y) else { continue };
            let lift = [1.7, 4.5, 0.6, 8.0][i];
            let eye = f + Vec3::Y * lift;
            if eye_free(eye) {
                places.push(View { name: format!("{}_{i}", pl.id), eye, at: c + Vec3::Y * 1.2 });
            }
        }
        let eye = c + Vec3::new(-r * 0.6, r * 1.6 + 10.0, -r * 0.6);
        places.push(View { name: format!("{}_top", pl.id), eye, at: c });
        // Изнутри: от хозяина места в четыре стороны.
        for (i, ang) in [0.0f32, 1.57, 3.14, 4.71].into_iter().enumerate() {
            let eye = c + Vec3::Y * 1.65;
            if eye_free(eye) {
                places.push(View { name: format!("{}_in{i}", pl.id), eye, at: eye + Vec3::new(ang.cos() * 6.0, -0.6, ang.sin() * 6.0) });
            }
        }
    }
    out.push(("places", places));

    // ---- Город, сёла, становища: сеткой по улицам, дворам и домам ----
    let mut town = Vec::new();
    let mut indoor = Vec::new();
    let mut k = 0usize;
    let settled = |x: f32, z: f32| {
        super::inside_city(x, z) || super::places().iter().any(|p| !super::inside_city(p.pos.x, p.pos.z) && Vec2::new(p.pos.x - x, p.pos.z - z).length() < p.radius.max(25.0) + 15.0)
    };
    let half = super::WORLD_HALF;
    let grid = step.min(10.0);
    let mut z = -half;
    while z < 1300.0 {
        let mut x = -half;
        while x < half {
            if settled(x, z) {
                if let Some(f) = feet_at(x, z) {
                    let yaw = (k as f32 * 2.399).rem_euclid(std::f32::consts::TAU);
                    let fwd = Vec3::new(yaw.cos(), 0.0, yaw.sin());
                    let inside = under_roof(f);
                    let (eye, at) = if inside {
                        // В доме: от стены к стене, то стоя, то пониже (видно ножки мебели и пол).
                        match k % 3 {
                            0 => (f + Vec3::Y * 1.65, f + fwd * 5.0 + Vec3::Y * 0.9),
                            1 => (f + Vec3::Y * 0.9, f + fwd * 4.0 + Vec3::Y * 0.4),
                            _ => (f + Vec3::Y * 1.65, f + fwd * 3.0 + Vec3::Y * 2.4),
                        }
                    } else {
                        match k % 4 {
                            0 => (f + Vec3::Y * 1.7, f + fwd * 15.0 + Vec3::Y * 1.5),
                            1 => (f + Vec3::Y * 0.5, f + fwd * 8.0 + Vec3::Y * 2.5),
                            2 => (f + Vec3::Y * 7.0, f + fwd * 9.0),
                            _ => (f + Vec3::Y * 1.7, f + fwd * 6.0 + Vec3::Y * 4.5),
                        }
                    };
                    if eye_free(eye) {
                        let v = View { name: format!("{}{k:04}", if inside { "room" } else { "town" }), eye, at };
                        if inside { indoor.push(v) } else { town.push(v) }
                    }
                    k += 1;
                }
            }
            x += grid;
        }
        z += grid;
    }
    out.push(("town", town));
    out.push(("indoor", indoor));

    // ---- Дикая земля и горы ----
    // Рядом с постройками, камнями и прочим декором — через 10 м; в лесу — через 35 м; пустые
    // склоны и степь — через 70 м.
    let mut built: std::collections::HashSet<(i32, i32)> = std::collections::HashSet::new();
    for ((mat, _), mb) in &layout.decor {
        if is_ground(*mat) || skip(*mat) {
            continue;
        }
        for t in mb.triangles() {
            let c = (t[0] + t[1] + t[2]) / 3.0;
            built.insert(((c.x / 10.0).floor() as i32, (c.z / 10.0).floor() as i32));
        }
    }
    for b in &layout.blocks {
        let c = (b.aabb.min + b.aabb.max) / 2.0;
        built.insert(((c.x / 10.0).floor() as i32, (c.z / 10.0).floor() as i32));
    }
    let mut trees: std::collections::HashSet<(i32, i32)> = std::collections::HashSet::new();
    for p in &layout.plants {
        trees.insert(((p.pos.x / 10.0).floor() as i32, (p.pos.z / 10.0).floor() as i32));
    }
    let near = |set: &std::collections::HashSet<(i32, i32)>, i: i32, j: i32| (-1..=1).any(|a| (-1..=1).any(|b| set.contains(&(i + a, j + b))));
    let mut wild = Vec::new();
    let mut k = 0usize;
    let (mut i, i1) = ((-half / 10.0) as i32, (half / 10.0) as i32);
    while i < i1 {
        let mut j = (-half / 10.0) as i32;
        while (j as f32) * 10.0 < super::mountains::WORLD_SOUTH {
            let (x, z) = (i as f32 * 10.0 + 5.0, j as f32 * 10.0 + 5.0);
            let want = if near(&built, i, j) {
                true
            } else if near(&trees, i, j) {
                i.rem_euclid(4) == 0 && j.rem_euclid(4) == 0
            } else {
                i.rem_euclid(7) == 0 && j.rem_euclid(7) == 0
            };
            if want && !settled(x, z) && super::city::outside::road_distance_at(Vec2::new(x, z)) > 6.0 {
                if let Some(f) = feet_at(x, z) {
                    let yaw = (k as f32 * 2.399).rem_euclid(std::f32::consts::TAU);
                    let fwd = Vec3::new(yaw.cos(), 0.0, yaw.sin());
                    let (eye, at) = match k % 4 {
                        0 => (f + Vec3::Y * 1.7, f + fwd * 25.0 + Vec3::Y * 1.0),
                        1 => (f + Vec3::Y * 1.7, f + fwd * 7.0),
                        2 => (f + Vec3::Y * 0.5, f + fwd * 10.0 + Vec3::Y * 2.0),
                        _ => (f + Vec3::Y * 14.0, f + fwd * 18.0),
                    };
                    if eye_free(eye) {
                        wild.push(View { name: format!("wild{k:05}"), eye, at });
                    }
                    k += 1;
                }
            }
            j += 1;
        }
        i += 1;
    }
    out.push(("wild", wild));
    out
}

/// Запустить проверку и записать отчёт в `dir`.
pub fn run(dir: &str) {
    super::keep_meshes();
    let layout = super::shared_full();
    let issues = audit(&layout);
    std::fs::create_dir_all(dir).expect("папка отчёта");
    let mut order: Vec<usize> = (0..issues.len()).collect();
    order.sort_by(|&a, &b| issues[a].kind.cmp(issues[b].kind).then(issues[b].size.total_cmp(&issues[a].size)));
    let sorted: Vec<Issue> = order.iter().map(|&i| issues[i].clone()).collect();
    let groups = cluster(&sorted, 4.0);
    let level = super::colliders(&*layout);
    level.set_all_doors(true);
    let mut txt = String::new();
    let mut json = String::from("[\n");
    let mut counts: HashMap<&str, (usize, usize)> = HashMap::new();
    for g in &groups {
        let e = counts.entry(sorted[g[0]].kind).or_default();
        e.0 += 1;
        e.1 += g.len();
    }
    let mut ck: Vec<_> = counts.into_iter().collect();
    ck.sort();
    for (k, (places, n)) in &ck {
        let _ = writeln!(txt, "{k}: {places} мест ({n} находок)");
    }
    let _ = writeln!(txt);
    let mut tours: HashMap<&str, Vec<String>> = HashMap::new();
    for (gi, g) in groups.iter().enumerate() {
        let first = &sorted[g[0]];
        let (mut min, mut max) = (first.min, first.max);
        for &i in g {
            min = min.min(sorted[i].min);
            max = max.max(sorted[i].max);
        }
        let c = (min + max) * 0.5;
        let worst = g.iter().map(|&i| sorted[i].size).fold(0.0f32, f32::max);
        let _ = writeln!(
            txt,
            "#{gi:04} {} [{}] в ({:.1}, {:.1}, {:.1}), {} — {} шт., худшее {:.2}: {}",
            first.kind,
            first.mat,
            c.x,
            c.y,
            c.z,
            where_is(c),
            g.len(),
            worst,
            first.note
        );
        let _ = writeln!(
            json,
            "  {{\"id\":{gi},\"kind\":\"{}\",\"mat\":\"{}\",\"x\":{:.2},\"y\":{:.2},\"z\":{:.2},\"sx\":{:.2},\"sy\":{:.2},\"sz\":{:.2},\"count\":{},\"worst\":{:.3},\"near\":\"{}\",\"note\":\"{}\",\"first\":[{:.2},{:.2},{:.2}]}},",
            first.kind,
            first.mat,
            c.x,
            c.y,
            c.z,
            max.x - min.x,
            max.y - min.y,
            max.z - min.z,
            g.len(),
            worst,
            where_is(c),
            first.note.replace('"', "'"),
            (first.min.x + first.max.x) * 0.5,
            (first.min.y + first.max.y) * 0.5,
            (first.min.z + first.max.z) * 0.5
        );
        // Камера: в 1,5–8 м от вещи, с открытой стороны (не за стеной), чуть выше, смотрит на неё.
        let r = ((max - min).length() * 0.9).clamp(1.6, 8.0);
        if let Some(eye) = viewpoint(&level, c, r, gi) {
            tours.entry(first.kind).or_default().push(format!("{}_{gi:04}:{:.2},{:.2},{:.2},{:.2},{:.2},{:.2}", kind_slug(first.kind), eye.x, eye.y, eye.z, c.x, c.y, c.z));
        }
    }
    json.push_str("  null\n]\n");
    std::fs::write(format!("{dir}/report.txt"), &txt).expect("report.txt");
    std::fs::write(format!("{dir}/issues.json"), json).expect("issues.json");
    for (k, v) in tours {
        std::fs::write(format!("{dir}/tour_{}.txt", kind_slug(k)), v.join(";\n")).expect("tour");
    }
    // Обход всей карты.
    let step: f32 = std::env::var("MRPG_SURVEY_STEP").ok().and_then(|v| v.parse().ok()).unwrap_or(8.0);
    for (name, views) in survey(&layout, step) {
        eprintln!("обход «{name}»: {} точек", views.len());
        std::fs::write(format!("{dir}/survey_{name}.txt"), views.iter().map(View::spec).collect::<Vec<_>>().join(";\n")).expect("survey");
    }
    println!("{txt}");
}

/// Откуда снять вещь: перебор сторон и высот, первая, где глаз не в стене и вещь видна.
fn viewpoint(level: &crate::collision::LevelColliders, c: Vec3, r: f32, seed: usize) -> Option<Vec3> {
    for (lift, rr) in [(0.35f32, 1.0f32), (0.1, 0.7), (0.6, 1.3), (-0.2, 0.6)] {
        for k in 0..8 {
            let yaw = (seed as f32 * 2.399 + k as f32 * std::f32::consts::FRAC_PI_4).rem_euclid(std::f32::consts::TAU);
            let d = r * rr;
            let mut eye = c + Vec3::new(yaw.cos() * d, lift * d.max(1.5), yaw.sin() * d);
            eye.y = eye.y.max(level.ground_height(eye.x, eye.z) + 0.5);
            let to = c + (eye - c).normalize() * 0.25;
            if !level.point_solid(eye) && !level.samples_hit_solid(eye, to, 24) {
                return Some(eye);
            }
        }
    }
    None
}

fn kind_slug(k: &str) -> &'static str {
    match k {
        "висит" => "float",
        "щель" => "gap",
        "почти касается" => "near",
        "земля сквозь" => "poke",
        _ => "zfight",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Пороги аудита для всей карты: число мест (скоплений в 4 м) по видам. Новые висящие
    /// вещи, мерцание или проступающая земля в чужом PR валят этот тест — отчёт с координатами:
    /// `medieval_rpg audit <папка>`. Пороги — чуть выше нынешних; исправили — опустите.
    #[test]
    fn whole_map_passes_audit() {
        const LIMITS: [(&str, usize); 5] = [("висит", 42), ("почти касается", 36), ("щель", 12), ("земля сквозь", 11), ("мерцание", 2)];
        let issues = std::thread::Builder::new()
            .stack_size(64 * 1024 * 1024)
            .spawn(|| {
                let layout = super::super::build_active();
                audit(&layout)
            })
            .unwrap()
            .join()
            .unwrap();
        let mut order: Vec<usize> = (0..issues.len()).collect();
        order.sort_by(|&a, &b| issues[a].kind.cmp(issues[b].kind).then(issues[b].size.total_cmp(&issues[a].size)));
        let sorted: Vec<Issue> = order.iter().map(|&i| issues[i].clone()).collect();
        let groups = cluster(&sorted, 4.0);
        let mut bad = Vec::new();
        for (kind, limit) in LIMITS {
            let here: Vec<&Vec<usize>> = groups.iter().filter(|g| sorted[g[0]].kind == kind).collect();
            if here.len() > limit {
                let first = &sorted[here[0][0]];
                bad.push(format!("{kind}: {} мест при пороге {limit} (например {:?} у {:.1?}: {})", here.len(), first.mat, (first.min + first.max) * 0.5, first.note));
            }
        }
        assert!(bad.is_empty(), "аудит карты:\n{}", bad.join("\n"));
    }

    #[test]
    fn overlap_of_coplanar_triangles() {
        let a = [Vec3::ZERO, Vec3::X, Vec3::Z];
        let b = [Vec3::ZERO, Vec3::X, Vec3::Z];
        assert!((coplanar_overlap(&a, &b, Vec3::Y) - 0.5).abs() < 1e-4);
        let c = [Vec3::new(2.0, 0.0, 0.0), Vec3::new(3.0, 0.0, 0.0), Vec3::new(2.0, 0.0, 1.0)];
        assert!(coplanar_overlap(&a, &c, Vec3::Y) < 1e-6);
    }

    #[test]
    fn touching_boxes_touch_and_far_ones_do_not() {
        let part = |min: Vec3, max: Vec3| Part { mat: Mat::Wood, variant: 0, tris: cuboid_tris(min, max), min, max };
        let a = part(Vec3::ZERO, Vec3::ONE);
        let b = part(Vec3::new(0.2, 1.0, 0.2), Vec3::new(0.8, 1.5, 0.8));
        let c = part(Vec3::new(0.2, 1.2, 0.2), Vec3::new(0.8, 1.5, 0.8));
        // Брус насквозь через коробку: ни одной вершины у граней, но рёбра пронзают их.
        let d = part(Vec3::new(-1.0, 0.4, 0.4), Vec3::new(2.0, 0.6, 0.6));
        assert!(touch(&a, &b));
        assert!(!touch(&a, &c));
        assert!(touch(&a, &d));
    }
}


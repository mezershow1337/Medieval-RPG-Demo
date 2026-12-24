//! Нормали упрощённой сетки. meshoptimizer оставляет у копии исходные вершины с исходными
//! нормалями, а между ними нормаль меняется по треугольнику линейно: где поверхность выгнута
//! иначе (плечо, складка, щека), свет на копии ложится не так, как на исходной сетке, — и это
//! заметно раньше, чем сдвиг самой поверхности. Поэтому нормали вершин копии подбираются заново:
//! такие, чтобы по всей поверхности они меньше всего отличались от исходных (наименьшие квадраты,
//! вес — площадь). С ними та же картинка получается из заметно меньшего числа треугольников.

use bevy::math::{IVec3, UVec3, Vec3};
use std::collections::HashMap;

/// Насколько подобранная нормаль держится за исходную (доля веса): вершинам, вокруг которых
/// мало точек исходной сетки, подбирать нормаль не по чему.
const KEEP: f32 = 0.05;
/// Не больше стольких ячеек у сетки поиска.
const CELLS: f32 = 200_000.0;
/// Шагов решения (хватает 10–15).
const STEPS: usize = 30;

/// Нормали вершин копии `idx` (номера вершин исходной сетки `full`); остальные — исходные. Точки
/// исходной сетки дальше `reach` м от копии к ней не относятся (схлопнувшаяся мелочь).
pub fn fit(pos: &[[f32; 3]], nrm: &[[f32; 3]], full: &[u32], idx: &[u32], reach: f32) -> Vec<[f32; 3]> {
    let mut out = nrm.to_vec();
    let p = |v: u32| Vec3::from(pos[v as usize]);
    let normal = |v: u32| Vec3::from(nrm[v as usize]).normalize_or_zero();
    // Неизвестная — одна на точку поверхности: по обе стороны шва развёртки вершины разные, а
    // нормаль общая. У ребра (край подошвы) в одной точке две нормали — и неизвестных две.
    const NONE: u32 = u32::MAX;
    let mut of = vec![NONE; pos.len()];
    let mut first: Vec<u32> = Vec::new();
    let mut same: HashMap<([u32; 3], [i32; 3]), u32> = HashMap::with_capacity(idx.len() / 2);
    for &v in idx {
        if of[v as usize] == NONE {
            let key = (pos[v as usize].map(f32::to_bits), nrm[v as usize].map(|x| (x * 20.0).round() as i32));
            of[v as usize] = *same.entry(key).or_insert_with(|| {
                first.push(v);
                first.len() as u32 - 1
            });
        }
    }
    if first.is_empty() {
        return out;
    }
    // Точки поверхности — вершины исходной сетки, вес — площадь вокруг.
    let mut weight = vec![0.0f32; pos.len()];
    for t in full.chunks_exact(3) {
        let [a, b, c] = [t[0], t[1], t[2]].map(p);
        let part = (b - a).cross(c - a).length() / 6.0;
        t.iter().for_each(|&v| weight[v as usize] += part);
    }
    // Сумма квадратов по точкам — по одной матрице 3×3 на треугольник копии (шесть чисел).
    let near = Near::new(pos, idx);
    let start: Vec<Vec3> = first.iter().map(|&v| normal(v)).collect();
    let (mut diag, mut rhs) = (vec![0.0f32; first.len()], vec![Vec3::ZERO; first.len()]);
    let mut mass = vec![0.0f32; first.len()];
    let mut cross = vec![Vec3::ZERO; idx.len() / 3];
    for v in (0..pos.len() as u32).filter(|&v| weight[v as usize] > 0.0) {
        let (a, n) = (weight[v as usize], normal(v));
        // Вершина осталась в копии — искать её место не нужно.
        if of[v as usize] != NONE {
            let u = of[v as usize] as usize;
            diag[u] += a;
            rhs[u] += a * n;
            mass[u] += a;
            continue;
        }
        let Some((t, b)) = near.find(p(v), n, reach) else { continue };
        for k in 0..3 {
            let u = of[idx[t * 3 + k] as usize] as usize;
            diag[u] += a * b[k] * b[k];
            rhs[u] += a * b[k] * n;
            mass[u] += a * b[k];
        }
        cross[t] += a * Vec3::new(b.x * b.y, b.y * b.z, b.z * b.x);
    }
    let mean = mass.iter().sum::<f32>() / first.len() as f32;
    for u in 0..first.len() {
        let keep = (KEEP * (mass[u] + 0.05 * mean)).max(1e-12);
        diag[u] += keep;
        rhs[u] += keep * start[u];
    }
    // Сопряжённые градиенты с диагональю.
    let ends: Vec<([usize; 3], Vec3)> = idx.chunks_exact(3).zip(&cross).filter(|(_, c)| **c != Vec3::ZERO).map(|(t, c)| ([t[0], t[1], t[2]].map(|v| of[v as usize] as usize), *c)).collect();
    let apply = |x: &[Vec3]| {
        let mut y: Vec<Vec3> = x.iter().zip(&diag).map(|(x, d)| *x * *d).collect();
        for ([a, b, c], m) in &ends {
            y[*a] += m.x * x[*b] + m.z * x[*c];
            y[*b] += m.x * x[*a] + m.y * x[*c];
            y[*c] += m.y * x[*b] + m.z * x[*a];
        }
        y
    };
    let dot = |a: &[Vec3], b: &[Vec3]| a.iter().zip(b).map(|(a, b)| a.dot(*b)).sum::<f32>();
    let mut x = start.clone();
    let mut r: Vec<Vec3> = rhs.iter().zip(apply(&x)).map(|(b, y)| *b - y).collect();
    let scaled = |r: &[Vec3]| -> Vec<Vec3> { r.iter().zip(&diag).map(|(r, d)| *r / *d).collect() };
    let mut z = scaled(&r);
    let mut dir = z.clone();
    let mut rz = dot(&r, &z);
    let enough = 1e-6 * rz.max(1e-20);
    for _ in 0..STEPS {
        let y = apply(&dir);
        let step = rz / dot(&dir, &y).max(1e-30);
        x.iter_mut().zip(&dir).for_each(|(x, d)| *x += step * *d);
        r.iter_mut().zip(&y).for_each(|(r, y)| *r -= step * *y);
        z = scaled(&r);
        let next = dot(&r, &z);
        if next < enough {
            break;
        }
        let k = next / rz;
        rz = next;
        dir.iter_mut().zip(&z).for_each(|(d, z)| *d = *z + k * *d);
    }
    for &v in idx {
        out[v as usize] = x[of[v as usize] as usize].normalize_or(normal(v)).to_array();
    }
    out
}

/// Поиск ближайшего треугольника: ячейки пространства со списками треугольников.
struct Near {
    tri: Vec<[Vec3; 3]>,
    /// Нормали треугольников.
    face: Vec<Vec3>,
    low: Vec3,
    cell: f32,
    size: UVec3,
    /// Ячейка → где в `list` начинаются её треугольники (следующая — где кончаются).
    from: Vec<u32>,
    list: Vec<u32>,
}

impl Near {
    fn new(pos: &[[f32; 3]], idx: &[u32]) -> Self {
        let tri: Vec<[Vec3; 3]> = idx.chunks_exact(3).map(|t| [t[0], t[1], t[2]].map(|v| Vec3::from(pos[v as usize]))).collect();
        let face: Vec<Vec3> = tri.iter().map(|[a, b, c]| (*b - *a).cross(*c - *a).normalize_or_zero()).collect();
        let (mut low, mut high, mut edge) = (Vec3::INFINITY, Vec3::NEG_INFINITY, 0.0);
        for [a, b, c] in &tri {
            low = low.min(*a).min(*b).min(*c);
            high = high.max(*a).max(*b).max(*c);
            edge += a.distance(*b) + b.distance(*c) + c.distance(*a);
        }
        // Ячейка — со среднее ребро, но всего их не больше [`CELLS`].
        let room = (high - low).max(Vec3::splat(1e-3));
        let mut cell = (edge / (3 * tri.len().max(1)) as f32).max(1e-3);
        while ((room / cell).floor() + 1.0).element_product() > CELLS {
            cell *= 1.2;
        }
        let size = (room / cell).floor().as_uvec3() + 1;
        let mut near = Near { tri, face, low, cell, size, from: vec![0; size.element_product() as usize + 1], list: Vec::new() };
        // Сначала — сколько треугольников в каждой ячейке, потом — сами списки.
        for pass in 0..2 {
            for i in 0..near.tri.len() {
                let [a, b, c] = near.tri[i];
                let (lo, hi) = (near.cell_of(a.min(b).min(c)), near.cell_of(a.max(b).max(c)));
                for z in lo.z..=hi.z {
                    for y in lo.y..=hi.y {
                        for x in lo.x..=hi.x {
                            let at = near.index(IVec3::new(x, y, z));
                            if pass == 0 {
                                near.from[at + 1] += 1;
                            } else {
                                near.list[near.from[at] as usize] = i as u32;
                                near.from[at] += 1;
                            }
                        }
                    }
                }
            }
            if pass == 0 {
                for i in 1..near.from.len() {
                    near.from[i] += near.from[i - 1];
                }
                near.list = vec![0; near.from[near.from.len() - 1] as usize];
            } else {
                // Начала сдвинулись к концам своих списков — вернуть.
                for i in (1..near.from.len()).rev() {
                    near.from[i] = near.from[i - 1];
                }
                near.from[0] = 0;
            }
        }
        near
    }

    fn cell_of(&self, p: Vec3) -> IVec3 {
        ((p - self.low) / self.cell).floor().as_ivec3().clamp(IVec3::ZERO, self.size.as_ivec3() - 1)
    }

    fn index(&self, c: IVec3) -> usize {
        ((c.z as u32 * self.size.y + c.y as u32) * self.size.x + c.x as u32) as usize
    }

    /// Ближайшая к `p` точка поверхности с нормалью в сторону `n`, не дальше `reach`: треугольник
    /// и доли его вершин.
    fn find(&self, p: Vec3, n: Vec3, reach: f32) -> Option<(usize, Vec3)> {
        let c = self.cell_of(p);
        let last = self.size.as_ivec3() - 1;
        // От точки до стенок её ячейки: ближе, чем столько и ещё `r` ячеек, за `r`-й оболочкой ничего нет.
        let inside = (p - self.low) / self.cell - c.as_vec3();
        let wall = inside.min(1.0 - inside).min_element().max(0.0);
        let mut best = (reach, None);
        for r in 0i32.. {
            let (lo, hi) = ((c - r).max(IVec3::ZERO), (c + r).min(last));
            for z in lo.z..=hi.z {
                for y in lo.y..=hi.y {
                    // Только оболочка куба: внутри уже смотрели.
                    let shell = (z - c.z).abs() == r || (y - c.y).abs() == r;
                    let mut x = if shell { lo.x } else { c.x - r };
                    while x <= hi.x {
                        if x >= 0 {
                            let at = self.index(IVec3::new(x, y, z));
                            for &i in &self.list[self.from[at] as usize..self.from[at + 1] as usize] {
                                let (t, face) = (&self.tri[i as usize], self.face[i as usize]);
                                // До плоскости треугольника не ближе — до него самого тем более.
                                if face.dot(n) <= 0.0 || face.dot(p - t[0]).abs() >= best.0 {
                                    continue;
                                }
                                let b = closest(p, t);
                                let d = p.distance(t[0] * b.x + t[1] * b.y + t[2] * b.z);
                                if d < best.0 {
                                    best = (d, Some((i as usize, b)));
                                }
                            }
                        }
                        x += if shell { 1 } else { (2 * r).max(1) };
                    }
                }
            }
            if best.0 <= (r as f32 + wall) * self.cell {
                break;
            }
        }
        best.1
    }
}

/// Ближайшая к `p` точка треугольника — доли его вершин.
fn closest(p: Vec3, [a, b, c]: &[Vec3; 3]) -> Vec3 {
    let (ab, ac, ap) = (*b - *a, *c - *a, p - *a);
    let (d1, d2) = (ab.dot(ap), ac.dot(ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return Vec3::X;
    }
    let bp = p - *b;
    let (d3, d4) = (ab.dot(bp), ac.dot(bp));
    if d3 >= 0.0 && d4 <= d3 {
        return Vec3::Y;
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let v = d1 / (d1 - d3);
        return Vec3::new(1.0 - v, v, 0.0);
    }
    let cp = p - *c;
    let (d5, d6) = (ab.dot(cp), ac.dot(cp));
    if d6 >= 0.0 && d5 <= d6 {
        return Vec3::Z;
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let w = d2 / (d2 - d6);
        return Vec3::new(1.0 - w, 0.0, w);
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && d4 - d3 >= 0.0 && d5 - d6 >= 0.0 {
        let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        return Vec3::new(0.0, 1.0 - w, w);
    }
    let k = 1.0 / (va + vb + vc);
    let (v, w) = (vb * k, vc * k);
    Vec3::new(1.0 - v - w, v, w)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Волнистая полоса `n` × `n`: точки, нормали, треугольники.
    fn waves(n: u32) -> (Vec<[f32; 3]>, Vec<[f32; 3]>, Vec<u32>) {
        let (mut pos, mut nrm, mut idx) = (vec![], vec![], vec![]);
        for i in 0..=n {
            for j in 0..=n {
                let (x, y) = (i as f32 / n as f32, j as f32 / n as f32);
                pos.push([x, y, 0.02 * (9.0 * x).sin()]);
                nrm.push(Vec3::new(-0.18 * (9.0 * x).cos(), 0.0, 1.0).normalize().to_array());
                if i < n && j < n {
                    let a = i * (n + 1) + j;
                    idx.extend([a, a + n + 1, a + 1, a + 1, a + n + 1, a + n + 2]);
                }
            }
        }
        (pos, nrm, idx)
    }

    /// Сетка через `k` вершин исходной.
    fn coarse(n: u32, k: u32) -> Vec<u32> {
        let at = |i: u32, j: u32| i * k * (n + 1) + j * k;
        (0..n / k).flat_map(|i| (0..n / k).flat_map(move |j| [at(i, j), at(i + 1, j), at(i, j + 1), at(i, j + 1), at(i + 1, j), at(i + 1, j + 1)])).collect()
    }

    /// Среднее отличие нормалей копии от исходных по её поверхности.
    fn off(pos: &[[f32; 3]], nrm: &[[f32; 3]], idx: &[u32], own: &[[f32; 3]]) -> f32 {
        let near = Near::new(pos, idx);
        let sum: f32 = (0..pos.len())
            .map(|v| {
                let n = Vec3::from(nrm[v]);
                let (t, b) = near.find(Vec3::from(pos[v]), n, 0.1).unwrap();
                let at: Vec3 = (0..3).map(|k| b[k] * Vec3::from(own[idx[t * 3 + k] as usize])).sum();
                at.normalize().distance_squared(n)
            })
            .sum();
        (sum / pos.len() as f32).sqrt()
    }

    #[test]
    fn fitted_normals_follow_the_original_surface() {
        let (pos, nrm, full) = waves(48);
        for (k, gain) in [(8, 1.5), (12, 1.25)] {
            let idx = coarse(48, k);
            let own = fit(&pos, &nrm, &full, &idx, 0.05);
            let (before, after) = (off(&pos, &nrm, &idx, &nrm), off(&pos, &nrm, &idx, &own));
            println!("через {k}: отличие {before:.4} → {after:.4}");
            assert!(after * gain < before, "через {k}: отличие {before} → {after}");
            assert!(own.iter().all(|n| (Vec3::from(*n).length() - 1.0).abs() < 1e-4));
        }
        // Та же сетка — те же нормали.
        let own = fit(&pos, &nrm, &full, &full, 0.05);
        assert!(own.iter().zip(&nrm).all(|(a, b)| Vec3::from(*a).distance(Vec3::from(*b)) < 1e-3));
    }

    /// Поиск по ячейкам находит то же, что перебор.
    #[test]
    fn nearest_triangle_matches_brute_force() {
        let (pos, nrm, _) = waves(48);
        let idx = coarse(48, 6);
        let near = Near::new(&pos, &idx);
        for v in (0..pos.len()).step_by(7) {
            for lift in [0.0, 0.004, -0.03] {
                let n = Vec3::from(nrm[v]);
                let p = Vec3::from(pos[v]) + n * lift;
                let to = |i: usize, b: Vec3| p.distance(near.tri[i][0] * b.x + near.tri[i][1] * b.y + near.tri[i][2] * b.z);
                let best = (0..near.tri.len()).filter(|&i| near.face[i].dot(n) > 0.0).map(|i| to(i, closest(p, &near.tri[i]))).fold(f32::INFINITY, f32::min);
                match near.find(p, n, 0.02) {
                    Some((i, b)) => assert!((to(i, b) - best).abs() < 1e-6),
                    None => assert!(best >= 0.02),
                }
            }
        }
    }
}

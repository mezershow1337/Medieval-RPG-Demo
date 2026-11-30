//! Поиск мерцающих граней («z-fighting»): две грани в одной плоскости, которые выглядят
//! по-разному (другой материал, другой вариант текстуры, другая нормаль или развёртка), спорят
//! за пиксель и рябят при движении камеры. Уровень собран из тысяч коробок и лент, поэтому
//! такие места появляются сами собой — этот проход находит их по всей карте.
//!
//! `cargo test --release zfight -- --ignored --nocapture` — отчёт: какие пары материалов и где.
//! Обычный тест [`no_flickering_faces`] держит число таких мест на нуле.

use super::geom::MeshBuilder;
use super::*;
use std::collections::HashMap;

/// Грани ближе этого по нормали считаются лежащими в одной плоскости (м). Сдвиг материалов
/// по рангу (`graphics::depth_rank`) — 1,2 мм на ступень, варианты — по 0,13 мм (`VARIANT_STEP`).
const SAME_PLANE: f32 = 0.0001;
/// Меньше этой площади перекрытие не видно (м²).
const MIN_AREA: f32 = 0.002;

#[derive(Clone, Copy)]
struct Tri {
    p: [Vec3; 3],
    n: [Vec3; 3],
    uv: [Vec2; 3],
    mat: Mat,
    variant: u8,
}

/// Материалы, у которых рисунок идёт по развёртке, а не по миру: у них спорят и одинаковые
/// грани с разной развёрткой.
fn uv_shaded(m: Mat) -> bool {
    matches!(m, Mat::Tile | Mat::Thatch | Mat::Timber)
}

/// Все треугольники уровня так, как их рисует `spawn_level` (со сдвигом по рангу материала).
fn level_tris(layout: &Layout) -> Vec<Tri> {
    let mut decor: HashMap<(Mat, Chunk), MeshBuilder> = HashMap::new();
    for block in &layout.blocks {
        let m = decor.entry((block.mat, (0, 0))).or_default();
        m.mark(block.variant);
        m.cuboid(block.aabb.min, block.aabb.max);
    }
    for ((mat, _), mb) in &layout.decor {
        let m = decor.entry((*mat, (0, 0))).or_default();
        m.mark(0);
        m.append(mb.clone());
    }
    if let Some(ground) = &layout.ground {
        let mut t = HashMap::new();
        terrain::terrain_meshes(ground, &mut t);
        for ((mat, _), mb) in t {
            let m = decor.entry((mat, (0, 0))).or_default();
            m.mark(0);
            m.append(mb);
        }
    }
    let mut out = Vec::new();
    for ((mat, _), mb) in &decor {
        let push = crate::graphics::depth_rank(*mat);
        for (p, n, uv, variant) in mb.triangles_full() {
            let push = push + variant as f32 * crate::graphics::VARIANT_STEP;
            let p = [0, 1, 2].map(|k| p[k] + n[k] * push);
            if (p[1] - p[0]).cross(p[2] - p[0]).length() * 0.5 < MIN_AREA {
                continue;
            }
            out.push(Tri { p, n, uv, mat: *mat, variant });
        }
    }
    out
}

/// Площадь пересечения двух выпуклых многоугольников на плоскости (обход против часовой).
fn clip_area(a: &[Vec2], b: &[Vec2]) -> (f32, Vec2) {
    let mut poly: Vec<Vec2> = a.to_vec();
    for i in 0..b.len() {
        let (e0, e1) = (b[i], b[(i + 1) % b.len()]);
        let inside = |p: Vec2| (e1 - e0).perp_dot(p - e0) > 1e-6;
        let mut next = Vec::with_capacity(poly.len() + 2);
        for j in 0..poly.len() {
            let (p, q) = (poly[j], poly[(j + 1) % poly.len()]);
            let (ip, iq) = (inside(p), inside(q));
            if ip {
                next.push(p);
            }
            if ip != iq {
                // Точка на ребре p→q, где оно пересекает прямую e0→e1.
                let sp = (e1 - e0).perp_dot(p - e0);
                let sq = (e1 - e0).perp_dot(q - e0);
                let t = sp / (sp - sq);
                next.push(p + (q - p) * t);
            }
        }
        poly = next;
        if poly.len() < 3 {
            return (0.0, Vec2::ZERO);
        }
    }
    let mut area = 0.0;
    let mut c = Vec2::ZERO;
    for i in 0..poly.len() {
        let (p, q) = (poly[i], poly[(i + 1) % poly.len()]);
        let cr = p.perp_dot(q);
        area += cr;
        c += (p + q) * cr;
    }
    if area.abs() < 1e-9 {
        return (0.0, Vec2::ZERO);
    }
    (area * 0.5, c / (3.0 * area))
}

/// Барицентрические координаты точки `p` в треугольнике `t` (на плоскости).
fn bary(t: &[Vec2; 3], p: Vec2) -> Vec3 {
    let d = (t[1] - t[0]).perp_dot(t[2] - t[0]);
    let l1 = (p - t[0]).perp_dot(t[2] - t[0]) / d;
    let l2 = (t[1] - t[0]).perp_dot(p - t[0]) / d;
    Vec3::new(1.0 - l1 - l2, l1, l2)
}

/// Одно найденное место: какие грани спорят, площадь и где.
#[derive(Clone, Debug)]
pub(crate) struct Fight {
    pub a: (Mat, u8),
    pub b: (Mat, u8),
    pub why: &'static str,
    pub area: f32,
    pub at: Vec3,
}

pub(crate) fn find_fights(layout: &Layout) -> Vec<Fight> {
    let tris = level_tris(layout);
    let solid = super::colliders(layout);
    // Группы по нормали грани, внутри — по расстоянию плоскости от начала координат.
    let q = |v: f32| (v * 400.0).round() as i32;
    let mut planes: Vec<(i32, i32, i32, f32, u32)> = tris
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let n = (t.p[1] - t.p[0]).cross(t.p[2] - t.p[0]).normalize();
            (q(n.x), q(n.y), q(n.z), n.dot(t.p[0]), i as u32)
        })
        .collect();
    planes.sort_by(|a, b| (a.0, a.1, a.2).cmp(&(b.0, b.1, b.2)).then(a.3.total_cmp(&b.3)));
    let mut fights = Vec::new();
    let mut s = 0;
    while s < planes.len() {
        // Серия граней одной нормали, лежащих в одной плоскости (с допуском).
        let mut e = s + 1;
        while e < planes.len() && (planes[e].0, planes[e].1, planes[e].2) == (planes[s].0, planes[s].1, planes[s].2) && planes[e].3 - planes[e - 1].3 < SAME_PLANE {
            e += 1;
        }
        if e - s > 1 {
            check_run(&tris, &planes[s..e], &solid, &mut fights);
        }
        s = e;
    }
    fights
}

fn check_run(tris: &[Tri], run: &[(i32, i32, i32, f32, u32)], solid: &crate::collision::LevelColliders, fights: &mut Vec<Fight>) {
    let plane_d: HashMap<u32, f32> = run.iter().map(|r| (r.4, r.3)).collect();
    let t0 = &tris[run[0].4 as usize];
    let n = (t0.p[1] - t0.p[0]).cross(t0.p[2] - t0.p[0]).normalize();
    let u = n.any_orthonormal_vector();
    let v = n.cross(u);
    let flat = |p: Vec3| Vec2::new(p.dot(u), p.dot(v));
    // Сетка 2 м в плоскости: сравниваем только соседей.
    const CELL: f32 = 2.0;
    let mut grid: HashMap<(i32, i32), Vec<u32>> = HashMap::new();
    let mut big: Vec<u32> = Vec::new();
    let mut flat_tris: HashMap<u32, [Vec2; 3]> = HashMap::new();
    for r in run {
        let t = &tris[r.4 as usize];
        let mut f = t.p.map(flat);
        if (f[1] - f[0]).perp_dot(f[2] - f[0]) < 0.0 {
            f.swap(1, 2);
        }
        flat_tris.insert(r.4, f);
        let lo = f[0].min(f[1]).min(f[2]);
        let hi = f[0].max(f[1]).max(f[2]);
        let (x0, y0, x1, y1) = ((lo.x / CELL).floor() as i32, (lo.y / CELL).floor() as i32, (hi.x / CELL).floor() as i32, (hi.y / CELL).floor() as i32);
        if (x1 - x0 + 1) as i64 * (y1 - y0 + 1) as i64 > 4096 {
            big.push(r.4);
            continue;
        }
        for x in x0..=x1 {
            for y in y0..=y1 {
                grid.entry((x, y)).or_default().push(r.4);
            }
        }
    }
    let mut seen: std::collections::HashSet<(u32, u32)> = std::collections::HashSet::new();
    let mut test = |i: u32, j: u32, fights: &mut Vec<Fight>| {
        let (i, j) = (i.min(j), i.max(j));
        if i == j || !seen.insert((i, j)) || (plane_d[&i] - plane_d[&j]).abs() >= SAME_PLANE {
            return;
        }
        let (a, b) = (&tris[i as usize], &tris[j as usize]);
        let (fa, fb) = (&flat_tris[&i], &flat_tris[&j]);
        let (area, c) = clip_area(fa, fb);
        if area < MIN_AREA {
            return;
        }
        let (ba, bb) = (bary(fa, c), bary(fb, c));
        let at = a.p[0] * ba.x + a.p[1] * ba.y + a.p[2] * ba.z;
        // Спрятанное не мерцает: грань под землёй или вплотную к другой коробке (внутри кладки).
        let out = at + n * 0.03;
        if out.y < terrain::mesh_y(out.x, out.z) - 0.02 || solid.point_solid(out) {
            return;
        }
        let na = (a.n[0] * ba.x + a.n[1] * ba.y + a.n[2] * ba.z).normalize_or_zero();
        let nb = (b.n[0] * bb.x + b.n[1] * bb.y + b.n[2] * bb.z).normalize_or_zero();
        let why = if a.mat != b.mat {
            "материал"
        } else if a.variant != b.variant {
            "вариант"
        } else if na.dot(nb) < 0.995 {
            "нормаль"
        } else if uv_shaded(a.mat) && (a.uv[0] * ba.x + a.uv[1] * ba.y + a.uv[2] * ba.z).distance(b.uv[0] * bb.x + b.uv[1] * bb.y + b.uv[2] * bb.z) > 0.03 {
            "развёртка"
        } else {
            return;
        };
        if std::env::var("MRPG_ZF_DUMP").is_ok_and(|v| { let v: Vec<f32> = v.split(',').filter_map(|t| t.parse().ok()).collect(); Vec2::new(at.x - v[0], at.z - v[1]).length() < v[2] }) {
            println!("    {why}: {:?} n{:?} | {:?} n{:?}", a.p, a.n, b.p, b.n);
        }
        fights.push(Fight { a: (a.mat, a.variant), b: (b.mat, b.variant), why, area, at });
    };
    for cell in grid.values() {
        for x in 0..cell.len() {
            for y in x + 1..cell.len() {
                test(cell[x], cell[y], fights);
            }
        }
    }
    for &b in &big {
        for r in run {
            test(b, r.4, fights);
        }
    }
}

/// Плоское на земле (дорожка, пятно золы, грядка, пол навеса), которое местами уходит под
/// рельеф: там земля проступает сквозь него клиньями, а у самой кромки они спорят за пиксель.
pub(crate) fn find_sunken(layout: &Layout) -> Vec<Fight> {
    let tris = level_tris(layout);
    let mut out = Vec::new();
    for t in &tris {
        // Растения и вода в земле — как и должно быть (корни, стебли, берег пруда).
        let plant = matches!(t.mat, Mat::HerbGreen | Mat::HerbSilver | Mat::PetalYellow | Mat::PetalPurple | Mat::PetalWhite | Mat::PetalRed | Mat::PetalPink | Mat::Leaves | Mat::Conifer | Mat::Grass | Mat::Water);
        if plant || t.mat == Mat::Terrain || super::inside_city(t.p[0].x, t.p[0].z) {
            continue;
        }
        let nf = (t.p[1] - t.p[0]).cross(t.p[2] - t.p[0]).normalize();
        if nf.y < 0.6 {
            continue;
        }
        let gap = |p: Vec3| p.y - terrain::mesh_y(p.x, p.z);
        if t.p.iter().any(|&p| gap(p).abs() > 0.3) {
            continue;
        }
        // Точки по треугольнику через ~0,5 м.
        let span = t.p[0].distance(t.p[1]).max(t.p[1].distance(t.p[2])).max(t.p[2].distance(t.p[0]));
        let k = (span / 0.5).ceil().clamp(1.0, 40.0) as usize;
        let (mut below, mut all) = (0, 0);
        let mut at = Vec3::ZERO;
        for i in 0..=k {
            for j in 0..=k - i {
                let (u, v) = (i as f32 / k as f32, j as f32 / k as f32);
                let p = t.p[0] + (t.p[1] - t.p[0]) * u + (t.p[2] - t.p[0]) * v;
                all += 1;
                if gap(p) < -0.003 {
                    below += 1;
                    at = p;
                }
            }
        }
        // Целиком под землёй — не видно; частью — видно клинья земли.
        if below > 0 && below < all {
            let area = (t.p[1] - t.p[0]).cross(t.p[2] - t.p[0]).length() * 0.5 * below as f32 / all as f32;
            out.push(Fight { a: (t.mat, t.variant), b: (Mat::Terrain, 0), why: "уходит под землю", area, at });
        }
    }
    out
}

/// Сводка: по парам и по местам (клетки 24 м).
pub(crate) fn report(fights: &[Fight]) -> String {
    use std::fmt::Write;
    let mut s = String::new();
    let total: f32 = fights.iter().map(|f| f.area).sum();
    let _ = writeln!(s, "мерцающих перекрытий: {}, площадь {:.1} м²", fights.len(), total);
    let mut pairs: HashMap<String, (usize, f32, Vec3)> = HashMap::new();
    for f in fights {
        let k = format!("{:?}/{} × {:?}/{} ({})", f.a.0, f.a.1, f.b.0, f.b.1, f.why);
        let e = pairs.entry(k).or_insert((0, 0.0, f.at));
        e.0 += 1;
        e.1 += f.area;
    }
    let mut pairs: Vec<_> = pairs.into_iter().collect();
    pairs.sort_by(|a, b| b.1.1.total_cmp(&a.1.1));
    for (k, (n, a, at)) in pairs.iter().take(60) {
        let _ = writeln!(s, "  {k}: {n} шт, {a:.2} м², например {:.1},{:.1},{:.1}", at.x, at.y, at.z);
    }
    let mut cells: HashMap<(i32, i32), (f32, Vec3, String)> = HashMap::new();
    for f in fights {
        let k = ((f.at.x / 24.0).floor() as i32, (f.at.z / 24.0).floor() as i32);
        let e = cells.entry(k).or_insert((0.0, f.at, format!("{:?}×{:?} {}", f.a.0, f.b.0, f.why)));
        e.0 += f.area;
    }
    let mut cells: Vec<_> = cells.into_iter().collect();
    cells.sort_by(|a, b| b.1.0.total_cmp(&a.1.0));
    let _ = writeln!(s, "места (клетки 24 м), всего {}:", cells.len());
    for (_, (a, at, what)) in cells.iter().take(40) {
        let _ = writeln!(s, "  {:.1},{:.1},{:.1}: {a:.2} м² — {what}", at.x, at.y, at.z);
    }
    s
}

#[test]
#[ignore]
fn zfight_report() {
    let layout = crate::level::layout();
    let t = std::time::Instant::now();
    let fights = find_fights(&layout);
    println!("{}", report(&fights));
    // `MRPG_ZF_AT=x,z,r` — каждое место в круге (для разбора).
    if let Some(v) = std::env::var("MRPG_ZF_AT").ok().map(|s| s.split(',').filter_map(|t| t.parse::<f32>().ok()).collect::<Vec<_>>()) {
        for f in fights.iter().filter(|f| Vec2::new(f.at.x - v[0], f.at.z - v[1]).length() < v[2]).take(40) {
            println!("  {:?} × {:?} {} {:.3} м² у {:.2},{:.2},{:.2}", f.a, f.b, f.why, f.area, f.at.x, f.at.y, f.at.z);
        }
    }
    let sunk = find_sunken(&layout);
    println!("--- плоское на земле, местами под рельефом ---\n{}", report(&sunk));
    if let Some(v) = std::env::var("MRPG_ZF_AT").ok().map(|s| s.split(',').filter_map(|t| t.parse::<f32>().ok()).collect::<Vec<_>>()) {
        for f in sunk.iter().filter(|f| Vec2::new(f.at.x - v[0], f.at.z - v[1]).length() < v[2]).take(20) {
            println!("  {:?} {} {:.3} м² у {:.2},{:.2},{:.2}", f.a, f.why, f.area, f.at.x, f.at.y, f.at.z);
        }
    }
    println!("за {:.1} с", t.elapsed().as_secs_f32());
}

//! За стенами: дороги по плато Гераклейского полуострова, некрополь у южных ворот,
//! клер (усадьба с виноградником и башней), родник в балке, готское селение,
//! стан гунно-булгарских кочевников и аланский стан; можжевельник, сосна и дуб,
//! известняковые выходы и заросли лекарственных трав.
//!
//! Земля здесь холмистая: всё ставится по [`terrain::ground_y`], постройки — на террасы.

use super::kit::{self, Op, Rect, Rng};
use super::*;
use super::interior::extras;
use crate::items::LootTableId as L;
use crate::level::{PlantKind, Role};
use crate::collision::Aabb;
use crate::level::places::{self, ALAN_CAMP, GOTH_VILLAGE, KLEROS_FARM, NECROPOLIS, STEPPE_CAMP};
use std::f32::consts::{FRAC_PI_2, PI, TAU};
use terrain::{balka_x, ground_y};

pub(crate) mod mines;
pub(crate) mod fishing;
pub(crate) mod highlands;
pub(crate) mod village;
pub(crate) mod vineyard;

const ROAD_W: f32 = 4.0;

fn g(x: f32, z: f32) -> Vec3 {
    Vec3::new(x, ground_y(x, z), z)
}

pub fn outside(b: &mut Builder) {
    // Дороги и тропы рисует сама земля по карте дорог (`level::roads`), здесь их не строим.
    let roads = roads();
    milestone(b);
    necropolis(b, &roads);
    kleros(b);
    spring(b);
    goth_village(b);
    goth_smithy(b);
    steppe_camp(b);
    alan_camp(b);
    camp_forge(b, steppe_forge_rect(), "Горн кочевого кузнеца");
    camp_forge(b, alan_forge_rect(), "Горн аланского кузнеца");
    brigand_camps(b);
    herbs(b);
    mines::mines(b);
    fishing::fishing_hut(b);
    wilderness(b, &roads);
    highlands::highlands(b, &roads);
    // Село — последним: его усадьба на продажу идёт в конце списка (сохранения не сдвигаются).
    village::village(b);
    // Камни на дне — после всего: свой счётчик, остальная раскладка не сдвигается.
    sea_rocks(b);
}

/// Валуны и плиты под водой у берега: там, где дно скальное (та же формула грунта, что
/// в шейдере дна, `seabed::ground_mix`), — гряды глыб, на гальке — редкие одиночные камни.
/// Крупные непроходимы и для пловца.
fn sea_rocks(b: &mut Builder) {
    let mut rng = Rng::new(7193);
    let step = 4.5;
    let mut z = -terrain::WORLD_HALF + 4.0;
    while z < terrain::WORLD_HALF - 4.0 {
        let mut x = -terrain::WORLD_HALF + 4.0;
        while x < terrain::WORLD_HALF - 4.0 {
            let p = Vec2::new(x + rng.range(-1.8, 1.8), z + rng.range(-1.8, 1.8));
            x += step;
            let (roll, size) = (rng.f(), rng.f());
            let Some((g, depth)) = crate::seabed::ground_at(p.x, p.y) else { continue };
            if !(0.7..11.0).contains(&depth) || terrain::port_ground(p.x, p.y) {
                continue;
            }
            let s = if g.rock > 0.5 && roll < 0.16 {
                0.6 + size * size * 2.0
            } else if g.sand < 0.4 && roll < 0.012 {
                0.35 + size * 0.6
            } else {
                continue;
            };
            b.at(p.x, p.y);
            for k in 0..1 + rng.int(3) {
                let off = if k == 0 { Vec2::ZERO } else { Vec2::new(rng.range(-1.0, 1.0), rng.range(-1.0, 1.0)) * s * 1.1 };
                let h = s * if k == 0 { 1.0 } else { rng.range(0.3, 0.6) };
                let q = p + off;
                if !crate::water::is_water(q.x, q.y) {
                    continue;
                }
                let c = Vec3::new(q.x, ground_y(q.x, q.y) - h * 0.15, q.y);
                b.plant(PlantKind::Rock, c, h, rng.range(0.0, TAU), rng.int(64) as u32);
                if h > 0.8 {
                    let r = h * 0.4;
                    b.invisible.push(Aabb::new(Vec3::new(c.x - r, c.y - 0.3, c.z - r), Vec3::new(c.x + r, c.y + h * 0.3, c.z + r)));
                }
            }
        }
        z += step;
    }
}

// ---------------- дороги ----------------

/// Дороги: от главных ворот — на запад к готам и на юг к кочевникам (мимо родника);
/// от южных ворот — через некрополь, по плато над бухтой и вокруг её вершины к аланам;
/// от некрополя — к карнизу над бухтой и по нему вниз, в порт.
pub fn roads() -> Vec<Vec<Vec2>> {
    let gx = main_gate_x();
    let sx = south_gate_x();
    let fork = Vec2::new(-112.0, 340.0);
    let v = Vec2::new;
    let mut all = vec![
        vec![v(gx, 183.4), v(gx, 200.0), v(-110.0, 262.0), fork, v(-200.0, 420.0), v(-330.0, 482.0), v(GOTH_VILLAGE.x + 24.0, GOTH_VILLAGE.z + 2.0)],
        vec![fork, v(-20.0, 455.0), v(30.0, 506.0), v(balka_x(548.0), 548.0), v(120.0, 600.0), v(STEPPE_CAMP.x - 20.0, STEPPE_CAMP.z - 4.0)],
        vec![v(sx, 183.4), v(sx, 200.0), v(185.0, 240.0), v(205.0, 300.0), v(200.0, 400.0), v(200.0, 530.0), v(228.0, 600.0), v(275.0, 630.0), v(340.0, 648.0), v(420.0, 668.0), v(ALAN_CAMP.x - 19.0, ALAN_CAMP.z - 8.0)],
        port_road(),
    ];
    // Тропы к руднику и к стану углежогов.
    all.extend(mines::mine_roads());
    all.extend(village::village_roads());
    // Тропы в горы.
    all.extend(highlands::trail_links());
    all.extend(highlands::trails().iter().cloned());
    all
}

/// Дорога в порт: от южных ворот к началу карниза и по нему вниз, до набережной.
pub fn port_road() -> Vec<Vec2> {
    let v = Vec2::new;
    let x = terrain::DESCENT_X;
    let mut pts = vec![v(south_gate_x(), 200.0), v(205.0, 197.0), v(x - 8.0, 202.0), v(x, 214.0)];
    let mut z = 240.0;
    while z < terrain::DESCENT_Z.1 + 14.0 {
        pts.push(v(x, z));
        z += 24.0;
    }
    pts.push(v(x + 6.0, terrain::DESCENT_Z.1 + 22.0));
    pts.push(v(terrain::PORT_X.0 + 6.0, terrain::DESCENT_Z.1 + 34.0));
    pts
}

fn seg_distance(p: Vec2, a: Vec2, c: Vec2) -> f32 {
    let t = ((p - a).dot(c - a) / (c - a).length_squared()).clamp(0.0, 1.0);
    p.distance(a + (c - a) * t)
}

/// Расстояние до ближайшей дороги (дороги считаются один раз).
pub fn road_distance_at(p: Vec2) -> f32 {
    static ROADS: std::sync::OnceLock<Vec<Vec<Vec2>>> = std::sync::OnceLock::new();
    road_distance(ROADS.get_or_init(roads), p)
}

fn road_distance(roads: &[Vec<Vec2>], p: Vec2) -> f32 {
    roads.iter().flat_map(|r| r.windows(2).map(move |w| seg_distance(p, w[0], w[1]))).fold(f32::MAX, f32::min)
}

/// Все дороги и тропы для карты дорог (`level::roads`): тележные грунтовки, горные тропы
/// и тропинки рудника.
pub fn road_specs() -> Vec<crate::level::roads::RoadSpec> {
    use crate::level::roads::{RoadKind, RoadSpec};
    let trails: Vec<Vec<Vec2>> = highlands::trails().iter().cloned().chain(highlands::trail_links()).collect();
    let mut out: Vec<RoadSpec> = roads()
        .into_iter()
        .map(|pts| {
            let trail = trails.contains(&pts);
            RoadSpec { pts, half: if trail { highlands::TRAIL_W / 2.0 } else { ROAD_W / 2.0 }, kind: if trail { RoadKind::Trail } else { RoadKind::Cart } }
        })
        .collect();
    out.extend(mines::footpaths().into_iter().map(|(pts, w)| RoadSpec { pts, half: w / 2.0, kind: RoadKind::Footpath }));
    out.extend(fishing::paths().into_iter().map(|(pts, w)| RoadSpec { pts, half: w / 2.0, kind: RoadKind::Trail }));
    out
}

/// Мильный столб у главных ворот (римский обычай: «от Херсона — миля первая»).
fn milestone(b: &mut Builder) {
    let p = g(main_gate_x() + 4.0, 214.0);
    b.at(p.x, p.z);
    b.mesh(Mat::Limestone).lathe(p - Vec3::Y * 0.3, &[(0.32, 0.0), (0.32, 0.5), (0.26, 0.55), (0.24, 1.9), (0.27, 2.0), (0.0, 2.0)], 12);
    kit::hidden(b, p + Vec3::new(-0.3, -0.3, -0.3), p + Vec3::new(0.3, 1.7, 0.3));
}

// ---------------- террасы ----------------

/// Ровная площадка под постройку: ступенчатая подпорная кладка, верх — пол постройки.
/// Возвращает высоту пола.
fn terrace(b: &mut Builder, r: Rect, mat: Mat) -> f32 {
    let (lo, y) = terrace_levels(r);
    b.at(r.cx(), r.cz());
    b.solid([r.x0, lo - 0.8, r.z0], [r.x1, y, r.z1], mat);
    // Площадка — утоптанная земля, а не каменный пол.
    b.decor([r.x0 + 0.02, y - 0.05, r.z0 + 0.02], [r.x1 - 0.02, y + 0.012, r.z1 - 0.02], Mat::Earth);
    // Склон вокруг — земляная насыпь откосом (как подсыпают двор на склоне), под кромкой —
    // полоса бутовой кладки в ладонь. Раньше вокруг шли каменные ступени уступами, и дом на
    // склоне стоял на пирамиде. Для ходьбы — мелкие невидимые ступени по линии откоса.
    const LIP: f32 = 0.15;
    const SLOPE: f32 = 0.67;
    let n = ((y - LIP - lo) / 0.1).ceil().clamp(0.0, 40.0) as usize;
    for i in 1..=n {
        let e = 0.15 * i as f32;
        b.invisible.push(Aabb::new(Vec3::new(r.x0 - e, lo - 0.8, r.z0 - e), Vec3::new(r.x1 + e, y - LIP - 0.1 * (i - 1) as f32, r.z1 + e)));
    }
    // Кольцо по краю площадки: точка на кромке и наружная нормаль; на углах нормаль
    // поворачивается веером, и откос обходит угол конусом.
    let mut ring: Vec<(Vec3, Vec3)> = Vec::new();
    let corners = [(Vec2::new(r.x0, r.z0), -FRAC_PI_2 - FRAC_PI_2), (Vec2::new(r.x1, r.z0), -FRAC_PI_2), (Vec2::new(r.x1, r.z1), 0.0), (Vec2::new(r.x0, r.z1), FRAC_PI_2)];
    for k in 0..4 {
        let (c, a0) = corners[k];
        for j in 0..=4 {
            let a = a0 + FRAC_PI_2 * j as f32 / 4.0;
            ring.push((Vec3::new(c.x, y - LIP, c.y), Vec3::new(a.cos(), 0.0, a.sin())));
        }
        let (c1, _) = corners[(k + 1) % 4];
        let len = c.distance(c1);
        let steps = (len / 0.6).ceil().max(1.0) as usize;
        let dir = Vec3::new(c1.x - c.x, 0.0, c1.y - c.y) / len;
        let out = Vec3::new(dir.z, 0.0, -dir.x);
        for j in 1..steps {
            let q = Vec3::new(c.x, y - LIP, c.y) + dir * (len * j as f32 / steps as f32);
            ring.push((q, out));
        }
    }
    // Нижний край откоса — там, где его линия уходит в землю.
    let foot = |p: Vec3, n: Vec3| -> Vec3 {
        let mut e = 0.0;
        while e < 4.0 {
            let q = p + n * e;
            let line = p.y - e * SLOPE;
            if line <= ground_y(q.x, q.z) - 0.04 {
                return Vec3::new(q.x, ground_y(q.x, q.z) - 0.04, q.z);
            }
            e += 0.15;
        }
        let q = p + n * 4.0;
        Vec3::new(q.x, ground_y(q.x, q.z) - 0.04, q.z)
    };
    let rows: Vec<(Vec3, Vec3, Vec3)> = ring.iter().map(|&(p, n)| { let f = foot(p, n); (p, Vec3::new(f.x, f.y.min(p.y), f.z), n) }).collect();
    let m = b.mesh(Mat::Terrain);
    let count = rows.len();
    for i in 0..count {
        let (a0, a1, na) = rows[i];
        let (b0, b1, nb) = rows[(i + 1) % count];
        // Где земля и так у кромки (верх по склону), откоса нет.
        if a0.y - a1.y < 0.03 && b0.y - b1.y < 0.03 {
            continue;
        }
        let up_a = (Vec3::Y + na * SLOPE).normalize();
        let up_b = (Vec3::Y + nb * SLOPE).normalize();
        let ids = [
            m.vert(a0, up_a, Vec2::new(a0.x, a0.z)),
            m.vert(b0, up_b, Vec2::new(b0.x, b0.z)),
            m.vert(b1, up_b.lerp(Vec3::Y, 0.5).normalize(), Vec2::new(b1.x, b1.z)),
            m.vert(a1, up_a.lerp(Vec3::Y, 0.5).normalize(), Vec2::new(a1.x, a1.z)),
        ];
        // Обход — против часовой, если смотреть сверху-снаружи (на углах верхние точки совпадают —
        // один из треугольников вырожден, другой даёт конус).
        let pos = [a0, b0, b1, a1];
        let out = na + nb + Vec3::Y;
        for [i0, i1, i2] in [[0usize, 1, 2], [0, 2, 3]] {
            let face = (pos[i1] - pos[i0]).cross(pos[i2] - pos[i0]);
            if face.length_squared() < 1e-8 {
                continue;
            }
            if face.dot(out) > 0.0 {
                m.index_tri(ids[i0], ids[i1], ids[i2]);
            } else {
                m.index_tri(ids[i0], ids[i2], ids[i1]);
            }
        }
    }
    y
}

/// Самая низкая точка земли под площадкой и высота её пола.
fn terrace_levels(r: Rect) -> (f32, f32) {
    let mut lo = f32::MAX;
    let mut hi = f32::MIN;
    let nx = (r.w() / 2.0).ceil() as usize;
    let nz = (r.d() / 2.0).ceil() as usize;
    for i in 0..=nx {
        for j in 0..=nz {
            let y = ground_y(r.x0 + r.w() * i as f32 / nx as f32, r.z0 + r.d() * j as f32 / nz as f32);
            lo = lo.min(y);
            hi = hi.max(y);
        }
    }
    (lo, hi + 0.08)
}

/// Двор усадьбы клера (по наружным граням ограды).
pub fn kleros_yard() -> Rect {
    Rect::new(KLEROS_FARM.x, KLEROS_FARM.z, KLEROS_FARM.x + 22.0, KLEROS_FARM.z + 16.0)
}

/// Высота пола во дворе усадьбы клера.
pub fn kleros_floor() -> f32 {
    terrace_levels(kleros_yard().inset(-0.6)).1
}

/// Двускатная кровля из камыша/соломы над прямоугольником (фронтоны — из `gable`).
pub fn thatch_roof(b: &mut Builder, r: Rect, eave: f32, rise: f32, ridge_x: bool, over: f32, gable: Mat) {
    let ro = Rect::new(r.x0 - over, r.z0 - over, r.x1 + over, r.z1 + over);
    let half = if ridge_x { r.d() / 2.0 } else { r.w() / 2.0 };
    let e = eave - rise / half * over;
    let top = eave + rise;
    b.roof(Mat::Thatch, |m| m.gable_roof_slopes(Vec2::new(ro.x0, ro.z0), Vec2::new(ro.x1, ro.z1), e, top, ridge_x));
    let mut under = crate::level::geom::MeshBuilder::default();
    under.gable_roof_slopes(Vec2::new(ro.x0, ro.z0), Vec2::new(ro.x1, ro.z1), e - 0.25, top - 0.25, ridge_x);
    b.mesh(Mat::Thatch).append(under.flipped());
    // Кровля — толстый пласт камыша, а не лист: торцы над фронтонами закрыты срезом снопов,
    // по свесу — округлый валик, конёк — толстый жгут, прижатый жердями (по ним можно ступить).
    let th = 0.25;
    {
        let m = b.mesh(Mat::Thatch);
        let (lo, hi, c) = if ridge_x { (ro.z0, ro.z1, r.cz()) } else { (ro.x0, ro.x1, r.cx()) };
        let (e0, e1) = if ridge_x { (ro.x0, ro.x1) } else { (ro.z0, ro.z1) };
        let pt = |along: f32, across: f32, y: f32| if ridge_x { Vec3::new(along, y, across) } else { Vec3::new(across, y, along) };
        for (end, sgn) in [(e0, -1.0f32), (e1, 1.0)] {
            let out = pt(sgn, 0.0, 0.0) - pt(0.0, 0.0, 0.0);
            for side in [lo, hi] {
                m.quad([pt(end, side, e), pt(end, c, top), pt(end, c, top - th), pt(end, side, e - th)], out);
            }
        }
    }
    b.roof(Mat::Thatch, |m| {
        if ridge_x {
            for z in [ro.z0, ro.z1] {
                // Валик на сантиметр короче пласта: его торец лежал в плоскости среза снопов.
                m.ridge_pipe(Vec3::new(ro.x0 + 0.01, e - 0.13, z), Vec3::new(ro.x1 - 0.01, e - 0.13, z), 0.14, 6);
                m.beam(Vec3::new(ro.x0, e - 0.19, z), Vec3::new(ro.x1, e - 0.19, z), 0.14, 0.06, Vec3::Y);
            }
            m.ridge_pipe(Vec3::new(ro.x0 - 0.04, top - 0.1, r.cz()), Vec3::new(ro.x1 + 0.04, top - 0.1, r.cz()), 0.26, 7);
        } else {
            for x in [ro.x0, ro.x1] {
                m.ridge_pipe(Vec3::new(x, e - 0.13, ro.z0 + 0.01), Vec3::new(x, e - 0.13, ro.z1 - 0.01), 0.14, 6);
                m.beam(Vec3::new(x, e - 0.19, ro.z0), Vec3::new(x, e - 0.19, ro.z1), 0.14, 0.06, Vec3::Y);
            }
            m.ridge_pipe(Vec3::new(r.cx(), top - 0.1, ro.z0 - 0.04), Vec3::new(r.cx(), top - 0.1, ro.z1 + 0.04), 0.26, 7);
        }
    });
    // Жерди-прижимы поперёк конька (каждые ~1.1 м) и стропила под свесом.
    {
        let m = b.mesh(Mat::Timber);
        let len = if ridge_x { ro.w() } else { ro.d() };
        let n = (len / 1.1).round().max(2.0) as usize;
        let slope = Vec2::new(half + over, top - e).normalize();
        for i in 0..=n {
            let t = i as f32 / n as f32;
            for sgn in [-1.0f32, 1.0] {
                // Середина лежит на жгуте конька (его верх — `top + 0.16`), концы вдавлены
                // в камыш на скате (раньше жерди висели на 4–20 см над кровлей).
                let (y0, y1) = (top + 0.14, top - slope.y * 0.75 - 0.02);
                let (a, c) = if ridge_x {
                    let x = ro.x0 + 0.15 + (len - 0.3) * t;
                    (Vec3::new(x, y0, r.cz()), Vec3::new(x, y1, r.cz() + sgn * slope.x * 0.75))
                } else {
                    let z = ro.z0 + 0.15 + (len - 0.3) * t;
                    (Vec3::new(r.cx(), y0, z), Vec3::new(r.cx() + sgn * slope.x * 0.75, y1, z))
                };
                m.beam_along(a, c, 0.025, 0.025, Vec3::Y);
            }
        }
    }
    // Фронтоны: толстый щит (кладка или доски) от верха стен до конька — с лица, с изнанки
    // (раньше был один лист наружу, и изнутри в треугольнике было небо) и по скатам сверху.
    // Верх щита — внутри пласта камыша (на 6–20 см ниже его лица): кладка не проступает
    // полосой по кровле.
    let m = b.mesh(gable);
    let t = 0.3;
    let sink = |d: f32| 0.06 + 0.14 * (1.0 - d / half).max(0.0);
    let slope_y = |d: f32| eave + rise * (1.0 - d / half).max(0.0) - sink(d);
    let apex = top - sink(0.0);
    let base = eave - 0.06;
    if ridge_x {
        for (x, s) in [(r.x0, -1.0f32), (r.x1, 1.0)] {
            let xi = x - s * t;
            m.tri(Vec3::new(x, base, r.z0), Vec3::new(x, base, r.z1), Vec3::new(x, apex, r.cz()), Vec3::X * s);
            m.tri(Vec3::new(xi, base, r.z1), Vec3::new(xi, base, r.z0), Vec3::new(xi, apex, r.cz()), -Vec3::X * s);
            for z in [r.z0, r.z1] {
                m.quad([Vec3::new(x, slope_y(half), z), Vec3::new(x, apex, r.cz()), Vec3::new(xi, apex, r.cz()), Vec3::new(xi, slope_y(half), z)], Vec3::Y);
            }
        }
    } else {
        for (z, s) in [(r.z0, -1.0f32), (r.z1, 1.0)] {
            let zi = z - s * t;
            m.tri(Vec3::new(r.x0, base, z), Vec3::new(r.x1, base, z), Vec3::new(r.cx(), apex, z), Vec3::Z * s);
            m.tri(Vec3::new(r.x1, base, zi), Vec3::new(r.x0, base, zi), Vec3::new(r.cx(), apex, zi), -Vec3::Z * s);
            for x in [r.x0, r.x1] {
                m.quad([Vec3::new(x, slope_y(half), z), Vec3::new(r.cx(), apex, z), Vec3::new(r.cx(), apex, zi), Vec3::new(x, slope_y(half), zi)], Vec3::Y);
            }
        }
    }
    // Изнутри — стропила-жерди под пластом камыша (через ~0,9 м) и конёк-прогон: без них
    // потолок читался гладкой доской.
    let len = if ridge_x { r.w() } else { r.d() };
    let nraf = ((len - 0.8) / 0.9).round().max(1.0) as usize;
    let under_y = |d: f32| top - 0.25 - rise * d / half;
    for i in 0..=nraf {
        let a = if ridge_x { r.x0 } else { r.z0 } + 0.4 + (len - 0.8) * i as f32 / nraf as f32;
        for sgn in [-1.0f32, 1.0] {
            let (d0, d1) = (half - 0.35, 0.05);
            let at = |d: f32| {
                let y = under_y(d) - 0.06;
                if ridge_x { Vec3::new(a, y, r.cz() + sgn * d) } else { Vec3::new(r.cx() + sgn * d, y, a) }
            };
            kit::pole(b, at(d0), at(d1), 0.055);
        }
    }
    // Обрешётка: тонкие жерди поперёк стропил через ~0,32 м — к ним привязан камыш. Снизу
    // видны ряды жердей и между ними — комли снопов, а не сплошной гладкий пласт.
    let span = if ridge_x { (r.x0 + 0.12, r.x1 - 0.12) } else { (r.z0 + 0.12, r.z1 - 0.12) };
    let nlath = ((half - 0.35) / 0.32).floor().max(1.0) as usize;
    for i in 0..=nlath {
        let d = 0.2 + (half - 0.55) * i as f32 / nlath as f32;
        for sgn in [-1.0f32, 1.0] {
            let y = under_y(d) - 0.025;
            let (a, c) = if ridge_x {
                (Vec3::new(span.0, y, r.cz() + sgn * d), Vec3::new(span.1, y, r.cz() + sgn * d))
            } else {
                (Vec3::new(r.cx() + sgn * d, y, span.0), Vec3::new(r.cx() + sgn * d, y, span.1))
            };
            kit::pole(b, a, c, 0.022);
        }
    }
    let ry = top - 0.25 - 0.11;
    if ridge_x {
        kit::pole(b, Vec3::new(r.x0 + 0.1, ry, r.cz()), Vec3::new(r.x1 - 0.1, ry, r.cz()), 0.09);
    } else {
        kit::pole(b, Vec3::new(r.cx(), ry, r.z0 + 0.1), Vec3::new(r.cx(), ry, r.z1 - 0.1), 0.09);
    }
}

// ---------------- некрополь ----------------

/// Некрополь за южными воротами: христианские плитовые могилы (головой на запад) со стелами-
/// крестами, известняковые саркофаги, склепы с дромосом, маленькая поминальная церковь.
fn necropolis(b: &mut Builder, roads: &[Vec<Vec2>]) {
    let c = Vec2::new(NECROPOLIS.x, NECROPOLIS.z);
    let area = Rect::new(160.0, 206.0, 219.0, 330.0);
    let chapel_c = Vec2::new(208.0, 232.0);
    memorial_chapel(b, chapel_c);
    let mut rng = Rng::new(510);
    let mut z = area.z0 + 1.5;
    while z < area.z1 {
        let mut x = area.x0 + rng.range(0.0, 2.0);
        while x < area.x1 {
            let p = Vec2::new(x + rng.range(-0.5, 0.5), z + rng.range(-0.6, 0.6));
            x += rng.range(3.4, 4.6);
            let near_chapel = (p.x - chapel_c.x).abs() < 10.0 && (p.y - chapel_c.y).abs() < 7.5;
            if near_chapel || road_distance(roads, p) < ROAD_W / 2.0 + 2.5 || p.distance(c) < 8.0 || ground_y(p.x, p.y) < WATER_Y + 1.5 || rng.chance(0.3) {
                continue;
            }
            b.at(p.x, p.y);
            let roll = rng.f();
            if roll < 0.62 {
                slab_grave(b, p, &mut rng);
            } else if roll < 0.86 {
                sarcophagus(b, p, &mut rng);
            } else if roll < 0.94 {
                crypt(b, p);
            } else {
                stele(b, g(p.x, p.y), rng.chance(0.7));
            }
        }
        z += rng.range(3.6, 4.6);
    }
}

/// Стела над могилой: плита с рельефным крестом (или старая языческая — гладкая, с фронтоном).
fn stele(b: &mut Builder, p: Vec3, cross: bool) {
    let m = b.mesh(Mat::Limestone);
    m.cuboid(p + Vec3::new(-0.08, -0.3, -0.3), p + Vec3::new(0.08, 0.95, 0.3));
    if cross {
        m.cuboid(p + Vec3::new(0.08, 0.35, -0.04), p + Vec3::new(0.11, 0.85, 0.04));
        m.cuboid(p + Vec3::new(0.08, 0.62, -0.17), p + Vec3::new(0.11, 0.7, 0.17));
    } else {
        m.tri(p + Vec3::new(0.0, 0.95, -0.3), p + Vec3::new(0.0, 0.95, 0.3), p + Vec3::new(0.0, 1.15, 0.0), Vec3::X);
        m.tri(p + Vec3::new(0.0, 0.95, -0.3), p + Vec3::new(0.0, 0.95, 0.3), p + Vec3::new(0.0, 1.15, 0.0), -Vec3::X);
    }
    kit::hidden(b, p + Vec3::new(-0.1, -0.3, -0.3), p + Vec3::new(0.1, 0.95, 0.3));
}

/// Плитовая могила: перекрыта известняковыми плитами, обложена камнем; стела — в головах (на западе).
fn slab_grave(b: &mut Builder, p: Vec2, rng: &mut Rng) {
    // На склоне — по верхнему углу (иначе рельеф проступал сквозь обкладку), а обкладка
    // уходит в землю ниже нижнего угла.
    let corners = [(-1.15f32, -0.5f32), (1.15, -0.5), (-1.15, 0.5), (1.15, 0.5), (0.0, 0.0)].map(|(dx, dz)| ground_y(p.x + dx, p.y + dz));
    let y = corners.iter().copied().fold(f32::MIN, f32::max);
    let low = corners.iter().copied().fold(f32::MAX, f32::min);
    let base = Vec3::new(p.x, y, p.y);
    let m = b.mesh(Mat::Rubble);
    m.cuboid(base + Vec3::new(-1.15, (low - y) - 0.3, -0.5), base + Vec3::new(1.15, 0.12, 0.5));
    // Твердь под плитами: по могиле можно пройти, и трава не прорастает сквозь камень.
    kit::hidden(b, base + Vec3::new(-1.15, (low - y) - 0.3, -0.5), base + Vec3::new(1.15, 0.2, 0.5));
    let m = b.mesh(Mat::Limestone);
    let n = 3;
    for k in 0..n {
        let x0 = -1.0 + 2.0 * k as f32 / n as f32 + 0.02;
        let x1 = -1.0 + 2.0 * (k + 1) as f32 / n as f32 - 0.02;
        let lift = rng.range(0.0, 0.04);
        m.cuboid(base + Vec3::new(x0, 0.0, -0.38), base + Vec3::new(x1, 0.2 + lift, 0.38));
    }
    if rng.chance(0.75) {
        stele(b, g(p.x - 1.3, p.y), rng.chance(0.85));
    }
}

/// Саркофаг с двускатной крышкой и угловыми акротериями.
fn sarcophagus(b: &mut Builder, p: Vec2, rng: &mut Rng) {
    let y = ground_y(p.x, p.y);
    let (hx, hz) = (1.15, 0.48);
    let lean = rng.range(-0.04, 0.04);
    b.solid([p.x - hx, y - 0.4, p.y - hz], [p.x + hx, y + 0.8, p.y + hz], Mat::Limestone);
    let m = b.mesh(Mat::Limestone);
    m.cuboid(Vec3::new(p.x - hx - 0.06, y - 0.4, p.y - hz - 0.06), Vec3::new(p.x + hx + 0.06, y + 0.12, p.y + hz + 0.06));
    let lid_y = y + 0.8;
    m.gable_roof(Vec2::new(p.x - hx - 0.05, p.y - hz - 0.05 + lean), Vec2::new(p.x + hx + 0.05, p.y + hz + 0.05 + lean), lid_y, lid_y + 0.32, true);
    m.cuboid(Vec3::new(p.x - hx - 0.05, lid_y - 0.08, p.y - hz - 0.05), Vec3::new(p.x + hx + 0.05, lid_y, p.y + hz + 0.05));
    for (sx, sz) in [(-1.0f32, -1.0f32), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
        let q = Vec3::new(p.x + sx * (hx - 0.05), lid_y, p.y + sz * (hz - 0.02));
        m.cuboid(q - Vec3::new(0.11, 0.0, 0.06), q + Vec3::new(0.11, 0.24, 0.06));
    }
    // Табула для надписи на длинной стороне.
    m.cuboid(Vec3::new(p.x - 0.45, y + 0.25, p.y + hz), Vec3::new(p.x + 0.45, y + 0.62, p.y + hz + 0.03));
}

/// Склеп: сводчатая камера под земляным курганчиком; вход с востока закрыт плитой.
fn crypt(b: &mut Builder, p: Vec2) {
    let y = ground_y(p.x, p.y);
    let base = Vec3::new(p.x, y, p.y);
    // Камера — под холмиком, снаружи её не видно; раньше бутовый короб углами торчал
    // из холмика. Опора для ног — невидимый короб целиком внутри холмика.
    kit::hidden(b, Vec3::new(p.x - 1.4, y - 0.6, p.y - 1.0), Vec3::new(p.x + 1.0, y + 0.7, p.y + 1.0));
    // Невысокий земляной холмик над камерой.
    // Пологий, чтобы склоны оставались травяными: у крутого холмика шейдер рельефа рисовал
    // нижний пояс скалой, и курган выглядел валуном с травяной шапкой.
    let mound = [(2.7, -0.3), (2.4, 0.05), (1.9, 0.4), (1.3, 0.72), (0.7, 0.92), (0.3, 0.98), (0.0, 1.0)];
    b.mesh(Mat::Terrain).lathe(base - Vec3::new(0.2, 0.0, 0.0), &mound, 14);
    // Фасад-портал с плитой-закладом.
    let f = base + Vec3::new(1.2, 0.0, 0.0);
    let m = b.mesh(Mat::Limestone);
    m.cuboid(f + Vec3::new(0.0, -0.3, -0.9), f + Vec3::new(0.35, 1.45, -0.55));
    m.cuboid(f + Vec3::new(0.0, -0.3, 0.55), f + Vec3::new(0.35, 1.45, 0.9));
    m.cuboid(f + Vec3::new(-0.02, 1.25, -1.0), f + Vec3::new(0.4, 1.55, 1.0));
    m.cuboid(f + Vec3::new(0.05, -0.2, -0.6), f + Vec3::new(0.2, 1.25, 0.6));
    b.mesh(Mat::Coals).quad([f + Vec3::new(0.21, 1.1, -0.45), f + Vec3::new(0.21, 1.1, 0.45), f + Vec3::new(0.21, 1.24, 0.45), f + Vec3::new(0.21, 1.24, -0.45)], Vec3::X);
    kit::hidden(b, f + Vec3::new(0.0, -0.3, -1.0), f + Vec3::new(0.4, 1.55, 1.0));
}

/// Поминальная церковь (мартирий) — однонефная, с апсидой на восток (+X), черепичная кровля.
fn memorial_chapel(b: &mut Builder, c: Vec2) {
    let r = Rect::new(c.x - 4.5, c.y - 3.0, c.x + 3.5, c.y + 3.0);
    let y = terrace(b, Rect::new(r.x0 - 1.0, r.z0 - 1.0, r.x1 + 3.4, r.z1 + 1.0), Mat::Rubble);
    b.placed(Vec3::new(c.x, y, c.y), |t| {
        let r = Rect::new(-4.5, -3.0, 3.5, 3.0);
        let h = 4.2;
        kit::wall_z(t, r.z0, r.z1, r.x0 + 0.3, 0.6, h, &[Op::Door { s: 0.0, w: 1.4, h: 2.4 }], Mat::OpusMixtum);
        kit::wall_x(t, r.x0, r.x1, r.z0 + 0.3, 0.6, h, &[Op::Window { s: 0.0, w: 0.6, sill: 2.4, top: 3.4 }], Mat::OpusMixtum);
        kit::wall_x(t, r.x0, r.x1, r.z1 - 0.3, 0.6, h, &[Op::Window { s: 0.0, w: 0.6, sill: 2.4, top: 3.4 }], Mat::OpusMixtum);
        // Восточная стена с проёмом в апсиду.
        kit::wall_z(t, r.z0, r.z1, r.x1 - 0.3, 0.6, h, &[Op::Arch { s: 0.0, w: 3.0, spring: 2.6 }], Mat::OpusMixtum);
        let ap = Vec3::new(r.x1, 0.0, 0.0);
        let prof = [(2.1, 0.0), (2.1, h - 0.6)];
        t.mesh(Mat::OpusMixtum).lathe_arc(ap, &prof, -FRAC_PI_2, FRAC_PI_2, 8, false);
        t.mesh(Mat::Plaster).lathe_arc(ap, &[(1.5, 0.0), (1.5, h - 0.6)], -FRAC_PI_2, FRAC_PI_2, 8, true);
        // Конха изнутри оштукатурена: иначе из апсиды видна изнанка черепицы.
        t.mesh(Mat::Plaster).dome(ap + Vec3::Y * (h - 0.6), 2.0, -FRAC_PI_2, FRAC_PI_2, 8, 0.0);
        t.roof(Mat::Tile, |m| m.dome(ap + Vec3::Y * (h - 0.6), 2.1, -FRAC_PI_2, FRAC_PI_2, 8, 0.1));
        for k in 0..6 {
            let a = -FRAC_PI_2 + PI * (k as f32 + 0.5) / 6.0;
            let q = ap + Vec3::new(a.cos() * 1.8, 0.0, a.sin() * 1.8);
            kit::hidden(t, q - Vec3::new(0.35, 0.0, 0.35), q + Vec3::new(0.35, h, 0.35));
        }
        kit::gable_roof(t, r, h, 1.8, true, 0.4, Mat::OpusMixtum);
        t.decor([r.x0 + 0.6, 0.0, r.z0 + 0.6], [r.x1 + 1.4, 0.03, r.z1 - 0.6], Mat::Paving);
        // Престол и лампада.
        t.solid([r.x1 + 0.2, 0.0, -0.45], [r.x1 + 1.0, 0.95, 0.45], Mat::Marble);
        t.lamp(Vec3::new(r.x1 - 0.5, 2.6, 0.0), Color::srgb(1.0, 0.7, 0.4), 4_000.0, 6.0);
        // Гробница мученика — у северной стены.
        t.solid([-2.5, 0.0, r.z0 + 0.7], [0.0, 0.7, r.z0 + 1.5], Mat::Marble);
    });
}

// ---------------- клер ----------------

/// Клер — надел херсонесского земледельца: виноградники за низкими каменными оградами
/// и усадьба с оборонительной башней, давильней, пифосами и жилым домом.
fn kleros(b: &mut Builder) {
    // Виноградник (участки, плантажные стенки, лозы на кольях) и давильня перед усадьбой.
    vineyard::vineyard(b);
    vineyard::winery_build(b);
    // Усадьба.
    let f = KLEROS_FARM;
    let y = terrace(b, kleros_yard().inset(-0.6), Mat::Rubble);
    b.placed(Vec3::new(f.x, y, f.z), |t| {
        let mut rng = Rng::new(301);
        let r = Rect::new(0.0, 0.0, 22.0, 16.0);
        // Ограда двора с воротами на север, к дороге.
        kit::wall_x(t, r.x0, r.x1, r.z0 + 0.3, 0.6, 2.2, &[Op::Door { s: 14.0, w: 2.6, h: 2.2 }], Mat::Rubble);
        kit::wall_x(t, r.x0, r.x1, r.z1 - 0.3, 0.6, 2.2, &[], Mat::Rubble);
        kit::wall_z(t, r.z0 + 0.6, r.z1 - 0.6, r.x1 - 0.3, 0.6, 2.2, &[], Mat::Rubble);
        kit::wall_z(t, r.z0 + 0.6, r.z1 - 0.6, r.x0 + 0.3, 0.6, 2.2, &[], Mat::Rubble);
        // Башня в северо-западном углу (убежище от набегов).
        let tw = Rect::new(0.6, 0.6, 6.6, 6.6);
        kit::wall_x(t, tw.x0, tw.x1, tw.z0 + 0.4, 0.8, 8.0, &[Op::Window { s: 3.6, w: 0.5, sill: 5.0, top: 5.9 }], Mat::Limestone);
        kit::wall_x(t, tw.x0, tw.x1, tw.z1 - 0.4, 0.8, 8.0, &[Op::Door { s: 3.6, w: 1.1, h: 2.1 }], Mat::Limestone);
        kit::wall_z(t, tw.z0 + 0.8, tw.z1 - 0.8, tw.x0 + 0.4, 0.8, 8.0, &[], Mat::Limestone);
        kit::wall_z(t, tw.z0 + 0.8, tw.z1 - 0.8, tw.x1 - 0.4, 0.8, 8.0, &[Op::Window { s: 3.6, w: 0.5, sill: 5.0, top: 5.9 }], Mat::Limestone);
        kit::quoins(t, tw.x1 - 0.4, tw.z1 - 0.4, -1.0, -1.0, 8.0, 0.8);
        kit::hip_roof(t, tw, 8.0, 1.6, 0.3);
        for k in 0..3 {
            kit::pithos(t, Vec3::new(2.0 + k as f32 * 1.4, 0.0, 2.3), 1.4, 0.3);
        }
        // Жилой дом вдоль южной ограды: две комнаты, навес.
        let h = Rect::new(8.0, 10.0, 21.4, 15.4);
        kit::wall_x(t, h.x0, h.x1, h.z0 + 0.3, 0.6, 3.2, &[Op::Door { s: 11.0, w: 1.2, h: 2.2 }, Op::Door { s: 18.0, w: 1.2, h: 2.2 }, Op::Window { s: 14.5, w: 0.7, sill: 1.3, top: 2.1 }], Mat::Rubble);
        kit::wall_z(t, h.z0 + 0.6, h.z1, h.x0 + 0.3, 0.6, 3.2, &[], Mat::Rubble);
        kit::wall_z(t, h.z0 + 0.6, h.z1, 15.0, 0.5, 3.2, &[], Mat::Rubble);
        kit::lean_roof(t, Rect::new(h.x0, h.z0, h.x1 + 0.6, h.z1 + 0.6), kit::Side::S, 4.0, 3.2, 0.5);
        // Высокий край — над оградой двора: ограда и торцы доведены до черепицы.
        kit::lean_fill(t, Rect::new(h.x0, h.z0, h.x1 + 0.6, h.z1 + 0.6), kit::Side::S, 4.0, 3.2, 0.6, 2.2, &[(h.x0, h.x0 + 0.6, 3.2), (h.x1, h.x1 + 0.6, 2.2)], Mat::Rubble);
        kit::hearth(t, Vec3::new(10.5, 0.0, 13.6));
        kit::bed(t, Rect::new(12.6, 13.4, 14.5, 14.6));
        kit::loom(t, Vec3::new(18.0, 0.0, 14.4), true);
        t.loot(L::Household);
        kit::chest(t, Vec3::new(20.4, 0.0, 12.4), false);
        let mut rr = Rng::new(31);
        extras(t, Rect::new(8.6, 10.6, 14.75, 15.4), L::Kitchen, &["Корзина с припасами"], &[(Role::Housewife, Vec3::new(11.5, 0.0, 12.6), Vec3::new(10.5, 0.0, 13.6))], &mut rr);
        extras(t, Rect::new(1.0, 7.5, 7.5, 9.5), L::Household, &[], &[(Role::Farmer, Vec3::new(5.0, 0.0, 8.5), Vec3::new(10.0, 0.0, 3.5))], &mut rr);
        // Пифосы для сусла, ручная мельница, поленница (давильня — за воротами, `vineyard`).
        for k in 0..4 {
            kit::pithos(t, Vec3::new(16.5 + k as f32 * 1.2, 0.0, 2.0), 1.3, 0.6);
        }
        kit::hand_mill(t, Vec3::new(4.0, 0.0, 9.5));
        kit::woodpile(t, Rect::new(1.0, 13.5, 6.0, 15.2), 1.0);
        kit::cistern_mouth(t, Vec3::new(4.0, 0.0, 12.0));
        kit::fig_tree(t, Vec3::new(18.0, 0.0, 7.5), 4.5, &mut rng);
        for k in 0..5 {
            kit::amphora(t, Vec3::new(7.5 + k as f32 * 0.45, 0.0, 9.2), 1.0, 1);
        }
        t.decor([0.6, 0.0, 0.6], [21.4, 0.03, 15.4], Mat::Earth);
    });
}

/// Низкая ограда из бута (по колено), по рельефу участками по 4 м.
fn low_wall(b: &mut Builder, a: Vec2, c: Vec2) {
    let len = a.distance(c);
    let n = (len / 4.0).ceil() as usize;
    for k in 0..n {
        let p0 = a + (c - a) * (k as f32 / n as f32);
        let p1 = a + (c - a) * ((k + 1) as f32 / n as f32);
        let y0 = ground_y(p0.x, p0.y).min(ground_y(p1.x, p1.y));
        let y1 = ground_y(p0.x, p0.y).max(ground_y(p1.x, p1.y));
        let (min, max) = (p0.min(p1) - Vec2::splat(0.3), p0.max(p1) + Vec2::splat(0.3));
        b.solid([min.x, y0 - 0.4, min.y], [max.x, y1 + 0.45, max.y], Mat::Rubble);
    }
}

// ---------------- родник ----------------

/// Родник в балке, обложенный камнем: чаша, водоразборная стенка с желобом, поилка для скота.
fn spring(b: &mut Builder) {
    let p = places::spring_pos();
    b.at(p.x, p.z);
    b.mesh(Mat::Limestone).lathe(p - Vec3::Y * 0.3, &[(1.7, 0.0), (1.7, 0.75), (1.4, 0.75), (1.4, 0.4)], 16);
    b.mesh(Mat::Water).disc(p + Vec3::Y * 0.3, 1.42, 16, true);
    for k in 0..8 {
        let a = k as f32 / 8.0 * TAU;
        let q = p + Vec3::new(a.cos() * 1.55, 0.0, a.sin() * 1.55);
        kit::hidden(b, q - Vec3::new(0.35, 0.3, 0.35), q + Vec3::new(0.35, 0.45, 0.35));
    }
    // Стенка с каменным носиком с запада (выше по склону балки).
    let w = p + Vec3::new(-2.2, 0.0, 0.0);
    b.solid([w.x - 0.4, w.y - 0.4, w.z - 1.4], [w.x + 0.2, w.y + 1.5, w.z + 1.4], Mat::Limestone);
    b.mesh(Mat::Limestone).cuboid(w + Vec3::new(0.2, 0.9, -0.08), w + Vec3::new(0.7, 1.0, 0.08));
    b.mesh(Mat::Water).beam(w + Vec3::new(0.7, 0.98, 0.0), w + Vec3::new(0.75, 0.3, 0.0), 0.03, 0.03, Vec3::X);
    // Поилка.
    let t = p + Vec3::new(0.0, 0.0, -3.0);
    b.solid([t.x - 1.5, t.y - 0.3, t.z - 0.4], [t.x + 1.5, t.y + 0.5, t.z + 0.4], Mat::Limestone);
    b.mesh(Mat::Water).cuboid(Vec3::new(t.x - 1.35, t.y + 0.5, t.z - 0.28), Vec3::new(t.x + 1.35, t.y + 0.51, t.z + 0.28));
    let mut rng = Rng::new(530);
    for k in 0..4 {
        let a = rng.range(0.0, TAU);
        let q = g(p.x + a.cos() * rng.range(4.0, 7.0), p.z + a.sin() * rng.range(4.0, 7.0));
        if k % 2 == 0 {
            willow(b, q, rng.range(5.0, 7.0), &mut rng);
        }
    }
}

/// Ива у воды: настоящее дерево с кроной из листвы (модель лиственного дерева), а не
/// прежние гранёные «шары» на столбе.
fn willow(b: &mut Builder, p: Vec3, h: f32, rng: &mut Rng) {
    let (yaw, v) = (rng.range(0.0, TAU), (rng.range(0.0, 3.0)) as u32);
    if b.plant(PlantKind::Oak, p - Vec3::Y * 0.15, h * 1.35, yaw, v) {
        kit::hidden(b, p - Vec3::new(0.3, 0.2, 0.3), p + Vec3::new(0.3, h * 0.5, 0.3));
    }
}

// ---------------- готское селение ----------------

/// Селение крымских готов (федераты империи, христиане): каменные дома под камышом
/// на террасах склона, загон для скота, круглый ток для обмолота, деревянный крест.
fn goth_village(b: &mut Builder) {
    let c = GOTH_VILLAGE;
    let mut rng = Rng::new(488);
    for (k, (dx, dz)) in [(-15.0f32, -11.0f32), (2.0, -17.0), (17.0, -9.0), (15.0, 12.0), (-3.0, 17.0), (-19.0, 8.0)].into_iter().enumerate() {
        let p = Vec2::new(c.x + dx, c.z + dz);
        // Дверь — к центру селения.
        let to_c = -Vec2::new(dx, dz);
        let front = if to_c.x.abs() > to_c.y.abs() {
            if to_c.x > 0.0 { kit::Side::E } else { kit::Side::W }
        } else if to_c.y > 0.0 {
            kit::Side::S
        } else {
            kit::Side::N
        };
        b.vary(k + 2);
        goth_house(b, p, front, k, &mut rng);
    }
    b.variant = 0;
    // Ток — мощёный круг для обмолота, у центра.
    let tp = g(c.x - 2.0, c.z - 1.0);
    b.at(tp.x, tp.z);
    b.mesh(Mat::Paving).disc(tp + Vec3::Y * 0.08, 4.0, 18, true);
    b.mesh(Mat::Rubble).lathe(tp - Vec3::Y * 0.2, &[(4.3, 0.0), (4.3, 0.22), (4.0, 0.25)], 18);
    // Крест у дороги.
    let cr = g(c.x + 9.0, c.z + 1.0);
    let m = b.mesh(Mat::Wood);
    m.cuboid(cr + Vec3::new(-0.1, -0.3, -0.1), cr + Vec3::new(0.1, 3.0, 0.1));
    m.cuboid(cr + Vec3::new(-0.08, 2.1, -0.6), cr + Vec3::new(0.08, 2.3, 0.6));
    kit::hidden(b, cr + Vec3::new(-0.12, -0.3, -0.12), cr + Vec3::new(0.12, 3.0, 0.12));
    // Загон.
    let pen = goth_pen();
    b.at(pen.cx(), pen.cz());
    low_wall(b, Vec2::new(pen.x0, pen.z0), Vec2::new(pen.x1, pen.z0));
    low_wall(b, Vec2::new(pen.x1, pen.z0), Vec2::new(pen.x1, pen.z1));
    low_wall(b, Vec2::new(pen.x0, pen.z1), Vec2::new(pen.x1, pen.z1));
    low_wall(b, Vec2::new(pen.x0, pen.z0), Vec2::new(pen.x0, pen.z0 + 5.0));
    low_wall(b, Vec2::new(pen.x0, pen.z1 - 5.0), Vec2::new(pen.x0, pen.z1));
    let hay = g(pen.x1 - 3.0, pen.z1 - 3.0);
    b.roof(Mat::Thatch, |m| m.lathe(hay - Vec3::Y * 0.2, &[(1.3, 0.0), (1.4, 0.8), (1.0, 1.8), (0.0, 2.4)], 10));
    kit::hidden(b, hay - Vec3::new(1.0, 0.2, 1.0), hay + Vec3::new(1.0, 2.0, 1.0));
}

/// Загон готов — к югу от въезда: прежде он стоял прямо на дороге в селение, и дорога
/// проходила сквозь его ограду.
pub(crate) fn goth_pen() -> Rect {
    let c = GOTH_VILLAGE;
    Rect::new(c.x + 26.0, c.z - 24.0, c.x + 40.0, c.z - 10.0)
}

fn goth_house(b: &mut Builder, p: Vec2, front: kit::Side, k: usize, rng: &mut Rng) {
    // Одна мазанка пустует (хозяева ушли в горы) — её можно купить.
    let vacant = k == 4;
    let along_x = front.along_x();
    let (w, d) = if along_x { (7.4, 5.4) } else { (5.4, 7.4) };
    let r = Rect::new(p.x - w / 2.0, p.y - d / 2.0, p.x + w / 2.0, p.y + d / 2.0);
    let y = terrace(b, r.inset(-1.2), Mat::Rubble);
    let seed = rng.int(1000) as u32;
    b.placed(Vec3::new(p.x, y, p.y), move |t| {
        let mut rng = Rng::new(seed);
        // Пресет мазанки: дверь на улицу, конёк вдоль длинной стороны; у каждого двора — оконце
        // со своей стороны (сбоку от двери или в задней стене).
        let rear = match front { kit::Side::N => kit::Side::S, kit::Side::S => kit::Side::N, kit::Side::W => kit::Side::E, kit::Side::E => kit::Side::W };
        let win = if seed % 2 == 0 { (front, 1.6) } else { (rear, -0.6) };
        let c = super::presets::Cottage { wt: 0.65, ridge_x: along_x, over: 0.6, door: (front, 0.0, 1.1), windows: [Some(win), None, None], ..super::presets::Cottage::new(w, d) };
        super::presets::stone_cottage(t, &c);
        let (r, h, wt) = (c.rect(), c.wall_h, c.wt);
        // Внутри: очаг в центре, лежанка у дальней стены, пифос, ткацкий станок или жернов.
        let back = -front.out() * (if along_x { d } else { w } / 2.0 - wt - 0.6);
        kit::hearth(t, Vec3::new(0.0, 0.0, 0.0) + front.out() * 0.3);
        if vacant {
            // Хозяева ушли в Дори: пустая мазанка с очагом и ларём — продаётся.
            let side = Vec3::new(front.out().z, 0.0, front.out().x).abs();
            let c = back + side * 1.5;
            let half = side * 0.5 + (Vec3::ONE - side - Vec3::Y) * 0.3;
            super::interior::chest(t, Rect::new(c.x - half.x, c.z - half.z, c.x + half.x, c.z + half.z), "Ларь");
            let room = super::estate::RoomPlan { r: r.inset(wt + 0.05), floor: 0.0, kinds: vec![crate::level::FurnishKind::Bedroom, crate::level::FurnishKind::Storeroom, crate::level::FurnishKind::Weaving, crate::level::FurnishKind::Workshop] };
            let entrance = front.out() * ((if along_x { d } else { w }) / 2.0 + 1.3);
            let (nd, nc) = (t.doors.len(), t.containers.len());
            super::estate::register(t, "Мазанка в готском селе".into(), crate::towns::TownId::GothVillage, r.inset(-1.0), h + 2.0, entrance, 0..nd, 0..nc, 0, vec![room], false, None);
            return;
        }
        let side = Vec3::new(front.out().z, 0.0, front.out().x).abs();
        let bed_c = back + side * 1.4 * if k.is_multiple_of(2) { 1.0 } else { -1.0 };
        let half = side * 0.95 + (Vec3::ONE - side - Vec3::Y) * 0.45;
        kit::bed(t, Rect::new(bed_c.x - half.x, bed_c.z - half.z, bed_c.x + half.x, bed_c.z + half.z));
        let corner = back - side * 1.8 * if k.is_multiple_of(2) { 1.0 } else { -1.0 };
        kit::pithos(t, corner, 1.1, 0.2);
        if k.is_multiple_of(3) {
            kit::loom(t, back * 0.2 - side * 1.6, !along_x);
        } else {
            kit::hand_mill(t, back * 0.1 + side * 1.9);
        }
        // Хозяин или хозяйка у очага, сундук с добром.
        let role = if k.is_multiple_of(2) { Role::Farmer } else { Role::Housewife };
        let home = front.out() * 0.3;
        extras(t, r.inset(wt + 0.05), L::Household, &["Сундук"], &[(role, home - side * 1.2, home)], &mut rng);
        // Перед домом — поленница или плетень.
        let out = front.out() * ((if along_x { d } else { w }) / 2.0 + 1.2);
        if rng.chance(0.6) {
            let c = out + side * 2.3;
            let hs = side * 1.0 + (Vec3::ONE - side - Vec3::Y) * 0.3;
            kit::woodpile(t, Rect::new(c.x - hs.x, c.z - hs.z, c.x + hs.x, c.z + hs.z), 0.9);
        }
    });
}

// ---------------- кочевники ----------------

/// Стан гунно-булгар: войлочные юрты дверями к костру, кибитки, коновязь.
fn steppe_camp(b: &mut Builder) {
    let c = STEPPE_CAMP;
    let mut rng = Rng::new(463);
    for k in 0..6 {
        let a = k as f32 / 6.0 * TAU + 0.3;
        let p = Vec2::new(c.x + a.cos() * 16.0, c.z + a.sin() * 16.0);
        yurt(b, p, 3.0 + rng.range(0.0, 0.6), a + PI, &mut rng);
    }
    for (k, a) in [0.85f32, 2.95, 5.05].into_iter().enumerate() {
        let p = Vec2::new(c.x + a.cos() * 24.0, c.z + a.sin() * 24.0);
        wagon(b, p, a + FRAC_PI_2, k % 2 == 0);
    }
    campfire(b, g(c.x, c.z - 1.5));
    tether_line(b, Vec2::new(c.x + 8.0, c.z + 27.0), Vec2::new(c.x + 22.0, c.z + 24.0));
}

/// Юрта: решётчатая стена и купол из войлока на жердях, дверной проём на `door_yaw`.
/// Войлок не гладкий цилиндр: стенные полотнища перетянуты волосяными арканами (между ними
/// войлок выпирает), низ подогнут по земле и придавлен; купол провисает между жердями-уни,
/// сверху крест-накрест идут арканы от тюндюка, дымовой клапан откинут. Внутри видны решётка
/// стены (косые рейки), жерди купола и кольцо тюндюка, у двери — скатанный войлочный полог.
fn yurt(b: &mut Builder, p: Vec2, r: f32, door_yaw: f32, rng: &mut Rng) {
    let y = [(0.0, 0.0), (r, 0.0), (-r, 0.0), (0.0, r), (0.0, -r)].iter().map(|(dx, dz)| ground_y(p.x + dx, p.y + dz)).fold(f32::MIN, f32::max);
    let base = Vec3::new(p.x, y, p.y);
    b.at(p.x, p.y);
    let wall_h = 1.6;
    let door_w = 0.55;
    let gap = door_w / r;
    let (a0, a1) = (door_yaw + gap, door_yaw + TAU - gap);
    // Решётка: головок по кругу (на каждую опирается жердь купола).
    let heads = ((TAU * r / 0.42).round() as usize).max(24);
    let ph = rng.range(0.0, TAU);
    let bands = [0.42f32, 1.02, 1.5];
    // Радиус стены на угле `a` и высоте `h` (над основанием): арканы перетягивают, между ними
    // войлок выпирает; у головок решётки чуть бугрится; полотнища немного разные.
    let wall_r = move |a: f32, h: f32| -> f32 {
        let mut pull = 0.0f32;
        for bh in bands {
            pull += (-((h - bh) / 0.12).powi(2)).exp();
        }
        let bulge = 0.022 * (1.0 - pull.min(1.0));
        let lattice = 0.006 * (a * heads as f32 + ph).cos().abs();
        let sheet = 0.012 * (a * 2.0 + ph * 1.7).sin() * (h / wall_h).min(1.0);
        r + bulge + lattice + sheet - 0.012 * pull.min(1.0)
    };
    // Земля под стеной на угле `a` (относительно основания): низ войлока ложится на неё.
    let ground_at = |a: f32, rr: f32| ground_y(p.x + a.cos() * rr, p.y + a.sin() * rr) - y;
    let na = heads * 2;
    let ang = move |i: usize| a0 + (a1 - a0) * i as f32 / na as f32;
    // Стена снаружи: от земли (с подгибом войлока) до верха решётки.
    let rows = [0.0f32, 0.04, 0.12, 0.3, 0.42, 0.56, 0.78, 1.02, 1.18, 1.36, 1.5, 1.6];
    let low: Vec<f32> = (0..=na).map(|i| ground_at(ang(i), r).min(0.0)).collect();
    {
        let low = low.clone();
        let m = b.mesh(Mat::Felt);
        kit::grid_shell(
            m,
            na,
            rows.len() - 1,
            false,
            &|i, j| {
                let a = ang(i);
                let h = rows[j];
                // Низ: войлок подогнут и прижат к земле — край отходит наружу и ложится на неё.
                let (hh, flare) = if j == 0 { (low[i] - 0.03, 0.07) } else if j == 1 { (low[i].max(-0.3) + 0.05, 0.035) } else { (h, 0.0) };
                let rr = wall_r(a, h.max(0.05)) + flare;
                base + Vec3::new(a.cos() * rr, hh, a.sin() * rr)
            },
            &|i, j| Vec2::new(ang(i) * r, wall_h - rows[j]),
        );
    }
    // Изнанка стены — войлок за решёткой.
    b.mesh(Mat::Felt).lathe_arc(base, &[(r - 0.07, -0.05), (r - 0.07, wall_h)], a0, a1, 36, true);
    // Купол: от верха стены до тюндюка, провисает между жердями (жерди на чётных столбцах).
    let crown_r = 0.5;
    let crown_y = wall_h + r * 0.55;
    let dome = move |a: f32, t: f32| -> Vec3 {
        let rr = r + 0.09 - t * (r + 0.09 - crown_r);
        let yy = wall_h - 0.04 + (1.0 - (1.0 - t).powf(1.6)) * (crown_y - wall_h + 0.04);
        let sag = 0.035 * (a * heads as f32 * 0.5 + ph).sin().powi(2) * (t * (1.0 - t) * 4.0).min(1.0);
        let n = Vec3::new(a.cos() * (crown_y - wall_h) / r, 1.0, a.sin() * (crown_y - wall_h) / r).normalize();
        Vec3::new(a.cos() * rr, yy, a.sin() * rr) - n * sag
    };
    let nt = 8;
    // Нижние полотнища купола — светлый войлок, верхнее у тюндюка — закопчённое дымом, бурое.
    let soot_from = 6;
    let dome_uv = move |i: usize, j: usize| {
        let a = TAU * i as f32 / (heads * 2) as f32;
        Vec2::new(a * r, (1.0 - j as f32 / nt as f32) * r * 0.9)
    };
    b.roof(Mat::Felt, |m| {
        kit::grid_shell(m, heads * 2, soot_from, false, &|i, j| base + dome(TAU * i as f32 / (heads * 2) as f32, j as f32 / nt as f32), &dome_uv);
    });
    b.roof(Mat::Sacking, |m| {
        kit::grid_shell(m, heads * 2, nt - soot_from, false, &|i, j| base + dome(TAU * i as f32 / (heads * 2) as f32, (j + soot_from) as f32 / nt as f32) * Vec3::new(1.0, 1.0, 1.0) + Vec3::Y * 0.004, &|i, j| dome_uv(i, j + soot_from));
    });
    // Край верхнего полотнища лежит внахлёст на нижнем.
    {
        let pts: Vec<Vec3> = (0..=heads * 2).map(|i| {
            let a = TAU * i as f32 / (heads * 2) as f32;
            let q = dome(a, soot_from as f32 / nt as f32);
            base + q + Vec3::new(q.x, 0.0, q.z).normalize_or_zero() * 0.01 + Vec3::Y * 0.008
        }).collect();
        b.mesh(Mat::Sacking).beam_path(&pts, 0.03, 0.008, Vec3::Y);
    }
    // Узорная тканая лента по верху стены (как у кочевников — шерстяной пояс поверх войлока).
    {
        let (h0, h1) = (wall_h - 0.34, wall_h - 0.08);
        let na = heads * 2;
        let band = |i: usize, j: usize| {
            let a = a0 + (a1 - a0) * i as f32 / na as f32;
            let h = if j == 0 { h0 } else { h1 };
            let rr = wall_r(a, h).max(wall_r(a, (h0 + h1) * 0.5)) + 0.014;
            base + Vec3::new(a.cos() * rr, h, a.sin() * rr)
        };
        kit::grid_shell(b.mesh(Mat::Rug), na, 1, false, &band, &|i, j| Vec2::new(i as f32 * 0.2, j as f32 * 0.26));
    }
    // Изнанка купола (видна изнутри) — закопчённый войлок.
    b.mesh(Mat::Felt).lathe(base, &[(crown_r + 0.55, crown_y - 0.06 - 0.55 * (crown_y - wall_h) / (r - crown_r)), (r - 0.05, wall_h - 0.05)], 24);
    b.mesh(Mat::Felt).lathe(base, &[(crown_r + 0.02, crown_y - 0.06), (crown_r + 0.57, crown_y - 0.065 - 0.57 * (crown_y - wall_h) / (r - crown_r))], 24);
    // Край нижнего полотнища купола: свисает на стену складкой.
    b.mesh(Mat::Felt).lathe_arc(base, &[(r + 0.1, wall_h - 0.02), (r + 0.075, wall_h - 0.2)], 0.0, TAU, 48, false);
    // Тюндюк — деревянное кольцо со спицами крест-накрест; поверх — откинутый клапан.
    let crown = base + Vec3::Y * crown_y;
    b.mesh(Mat::Timber).lathe(crown - Vec3::Y * 0.06, &[(crown_r + 0.04, 0.0), (crown_r + 0.04, 0.1), (crown_r - 0.05, 0.1), (crown_r - 0.05, 0.0), (crown_r + 0.04, 0.0)], 20);
    for k in 0..3 {
        let a = ph + k as f32 * PI / 3.0;
        let d = Vec3::new(a.cos(), 0.0, a.sin()) * (crown_r - 0.04);
        kit::rod(b, Mat::Timber, crown - d + Vec3::Y * 0.06, crown + d + Vec3::Y * 0.06, 0.025, 6);
    }
    // Дымовой клапан (урх) откинут на подветренную сторону: войлочный лоскут с провисом.
    {
        let a = ph + 0.9;
        let (f, s) = (Vec3::new(a.cos(), 0.0, a.sin()), Vec3::new(-a.sin(), 0.0, a.cos()));
        let hinge = crown + f * (crown_r + 0.05) + Vec3::Y * 0.04;
        let m = b.mesh(Mat::Felt);
        let w = crown_r + 0.2;
        let pts = |u: f32, v: f32| hinge + s * (u * w) + f * (v * 0.75) - Vec3::Y * (v * v * 0.28 + 0.03 * (1.0 - u * u) * v);
        let n = 4;
        for i in 0..n {
            for j in 0..3 {
                let (u0, u1) = (-1.0 + 2.0 * i as f32 / n as f32, -1.0 + 2.0 * (i + 1) as f32 / n as f32);
                let (v0, v1) = (j as f32 / 3.0, (j + 1) as f32 / 3.0);
                m.quad([pts(u0, v0), pts(u1, v0), pts(u1, v1), pts(u0, v1)], Vec3::Y);
                m.quad([pts(u0, v0) - Vec3::Y * 0.015, pts(u0, v1) - Vec3::Y * 0.015, pts(u1, v1) - Vec3::Y * 0.015, pts(u1, v0) - Vec3::Y * 0.015], -Vec3::Y);
            }
        }
    }
    // Волосяные арканы: три пояса по стене и восемь от тюндюка по куполу вниз (тёмные).
    for (k, bh) in bands.into_iter().enumerate() {
        let n = heads * 2;
        let pts: Vec<Vec3> = (0..=n)
            .map(|i| {
                let a = a0 + (a1 - a0) * i as f32 / n as f32;
                let rr = wall_r(a, bh) + 0.012;
                base + Vec3::new(a.cos() * rr, bh + 0.01 * (k as f32 - 1.0), a.sin() * rr)
            })
            .collect();
        b.mesh(Mat::Leather).beam_path(&pts, 0.018, 0.014, Vec3::Y);
    }
    for k in 0..8 {
        let a = ph + 0.2 + k as f32 * TAU / 8.0;
        let pts: Vec<Vec3> = (0..=nt)
            .map(|j| {
                let t = j as f32 / nt as f32;
                let q = dome(a, t);
                let n = Vec3::new(q.x, 0.0, q.z).normalize_or_zero() * 0.3 + Vec3::Y;
                base + q + n.normalize() * 0.012
            })
            .collect();
        b.mesh(Mat::Leather).beam_path(&pts, 0.016, 0.012, Vec3::Y);
    }
    // Внутри: решётка-хана из косых реек и жерди-уни от каждой головки к тюндюку.
    {
        let ri = r - 0.11;
        let step = (a1 - a0) / heads as f32;
        for i in 0..heads {
            let a = a0 + step * i as f32;
            for (da, h0, h1) in [(step * 2.0, 0.02, wall_h - 0.05), (-step * 2.0, 0.02, wall_h - 0.05)] {
                let ae = a + da;
                if ae < a0 - 1e-3 || ae > a1 + 1e-3 {
                    continue;
                }
                let lo = base + Vec3::new(a.cos() * ri, h0, a.sin() * ri);
                let hi = base + Vec3::new(ae.cos() * ri, h1, ae.sin() * ri);
                // Рейка идёт по дуге стены (иначе срезала бы угол внутрь).
                let mid_a = (a + ae) * 0.5;
                let mid = base + Vec3::new(mid_a.cos() * ri, (h0 + h1) * 0.5, mid_a.sin() * ri);
                b.mesh(Mat::Wood).beam_path(&[lo, mid, hi], 0.014, 0.008, Vec3::new(mid_a.cos(), 0.0, mid_a.sin()));
            }
        }
        for i in 0..heads {
            let a = TAU * i as f32 / heads as f32 + ph * 0.0;
            let a = a + step * 0.0;
            let foot = base + Vec3::new(a.cos() * (r - 0.1), wall_h - 0.08, a.sin() * (r - 0.1));
            let top = crown + Vec3::new(a.cos() * (crown_r - 0.02), -0.07, a.sin() * (crown_r - 0.02));
            kit::rod(b, Mat::Timber, foot, top, 0.022, 5);
        }
    }
    // Дверная рама и порог; над проёмом скатан войлочный полог, подвязанный арканами.
    let dir = Vec3::new(door_yaw.cos(), 0.0, door_yaw.sin());
    let side = Vec3::new(-dir.z, 0.0, dir.x);
    let dp = base + dir * r;
    let door_h = 1.42;
    for s in [-1.0f32, 1.0] {
        kit::rod(b, Mat::Timber, dp + side * s * door_w - Vec3::Y * 0.3, dp + side * s * door_w + Vec3::Y * (door_h + 0.08), 0.045, 6);
    }
    b.mesh(Mat::Timber).beam_along(dp - side * (door_w + 0.08) + Vec3::Y * door_h, dp + side * (door_w + 0.08) + Vec3::Y * door_h, 0.05, 0.06, Vec3::Y);
    b.mesh(Mat::Timber).beam_along(dp - side * (door_w + 0.06) + Vec3::Y * 0.04, dp + side * (door_w + 0.06) + Vec3::Y * 0.04, 0.06, 0.05, Vec3::Y);
    // Стена над дверью до верха решётки.
    b.mesh(Mat::Felt).obox(dp + Vec3::Y * ((door_h + wall_h) * 0.5 + 0.03), Vec3::new(0.035, (wall_h - door_h) * 0.5, door_w + 0.1), door_yaw);
    let roll_c = dp + dir * 0.07 + Vec3::Y * (door_h + 0.14);
    kit::rod(b, Mat::Felt, roll_c - side * (door_w + 0.12), roll_c + side * (door_w + 0.12), 0.085, 10);
    // Узорный войлочный полог, подвёрнутый наполовину: висит из-под скатки до пояса.
    {
        let top = dp + dir * 0.1 + Vec3::Y * (door_h + 0.06);
        let pt = |i: usize, j: usize| {
            let (u, v) = (i as f32 / 6.0, j as f32 / 3.0);
            top + side * ((u - 0.5) * 2.0 * (door_w + 0.06)) - Vec3::Y * (v * 0.55) + dir * (0.03 * v + 0.015 * (u * 9.0).sin() * v)
        };
        let uvp = |i: usize, j: usize| Vec2::new(i as f32 * 0.2, j as f32 * 0.18);
        kit::grid_shell(b.mesh(Mat::Rug), 6, 3, false, &pt, &uvp);
        kit::grid_shell(b.mesh(Mat::Rug), 6, 3, true, &pt, &uvp);
    }
    for s in [-0.6f32, 0.6] {
        let q = roll_c + side * (s * door_w);
        b.mesh(Mat::Rope).beam_path(&[q + Vec3::Y * 0.1 - dir * 0.05, q + dir * 0.09, q - Vec3::Y * 0.09 + dir * 0.02, q - dir * 0.08 - Vec3::Y * 0.02], 0.01, 0.01, side);
    }
    // Пол — кошмы внахлёст (войлок и узорные ковры); очаг в центре прямо на полу.
    b.mesh(Mat::Felt).disc(base + Vec3::Y * 0.015, r - 0.08, 24, true);
    for k in 0..4 {
        let a = door_yaw + PI + (k as f32 - 1.5) * 0.95;
        let c = base + Vec3::new(a.cos(), 0.0, a.sin()) * (r * 0.55) + Vec3::Y * (0.03 + 0.004 * k as f32);
        let mat = if k % 2 == 0 { Mat::Felt } else { Mat::Rug };
        b.mesh(mat).obox(c, Vec3::new(0.75, 0.008, 0.5), a + FRAC_PI_2);
    }
    let was_local = b.local;
    b.local = true;
    kit::hearth(b, base + Vec3::Y * 0.02);
    b.local = was_local;
    // Огонь в очаге: дым уходит в тюндюк, свет — на решётку и жерди.
    b.fire(base + Vec3::Y * 0.08, 0.2);
    if rng.chance(0.5) {
        b.loot(L::Household);
        kit::chest(b, base - dir * (r - 0.7), true);
    }
    // Коллизия стены: кольцо коробок с разрывом у двери.
    let n = 14;
    for k in 0..n {
        let a = door_yaw + (k as f32 + 0.5) / n as f32 * TAU;
        let rel = (a - door_yaw).rem_euclid(TAU);
        if rel < 0.4 || rel > TAU - 0.4 {
            continue;
        }
        let q = base + Vec3::new(a.cos(), 0.0, a.sin()) * r;
        kit::hidden(b, q - Vec3::new(0.55, 0.6, 0.55), q + Vec3::new(0.55, wall_h + 0.6, 0.55));
    }
}

/// Двухколёсная кибитка с войлочным верхом на дугах.
fn wagon(b: &mut Builder, p: Vec2, yaw: f32, covered: bool) {
    let y = ground_y(p.x, p.y);
    let base = Vec3::new(p.x, y, p.y);
    b.at(p.x, p.y);
    let fwd = Vec3::new(yaw.cos(), 0.0, yaw.sin());
    let side = Vec3::new(-fwd.z, 0.0, fwd.x);
    let (hl, hw) = (1.6, 0.8);
    let bed_y = 1.0;
    let m = b.mesh(Mat::Wood);
    m.obox(base + Vec3::Y * bed_y, Vec3::new(hl, 0.06, hw), yaw);
    for s in [-1.0f32, 1.0] {
        m.obox(base + Vec3::Y * (bed_y + 0.25) + side * s * hw, Vec3::new(hl, 0.25, 0.04), yaw);
        m.obox(base + Vec3::Y * (bed_y + 0.25) + fwd * s * hl, Vec3::new(0.04, 0.25, hw), yaw);
        // Оглобли.
        m.beam(base + Vec3::Y * bed_y + fwd * hl + side * s * 0.5, base + Vec3::Y * 0.5 + fwd * (hl + 2.4) + side * s * 0.4, 0.05, 0.05, Vec3::Y);
    }
    // Колёса со спицами.
    let wr = 0.85;
    for s in [-1.0f32, 1.0] {
        let hub = base + Vec3::Y * wr + side * s * (hw + 0.12);
        let rim: Vec<Vec3> = (0..=12).map(|k| {
            let a = k as f32 / 12.0 * TAU;
            hub + (fwd * a.cos() + Vec3::Y * a.sin()) * wr
        }).collect();
        m.beam_path(&rim, 0.06, 0.05, side);
        for k in 0..6 {
            let a = k as f32 / 6.0 * TAU;
            m.beam(hub, hub + (fwd * a.cos() + Vec3::Y * a.sin()) * wr, 0.025, 0.025, side);
        }
    }
    m.beam(base + Vec3::Y * wr - side * (hw + 0.2), base + Vec3::Y * wr + side * (hw + 0.2), 0.06, 0.06, Vec3::Y);
    if covered {
        let arch: Vec<Vec3> = (0..=8).map(|k| {
            let a = k as f32 / 8.0 * PI;
            Vec3::Y * (bed_y + 0.5 + a.sin() * 1.0) + side * a.cos() * hw
        }).collect();
        b.roof(Mat::Felt, |felt| {
            for w in arch.windows(2) {
                let (a, c) = (w[0], w[1]);
                let out = ((a + c) / 2.0 - Vec3::Y * (bed_y + 0.5)).normalize();
                felt.quad([base + a - fwd * hl, base + c - fwd * hl, base + c + fwd * hl, base + a + fwd * hl], out);
                felt.quad([base + a - fwd * hl, base + c - fwd * hl, base + c + fwd * hl, base + a + fwd * hl], -out);
            }
        });
        b.mesh(Mat::Felt).polygon(&arch.iter().map(|q| base + *q + fwd * hl).collect::<Vec<_>>(), &arch.iter().map(|q| Vec2::new(q.x, q.y)).collect::<Vec<_>>(), fwd);
    }
    let ext = (fwd * hl).abs() + (side * (hw + 0.3)).abs();
    kit::hidden(b, base + Vec3::new(-ext.x, 0.0, -ext.z), base + Vec3::new(ext.x, bed_y + 0.6, ext.z));
}

/// Костёр: кольцо камней, угли, огонь и свет.
fn campfire(b: &mut Builder, p: Vec3) {
    kit::campfire(b, p, 0.85);
    // Сиденья — брёвна с корой, на земле (концы по рельефу).
    for k in 0..3u32 {
        let a = k as f32 / 3.0 * TAU + 2.0;
        let c = p + Vec3::new(a.cos(), 0.0, a.sin()) * 2.6;
        let t = Vec3::new(-a.sin(), 0.0, a.cos()) * 0.9;
        let (ya, yc) = (ground_y((c - t).x, (c - t).z), ground_y((c + t).x, (c + t).z));
        kit::log(b, Vec3::new((c - t).x, ya + 0.15, (c - t).z), Vec3::new((c + t).x, yc + 0.15, (c + t).z), 0.19, 0.17, (7400 + k).wrapping_add(p.x as i32 as u32));
        kit::hidden(b, Vec3::new(c.x - 0.6, ya.min(yc), c.z - 0.6), Vec3::new(c.x + 0.6, ya.max(yc) + 0.34, c.z + 0.6));
    }
}

/// Коновязь: столбы и натянутая верёвка.
fn tether_line(b: &mut Builder, a: Vec2, c: Vec2) {
    b.at(a.x, a.y);
    let n = 4;
    let mut tops = Vec::new();
    for k in 0..=n {
        let p = a + (c - a) * (k as f32 / n as f32);
        let q = g(p.x, p.y);
        kit::pole(b, q - Vec3::Y * 0.3, q + Vec3::Y * 1.3, 0.07);
        kit::hidden(b, q - Vec3::new(0.1, 0.3, 0.1), q + Vec3::new(0.1, 1.3, 0.1));
        tops.push(q + Vec3::Y * 1.2);
    }
    b.mesh(Mat::Rope).beam_path(&tops, 0.015, 0.015, Vec3::Y);
}

// ---------------- аланы ----------------

/// Аланский стан: кольцо повозок (вагенбург), конические шатры из шкур на жердях, коновязь.
fn alan_camp(b: &mut Builder) {
    let c = ALAN_CAMP;
    for k in 0..7 {
        let a = k as f32 / 7.0 * TAU + 0.2;
        // Разрыв в кольце — к дороге (на запад).
        if (a - PI).abs() < 0.5 {
            continue;
        }
        let p = Vec2::new(c.x + a.cos() * 17.0, c.z + a.sin() * 17.0);
        wagon(b, p, a + FRAC_PI_2, k % 3 != 0);
    }
    let mut rng = Rng::new(375);
    for k in 0..4 {
        let a = k as f32 / 4.0 * TAU + 0.8;
        let p = Vec2::new(c.x + a.cos() * 10.5, c.z + a.sin() * 10.5);
        cone_tent(b, p, 2.4 + rng.range(0.0, 0.5), a + PI);
    }
    campfire(b, g(c.x, c.z - 1.5));
    tether_line(b, Vec2::new(c.x + 22.0, c.z - 12.0), Vec2::new(c.x + 26.0, c.z + 4.0));
}

/// Конический шатёр: жерди, покрышка из шкур (войлок/кожа) с откинутым входом.
fn cone_tent(b: &mut Builder, p: Vec2, r: f32, door_yaw: f32) {
    let y = ground_y(p.x, p.y);
    let base = Vec3::new(p.x, y, p.y);
    b.at(p.x, p.y);
    let h = r * 1.5;
    let gap = 0.35;
    // Покрышка — и крыша, и стена: внутри тесно ровно настолько, насколько она клонится.
    b.roof(Mat::Felt, |m| m.lathe_arc(base - Vec3::Y * 0.4, &[(r * 1.08, 0.0), (r, 0.4), (0.12, h)], door_yaw + gap, door_yaw + TAU - gap, 14, false));
    b.mesh(Mat::Felt).lathe_arc(base - Vec3::Y * 0.4, &[(r * 1.08 - 0.06, 0.0), (r - 0.06, 0.4), (0.06, h - 0.1)], door_yaw + gap, door_yaw + TAU - gap, 14, true);
    let m = b.mesh(Mat::Timber);
    for k in 0..7 {
        let a = k as f32 / 7.0 * TAU;
        m.beam_along(base + Vec3::new(a.cos() * r, 0.0, a.sin() * r), base + Vec3::Y * (h + 0.4) - Vec3::new(a.cos() * 0.1, 0.0, a.sin() * 0.1), 0.03, 0.03, Vec3::Y);
    }
    kit::hearth(b, base);
    let n = 10;
    for k in 0..n {
        let a = door_yaw + (k as f32 + 0.5) / n as f32 * TAU;
        let rel = (a - door_yaw).rem_euclid(TAU);
        if rel < 0.5 || rel > TAU - 0.5 {
            continue;
        }
        let q = base + Vec3::new(a.cos(), 0.0, a.sin()) * (r - 0.2);
        kit::hidden(b, q - Vec3::new(0.5, 0.4, 0.5), q + Vec3::new(0.5, 1.6, 0.5));
    }
}

// ---------------- разбойники ----------------

/// Логово разбойников в балке: шалаш из жердей и веток, костровище, награбленные амфоры.
fn brigand_camps(b: &mut Builder) {
    for (x, z) in [(-20.0f32, 525.0f32), (150.0, 372.0)] {
        let p = g(x + 5.0, z + 3.0);
        b.at(p.x, p.z);
        // Шалаш: наклонные жерди на коньковой перекладине, сверху ветки.
        let (l, w) = (3.0, 1.6);
        let m = b.mesh(Mat::Timber);
        m.beam_along(p + Vec3::new(-l / 2.0, 1.6, 0.0), p + Vec3::new(l / 2.0, 1.6, 0.0), 0.05, 0.05, Vec3::Y);
        for s in [-1.0f32, 1.0] {
            m.beam_along(p + Vec3::new(s * l / 2.0, -0.2, -0.3), p + Vec3::new(s * l / 2.0, 1.7, 0.0), 0.05, 0.05, Vec3::X);
        }
        let leaves = b.mesh(Mat::Conifer);
        leaves.quad([p + Vec3::new(-l / 2.0, 0.0, w), p + Vec3::new(l / 2.0, 0.0, w), p + Vec3::new(l / 2.0, 1.65, 0.0), p + Vec3::new(-l / 2.0, 1.65, 0.0)], Vec3::new(0.0, 1.0, 1.0));
        leaves.quad([p + Vec3::new(-l / 2.0, 0.0, w), p + Vec3::new(l / 2.0, 0.0, w), p + Vec3::new(l / 2.0, 1.65, 0.0), p + Vec3::new(-l / 2.0, 1.65, 0.0)], Vec3::new(0.0, -1.0, -1.0));
        kit::hidden(b, p + Vec3::new(-l / 2.0, -0.2, 0.6), p + Vec3::new(l / 2.0, 1.0, w));
        let f = g(x + 5.0, z - 1.0);
        kit::hearth(b, f);
        for k in 0..3 {
            kit::amphora_lying(b, g(x + 2.0 + k as f32 * 0.5, z + 4.5) + Vec3::Y * 0.12, false, 1.0);
        }
    }
}

// ---------------- травы ----------------

/// Заросли лекарственных трав (см. [`places::herb_patches`]): травы — модели из Blender
/// (tools/vegetation/blender_herbs.py, [`PlantKind::Herb`]); можжевельник и дуб — деревья.
fn herbs(b: &mut Builder) {
    for (i, h) in places::herb_patches().iter().enumerate() {
        let mut rng = Rng::new(9000 + i as u32 * 31);
        b.at(h.pos.x, h.pos.z);
        let n = match h.herb {
            "quercus" => 4,
            "juniperus" => 7,
            "rosa" => 6,
            // Низкие чабрец и подорожник растут ковром, их много: поодиночке в траве их не видно.
            "thymus" | "plantago" => (h.radius * h.radius * 5.0) as usize + 20,
            // Лёгкие стебли (тысячелистник, мак, вайда, девясил, мальва...) — по 0,3–2 тыс. треугольников.
            "achillea" | "papaver" | "isatis" | "hyoscyamus" | "inula" | "symphytum" | "malva" => (h.radius * h.radius * 2.2) as usize + 10,
            // Полынь — самый тяжёлый куст (~6 тыс. треугольников), а заросли у неё самые большие.
            "artemisia" => (h.radius * h.radius * 0.9) as usize + 6,
            // Густые кусты (шалфей, зверобой, мята, марена) — по 3–9 тыс. треугольников.
            _ => (h.radius * h.radius * 1.2) as usize + 8,
        };
        if matches!(h.herb, "quercus" | "juniperus") {
            for _ in 0..n {
                let a = rng.range(0.0, TAU);
                let d = h.radius * rng.f().sqrt();
                let p = g(h.pos.x + a.cos() * d, h.pos.z + a.sin() * d) - Vec3::Y * 0.02;
                if crate::level::roads::road_edge_distance(p.x, p.z) < 0.7 {
                    continue;
                }
                herb_plant(b, p, h.herb, 1.0, &mut rng);
            }
            continue;
        }
        // Травы растут куртинами: посередине куртины гуще и выше, к краю реже и ниже, между
        // куртинами — редкие одиночки. Ровно рассыпанные кустики не читались как заросль.
        let clump_r = match h.herb {
            "thymus" | "plantago" => 0.9,
            "rosa" => 1.4,
            _ => 1.2,
        };
        // Куртины теснятся в середине заросли (на 0,6 радиуса), по ~6 кустов в каждой: при
        // куртинах по всей площади большая заросль полыни сверху выглядела редкими кочками.
        let per = match h.herb {
            "thymus" | "plantago" => 12,
            "rosa" => 2,
            _ => 6,
        };
        let core = (h.radius * 0.6).max(clump_r);
        let clumps: Vec<(Vec2, f32)> = (0..(n / per).max(2))
            .map(|_| {
                let a = rng.range(0.0, TAU);
                let d = core * rng.f().sqrt();
                (Vec2::new(a.cos() * d, a.sin() * d), clump_r * rng.range(0.7, 1.3))
            })
            .collect();
        for _ in 0..n {
            let (off, k) = if rng.chance(0.12) {
                // Одиночка где угодно в заросли.
                let a = rng.range(0.0, TAU);
                let d = h.radius * rng.f().sqrt();
                (Vec2::new(a.cos() * d, a.sin() * d), rng.range(0.7, 0.9))
            } else {
                let (c, r) = clumps[rng.int(clumps.len())];
                let a = rng.range(0.0, TAU);
                // Линейное расстояние даёт плотность ~1/r: середина куртины густая.
                let t = rng.f();
                (c + Vec2::new(a.cos(), a.sin()) * r * t, 1.15 - 0.4 * t)
            };
            if off.length() > h.radius {
                continue;
            }
            let p = g(h.pos.x + off.x, h.pos.z + off.y) - Vec3::Y * 0.02;
            // По наезженной дороге травы не растут (заросли местами задевают обочину).
            if crate::level::roads::road_edge_distance(p.x, p.z) < 0.7 {
                continue;
            }
            herb_plant(b, p, h.herb, k, &mut rng);
        }
    }
}

/// `k` — множитель роста (середина куртины выше края).
pub(crate) fn herb_plant(b: &mut Builder, p: Vec3, herb: &str, k: f32, rng: &mut Rng) {
    match herb {
        "juniperus" => kit::juniper(b, p, rng.range(1.2, 2.8), rng),
        "quercus" => {
            if rng.chance(0.5) {
                kit::oak(b, p, rng.range(6.0, 9.0), rng);
            } else {
                kit::shrub(b, p, 1.6);
            }
        }
        _ => {
            let Some(i) = crate::level::herb_index(herb) else { return };
            let s = rng.range(0.8, 1.15) * k;
            let yaw = rng.range(0.0, TAU);
            let v = rng.int(2) as u32;
            // Подорожник большой у дорог и на выпасе раскидывает розетку до 40 см: мелкий в траве терялся.
            let h = crate::level::HERBS[i].1 * s * match herb {
                "rosa" => 0.9,
                "plantago" => 1.3,
                _ => 1.0,
            };
            b.plant(PlantKind::Herb, p, h, yaw, i as u32 * 2 + v);
            if herb == "rosa" {
                // Колючий шиповник не пройти насквозь.
                kit::hidden(b, p - Vec3::new(0.5, 0.0, 0.5), p + Vec3::new(0.5, h * 0.8, 0.5));
            }
        }
    }
}

/// Пучок стеблей с соцветиями.
fn stems(b: &mut Builder, p: Vec3, n: usize, h: f32, spread: f32, flower: Mat, head: f32, rng: &mut Rng) {
    for _ in 0..n {
        let a = rng.range(0.0, TAU);
        let top = p + Vec3::new(a.cos() * spread, h * rng.range(0.75, 1.0), a.sin() * spread);
        b.mesh(Mat::HerbGreen).beam(p, top, 0.012, 0.012, Vec3::X);
        if head > 0.0 {
            b.mesh(flower).lathe(top - Vec3::Y * head * 0.5, &[(0.0, 0.0), (head, head * 0.4), (head * 0.8, head), (0.0, head * 1.1)], 5);
        }
    }
}

/// Кустик травы: пучок узких листьев, расходящихся от корня и поникающих на концах
/// (раньше был гладкий гранёный «холмик»). Раскладка листьев — от положения куста.
fn mound(b: &mut Builder, p: Vec3, r: f32, h: f32, mat: Mat) {
    let hash = |k: f32| {
        let v = ((p.x * 12.9898 + p.z * 78.233 + k * 37.719).sin() * 43758.547).abs();
        v - v.floor()
    };
    let m = b.mesh(mat);
    let n = 11;
    for k in 0..n {
        let f = k as f32;
        let a = (f + hash(f)) / n as f32 * TAU * 1.9;
        let dir = Vec3::new(a.cos(), 0.0, a.sin());
        // Внутренние листья стоят круче и выше, наружные лежат шире.
        let out = 0.35 + 0.65 * (f / n as f32);
        let len = r * (0.75 + 0.5 * hash(f + 20.0)) * out;
        let top = h * (1.15 - 0.55 * out) * (0.8 + 0.4 * hash(f + 40.0));
        let root = p + dir * (r * 0.08);
        let mid = root + dir * (len * 0.65) + Vec3::Y * top;
        let tip = mid + dir * (len * 0.5) - Vec3::Y * (top * 0.3);
        let w = (r * 0.11).clamp(0.015, 0.05);
        let up = Vec3::Y.cross(dir).cross(mid - root).normalize_or(Vec3::Y);
        m.beam(root, mid, w, 0.006, up);
        m.beam(mid, tip, w * 0.6, 0.005, up);
    }
}

// ---------------- лес, кусты, камни ----------------

/// Шибляк и редколесье плато: можжевельник высокий, крымская сосна на гребнях,
/// дуб пушистый ближе к предгорьям; известняковые выходы. Вокруг стен — чисто (обзор для стражи).
fn wilderness(b: &mut Builder, roads: &[Vec<Vec2>]) {
    let first_plant = b.plants.len();
    let mut clear: Vec<(Vec2, f32)> = vec![
        (Vec2::new(NECROPOLIS.x + 10.0, NECROPOLIS.z + 2.0), 72.0),
        (Vec2::new(-197.0, 270.0), 80.0),
        (Vec2::new(STEPPE_CAMP.x, STEPPE_CAMP.z), 34.0),
        (Vec2::new(GOTH_VILLAGE.x + 8.0, GOTH_VILLAGE.z), 40.0),
        (Vec2::new(ALAN_CAMP.x, ALAN_CAMP.z), 34.0),
        (Vec2::new(places::spring_pos().x, places::spring_pos().z), 9.0),
    ];
    for p in places::npc_posts() {
        clear.push((Vec2::new(p.pos.x, p.pos.z), 6.0));
    }
    for h in places::herb_patches() {
        clear.push((Vec2::new(h.pos.x, h.pos.z), h.radius + 2.0));
    }
    // Рыбацкая хижина с причалом и подход к ней.
    clear.push((Vec2::new(fishing::HUT.cx(), fishing::HUT.cz()), 20.0));
    clear.extend(mines::clearings());
    clear.push(village::clearing());
    // Деревьям у стен нельзя (обзор для стражи), а низким кустам можно — с 14 м от стены.
    let blocked_low = |p: Vec2| {
        terrain::city_distance(p.x, p.y) < 14.0
            || terrain::port_ground(p.x, p.y)
            || p.x.abs() > WORLD_HALF - 12.0
            || p.y.abs() > WORLD_HALF - 12.0
            || ground_y(p.x, p.y) < WATER_Y + 1.2
            || road_distance(roads, p) < ROAD_W / 2.0 + 1.5
            || clear.iter().any(|(c, r)| p.distance(*c) < *r)
    };
    let blocked = |p: Vec2| {
        terrain::city_distance(p.x, p.y) < 40.0
            || terrain::port_ground(p.x, p.y)
            || p.x.abs() > WORLD_HALF - 12.0
            || p.y.abs() > WORLD_HALF - 12.0
            || ground_y(p.x, p.y) < WATER_Y + 1.6
            || road_distance(roads, p) < ROAD_W / 2.0 + 2.5
            || clear.iter().any(|(c, r)| p.distance(*c) < *r)
    };
    let mut rng = Rng::new(1783);
    // Зелени много: рощи сливаются в редколесье, между ними — одиночные деревья и кусты.
    let step = 15.0;
    let mut z = -WORLD_HALF + 10.0;
    while z < WORLD_HALF {
        let mut x = -WORLD_HALF + 10.0;
        while x < WORLD_HALF {
            let p = Vec2::new(x + rng.range(-6.5, 6.5), z + rng.range(-6.5, 6.5));
            x += step;
            let density = terrain::fbm(p.x * 0.007, p.y * 0.007, 77);
            let chance = ((density - 0.34) * 2.6).clamp(0.07, 0.92);
            if !rng.chance(chance) || blocked(p) {
                if blocked(p) {
                    // Полоса у стен и у берега: только кусты, зато чаще — не голая земля.
                    if !blocked_low(p) && rng.chance(0.45) {
                        b.at(p.x, p.y);
                        for _ in 0..1 + rng.int(3) {
                            let s = p + Vec2::new(rng.range(-3.5, 3.5), rng.range(-3.5, 3.5));
                            if !blocked_low(s) {
                                kit::shrub(b, g(s.x, s.y) - Vec3::Y * 0.05, rng.range(0.6, 1.5));
                            }
                        }
                    }
                    continue;
                }
                // На открытых местах — камни и куртины кустов.
                if rng.chance(0.11) {
                    rock(b, p, rng.range(0.5, 1.8), &mut rng);
                } else if rng.chance(0.27) {
                    b.at(p.x, p.y);
                    for _ in 0..1 + rng.int(2) {
                        let s = p + Vec2::new(rng.range(-2.5, 2.5), rng.range(-2.5, 2.5));
                        if !blocked(s) {
                            kit::shrub(b, g(s.x, s.y) - Vec3::Y * 0.05, rng.range(0.7, 1.8));
                        }
                    }
                }
                continue;
            }
            b.at(p.x, p.y);
            let up = ((p.y - 300.0) / 400.0).clamp(0.0, 1.0);
            // В густой роще деревья стоят по два-три.
            let grove = density > 0.55;
            let trees = if grove { 3 + rng.int(3) } else if density > 0.48 { 2 + rng.int(2) } else { 1 + rng.chance(0.25) as usize };
            for k in 0..trees {
                let tp = if k == 0 { p } else { p + Vec2::new(rng.range(-7.0, 7.0), rng.range(-7.0, 7.0)) };
                if k > 0 && (blocked(tp) || tp.distance(p) < 2.5) {
                    continue;
                }
                let q = g(tp.x, tp.y) - Vec3::Y * 0.1;
                let roll = rng.f();
                // На самом плато сосна редка (крымская сосна — дерево гор), больше можжевельника,
                // дуба пушистого и диких груш (их изображает тот же лиственный вид).
                if grove && roll > 0.9 {
                    // Тёмные свечи кипарисов среди бора.
                    kit::cypress(b, q, rng.range(7.0, 11.0));
                } else if roll < 0.5 - up * 0.3 {
                    kit::juniper(b, q, rng.range(2.0, 4.5), &mut rng);
                } else if roll < 0.6 - up * 0.1 + if grove { 0.2 } else { 0.0 } {
                    // В сердце рощи — сосновый бор: тёмная стена хвои.
                    kit::pine(b, q, rng.range(7.0, 13.0), &mut rng);
                } else {
                    kit::oak(b, q, rng.range(6.0, 10.0), &mut rng);
                }
            }
            // Подлесок: кусты шибляка вокруг деревьев.
            for _ in 0..1 + rng.int(3) {
                let a = rng.range(0.0, TAU);
                let d = rng.range(1.8, 5.0);
                let s = Vec2::new(p.x + a.cos() * d, p.y + a.sin() * d);
                if !blocked(s) {
                    kit::shrub(b, g(s.x, s.y) - Vec3::Y * 0.05, rng.range(0.9, 2.0));
                }
            }
        }
        z += step;
    }
    // Берега Карантинной бухты: хвойный бор стеной по кромке обрывов и валуны у самой воды.
    // Свой счётчик случайных чисел — остальная зелень от этого не сдвигается.
    let mut rng = Rng::new(9127);
    let near_water = |p: Vec2, r: f32| (0..8).any(|k| ground_y(p.x + (k as f32 * TAU / 8.0).cos() * r, p.y + (k as f32 * TAU / 8.0).sin() * r) < WATER_Y);
    let mut z = 140.0;
    while z < 640.0 {
        let mut x = 250.0;
        while x < 540.0 {
            let p = Vec2::new(x + rng.range(-3.0, 3.0), z + rng.range(-3.0, 3.0));
            x += 7.0;
            let (roll, size, yaw, variant) = (rng.f(), rng.f(), rng.range(0.0, TAU), rng.int(64) as u32);
            let y = ground_y(p.x, p.y);
            if y < WATER_Y - 0.3 {
                continue;
            }
            if y < WATER_Y + 1.7 {
                // Полоса прибоя: валуны, поодиночке и кучками.
                if roll < 0.2 && terrain::city_distance(p.x, p.y) > 14.0 && !terrain::port_ground(p.x, p.y) && road_distance(roads, p) > ROAD_W / 2.0 + 1.5 && near_water(p, 4.0) {
                    rock(b, p, 0.7 + size * size * 2.4, &mut rng);
                }
                continue;
            }
            let chance = if near_water(p, 22.0) { 0.7 } else if near_water(p, 48.0) { 0.5 } else if near_water(p, 75.0) { 0.22 } else { 0.0 };
            // На отвесной скале деревья не растут.
            let steep = (ground_y(p.x + 1.5, p.y) - y).abs().max((ground_y(p.x, p.y + 1.5) - y).abs()) > 1.6;
            if roll >= chance || steep || blocked(p) {
                continue;
            }
            b.at(p.x, p.y);
            let q = g(p.x, p.y) - Vec3::Y * 0.15;
            // Каждая четвёртая ель — великан: бор с ровной кромкой издали похож на забор.
            let h = 9.0 + size * 8.5 + if variant % 4 == 0 { 3.0 + size * 5.0 } else { 0.0 };
            if b.plant(PlantKind::Fir, q, h, yaw, variant) {
                b.invisible.push(Aabb::new(q - Vec3::new(0.25, 0.0, 0.25), q + Vec3::new(0.25, h * 0.5, 0.25)));
            }
        }
        z += 7.0;
    }
    // Ёлки на уступах обрывов бухты: невысокие, редко — без них стена через бухту читалась
    // голой лентой, а на референсе лес спускается по скалам к самой воде. Свой счётчик.
    let mut rng = Rng::new(6203);
    let mut z = 140.0;
    while z < 640.0 {
        let mut x = 250.0;
        while x < 540.0 {
            let p = Vec2::new(x + rng.range(-2.5, 2.5), z + rng.range(-2.5, 2.5));
            x += 5.0;
            let (roll, size, yaw, variant) = (rng.f(), rng.f(), rng.range(0.0, TAU), rng.int(64) as u32);
            let y = ground_y(p.x, p.y);
            if y < WATER_Y + 0.5 || !near_water(p, 40.0) || blocked(p) {
                continue;
            }
            // У самой воды, под стеной, — изредка; на уступах стены — гуще.
            let rise = (ground_y(p.x + 1.5, p.y) - y).abs().max((ground_y(p.x, p.y + 1.5) - y).abs());
            let chance = if (1.3..=5.0).contains(&rise) { 0.38 } else if y < WATER_Y + 1.7 { 0.12 } else { 0.0 };
            if roll >= chance {
                continue;
            }
            b.at(p.x, p.y);
            let q = g(p.x, p.y) - Vec3::Y * 0.6;
            b.plant(PlantKind::Fir, q, 4.5 + size * 5.5, yaw, variant);
        }
        z += 5.0;
    }
    // Глыбы у кромки воды в бухте: наполовину в воде, поодиночке и кучками — на референсе берег
    // озера каменистый, а у нас вода встречалась с гладким склоном. Кромку ищем на отрезке в
    // случайную сторону от узла сетки (под обрывом она слишком узкая, чтобы попасть в неё узлом).
    // Свой счётчик.
    let mut rng = Rng::new(6204);
    let level = WATER_Y + 0.1;
    let mut z = 140.0;
    while z < 640.0 {
        let mut x = 250.0;
        while x < 540.0 {
            let p = Vec2::new(x + rng.range(-2.0, 2.0), z + rng.range(-2.0, 2.0));
            x += 4.0;
            let (roll, size, turn) = (rng.f(), rng.f(), rng.range(0.0, TAU));
            let q = p + Vec2::from_angle(turn) * 5.0;
            let ya = ground_y(p.x, p.y) - level;
            if roll > 0.5 || ya * (ground_y(q.x, q.y) - level) >= 0.0 {
                continue;
            }
            let (mut a, mut c) = (p, q);
            for _ in 0..6 {
                let m = (a + c) * 0.5;
                if (ground_y(m.x, m.y) - level) * ya > 0.0 {
                    a = m;
                } else {
                    c = m;
                }
            }
            let s = (a + c) * 0.5;
            if terrain::city_distance(s.x, s.y) < 40.0 || terrain::port_ground(s.x, s.y) || road_distance(roads, s) < ROAD_W / 2.0 + 2.5 || clear.iter().any(|(c, r)| s.distance(*c) < *r) {
                continue;
            }
            // Сканы приземистые (высота — около трети размера), поэтому глыбы крупные и почти не
            // утоплены: иначе над водой остаётся одна макушка.
            b.at(s.x, s.y);
            let big = 1.6 + size * size * 2.6;
            for k in 0..1 + rng.int(3) {
                let off = if k == 0 { Vec2::ZERO } else { Vec2::new(rng.range(-1.0, 1.0), rng.range(-1.0, 1.0)) * big * 0.9 };
                let h = big * if k == 0 { 1.0 } else { rng.range(0.35, 0.7) };
                let q = s + off;
                let c = Vec3::new(q.x, ground_y(q.x, q.y).max(WATER_Y - 0.5) - h * 0.08, q.y);
                b.plant(PlantKind::Rock, c, h, rng.range(0.0, TAU), rng.int(64) as u32);
                if h > 0.7 {
                    let r = h * 0.4;
                    b.invisible.push(Aabb::new(Vec3::new(c.x - r, c.y - 0.3, c.z - r), Vec3::new(c.x + r, c.y + h * 0.3, c.z + r)));
                }
            }
        }
        z += 4.0;
    }
    // На обрыве большие деревья не держатся: их место занимает можжевельник (дубы на отвесной
    // скале издали торчали зелёными шарами на палочках). Счётчик случайных чисел не трогаем.
    for p in b.plants.iter_mut().skip(first_plant) {
        if !matches!(p.kind, PlantKind::Oak | PlantKind::Pine | PlantKind::Cypress) {
            continue;
        }
        let y = ground_y(p.pos.x, p.pos.z);
        let rise = (ground_y(p.pos.x + 1.5, p.pos.z) - y).abs().max((ground_y(p.pos.x, p.pos.z + 1.5) - y).abs()).max((ground_y(p.pos.x - 1.5, p.pos.z) - y).abs()).max((ground_y(p.pos.x, p.pos.z - 1.5) - y).abs());
        if rise > 1.3 {
            p.kind = PlantKind::Juniper;
            p.height = (p.height * 0.35).clamp(1.8, 3.4);
        }
    }
    // Каменные выходы на крутых склонах по всему плато: глыбы и осыпь вместо голой земли.
    // Опять свой счётчик: деревья и кусты остаются на своих местах.
    let mut rng = Rng::new(4471);
    let mut z = -WORLD_HALF + 14.0;
    while z < WORLD_HALF - 14.0 {
        let mut x = -WORLD_HALF + 14.0;
        while x < WORLD_HALF - 14.0 {
            let p = Vec2::new(x + rng.range(-2.6, 2.6), z + rng.range(-2.6, 2.6));
            x += 5.5;
            let (roll, size) = (rng.f(), rng.f());
            let y = ground_y(p.x, p.y);
            let rise = (ground_y(p.x + 1.5, p.y) - y).abs().max((ground_y(p.x, p.y + 1.5) - y).abs());
            if roll > 0.7 || y < WATER_Y + 0.4 || !(0.6..3.2).contains(&rise) || terrain::city_distance(p.x, p.y) < 14.0 || terrain::port_ground(p.x, p.y) || road_distance(roads, p) < ROAD_W / 2.0 + 2.0 || clear.iter().any(|(c, r)| p.distance(*c) < *r) {
                continue;
            }
            rock(b, p, 0.9 + size * size * 2.8, &mut rng);
        }
        z += 5.5;
    }
}

/// Известняковый выход: фотоскан глыбы, наполовину в земле, иногда с камнями поменьше.
fn rock(b: &mut Builder, p: Vec2, size: f32, rng: &mut Rng) {
    let y = ground_y(p.x, p.y);
    b.at(p.x, p.y);
    let n = 1 + rng.int(3);
    for k in 0..n {
        let off = if k == 0 { Vec2::ZERO } else { Vec2::new(rng.range(-1.0, 1.0), rng.range(-1.0, 1.0)) * size * 1.2 };
        let s = size * if k == 0 { 1.0 } else { rng.range(0.3, 0.6) };
        let q = Vec2::new(p.x + off.x, p.y + off.y);
        let c = Vec3::new(q.x, ground_y(q.x, q.y) - s * 0.25, q.y);
        b.plant(PlantKind::Rock, c, s, rng.range(0.0, TAU), rng.int(64) as u32);
        if s > 0.7 {
            let r = s * 0.45;
            b.invisible.push(Aabb::new(Vec3::new(c.x - r, y - 0.3, c.z - r), Vec3::new(c.x + r, c.y + s * 0.6, c.z + r)));
        }
    }
}

// ---------------- кузницы за стенами ----------------

/// Кузница готского селения — на западном краю, подальше от соломенных крыш.
pub fn goth_smithy_rect() -> Rect {
    let c = GOTH_VILLAGE;
    Rect::new(c.x - 38.0, c.z - 7.0, c.x - 29.0, c.z)
}

/// Сыродутный горн готов, рядом с кузницей.
pub fn goth_bloomery_rect() -> Rect {
    let c = GOTH_VILLAGE;
    Rect::new(c.x - 37.0, c.z + 4.5, c.x - 31.0, c.z + 10.0)
}

/// Полевой горн кочевников между юртами.
pub fn steppe_forge_rect() -> Rect {
    let c = STEPPE_CAMP;
    Rect::new(c.x + 3.4, c.z + 4.6, c.x + 8.8, c.z + 8.8)
}

/// Горн аланов внутри кольца повозок.
pub fn alan_forge_rect() -> Rect {
    let c = ALAN_CAMP;
    Rect::new(c.x - 2.6, c.z - 10.4, c.x + 2.6, c.z - 6.6)
}

/// Высота пола площадки кузницы за стенами.
pub fn smith_floor(r: Rect) -> f32 {
    terrace_levels(r.inset(-0.6)).1
}

fn goth_smithy(b: &mut Builder) {
    let r = goth_smithy_rect();
    let y = terrace(b, r.inset(-0.6), Mat::Rubble);
    let (w, d) = (r.w(), r.d());
    b.placed(Vec3::new(r.cx(), y, r.cz()), move |t| {
        let l = Rect::new(-w / 2.0, -d / 2.0, w / 2.0, d / 2.0);
        // Навес на столбах под камышом: в кузнице должно продувать.
        for (x, z) in [(l.x0, l.z0), (l.x1, l.z0), (l.x0, l.z1), (l.x1, l.z1)] {
            t.solid([x - 0.12, 0.0, z - 0.12], [x + 0.12, 2.5, z + 0.12], Mat::Wood);
        }
        thatch_roof(t, l, 2.5, 1.5, true, 0.5, Mat::Wood);
        t.decor([l.x0, 0.0, l.z0], [l.x1, 0.03, l.z1], Mat::Earth);
        kit::forge_set(t, "Готская кузница", Vec3::new(l.x0 + 1.8, 0.0, l.z0 + 2.2), Vec3::X, true);
        kit::woodpile(t, Rect::new(l.x1 - 2.6, l.z1 - 0.9, l.x1 - 0.3, l.z1 - 0.3), 0.9);
    });
    let rb = goth_bloomery_rect();
    let y = terrace(b, rb.inset(-0.6), Mat::Rubble);
    b.placed(Vec3::new(rb.cx(), y, rb.cz()), |t| {
        t.decor([-3.0, 0.0, -2.75], [3.0, 0.03, 2.75], Mat::Earth);
        kit::bloomery(t, "Сыродутный горн готов", Vec3::new(-1.0, 0.0, 0.0), Vec3::X);
    });
}

/// Полевой горн: камни и глина, кожаные мехи, наковальня на колоде.
fn camp_forge(b: &mut Builder, r: Rect, name: &'static str) {
    let y = terrace(b, r.inset(-0.6), Mat::Earth);
    let (w, d) = (r.w(), r.d());
    b.placed(Vec3::new(r.cx(), y, r.cz()), move |t| {
        let l = Rect::new(-w / 2.0, -d / 2.0, w / 2.0, d / 2.0);
        kit::forge_set(t, name, Vec3::new(l.x0 + 1.3, 0.0, l.cz() + 0.15), Vec3::X, true);
    });
}

#[cfg(test)]
mod floor_probe {
    use super::*;

    /// Высоты полов хижин на террасах (для снимков изнутри).
    #[test]
    #[ignore]
    fn print_hut_floors() {
        let c = highlands::sites().camp;
        let hut = Rect::new(c.x - 6.5, c.y - 12.0, c.x + 0.5, c.y - 6.5);
        println!("shep hut {:?} floor {:.2} ground {:.2}", hut, terrace_levels(hut.inset(-1.0)).1, ground_y(hut.cx(), hut.cz()));
        let r = fishing::HUT;
        println!("fish hut {:?} floor {:.2} ground {:.2}", r, terrace_levels(r.inset(-0.8)).1, ground_y(r.cx(), r.cz()));
        let g = GOTH_VILLAGE;
        for (dx, dz) in [(-15.0f32, -11.0f32), (2.0, -17.0)] {
            let p = Vec2::new(g.x + dx, g.z + dz);
            let r = Rect::new(p.x - 3.7, p.y - 3.7, p.x + 3.7, p.y + 3.7);
            println!("goth {p:?} floor {:.2} ground {:.2}", terrace_levels(r.inset(-1.2)).1, ground_y(p.x, p.y));
        }
    }
}

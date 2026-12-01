//! Виноградник клера и давильня усадьбы.
//!
//! Как на Гераклейском полуострове: надел разбит низкими оградами сухой кладки на участки,
//! внутри участка — плантажные стенки из собранного с поля камня, через три метра одна от
//! другой; между стенками — полоса вскопанной земли, по её середине ряд лоз на кольях
//! (кольевая культура: старый корявый штамб, побеги подвязаны к верхушке кола и свисают).
//! У входа в участок — поворотная полоса, по ней носят корзины.
//!
//! Перед усадьбой — давильня: открытый тарапан (давильная площадка, обмазанная цемянкой) со
//! сливом в приёмный чан, под навесом у задней стены — рычажный пресс (длинное бревно в
//! гнезде стены, у свободного конца — винт с каменным грузом) для второго отжима, вкопанные
//! пифосы для молодого вина.
//!
//! Что меняется по времени года (грозди, сусло, выжимки, корзины) и работников рисует
//! клиент (`src/vineyard_client.rs`) по точкам отсюда.

use super::*;

/// Шаг рядов (от стенки до стенки), м.
pub const ROW_PITCH: f32 = 3.0;
/// Шаг лоз в ряду, м.
pub const VINE_STEP: f32 = 1.5;
/// Полуширина полосы между стенками (по ней ходят вдоль ряда).
pub const LANE_HALF: f32 = 1.05;
/// Высота подвязки побегов на модели лозы (как TIE в tools/vegetation/blender_vines.py).
pub const VINE_TIE: f32 = 1.25;
/// Ширина поворотной полосы у входа в участок.
const HEADLAND: f32 = 3.4;

/// Участки (по наружным граням оград), 40 × 28 м.
pub fn plots() -> [Rect; 5] {
    [(-262.0f32, 232.0f32), (-218.0, 232.0), (-174.0, 232.0), (-262.0, 264.0), (-218.0, 264.0)].map(|(x, z)| Rect::new(x, z, x + 40.0, z + 28.0))
}

/// В каком порядке обирают участки: от ближнего к давильне.
const HARVEST_PLOTS: [usize; 5] = [4, 2, 1, 3, 0];

/// Ряд лоз: середина полосы `z`, лозы от восточного края (у поворотной полосы) на запад.
#[derive(Clone, Copy, Debug)]
pub struct VineRow {
    pub plot: usize,
    /// Очередь сбора (0 — первым).
    pub rank: usize,
    pub z: f32,
    /// Первая лоза (у поворотной полосы) и последняя.
    pub x_east: f32,
    pub x_west: f32,
    pub n: usize,
    /// Белый сорт (иначе — чёрный).
    pub white: bool,
}

impl VineRow {
    /// Лоза `k` (от востока).
    pub fn vine_x(&self, k: usize) -> f32 {
        self.x_east - k as f32 * VINE_STEP
    }
    /// Восточный конец ряда на поворотной полосе (куда выносят корзины).
    pub fn head(&self) -> Vec2 {
        Vec2::new(self.x_east + 1.6, self.z)
    }
}

/// Полосы участка: середины по z.
fn lanes(p: &Rect) -> Vec<f32> {
    let inner = p.d() - 0.6;
    let n = ((inner + 0.9) / ROW_PITCH).floor() as usize;
    let used = n as f32 * ROW_PITCH - 0.9;
    let z0 = p.z0 + 0.3 + (inner - used) / 2.0 + LANE_HALF;
    (0..n).map(|k| z0 + k as f32 * ROW_PITCH).collect()
}

/// Все ряды виноградника в порядке сбора: участок за участком, в участке — от входа (юг) вглубь.
pub fn rows() -> Vec<VineRow> {
    let plots = plots();
    let mut out = Vec::new();
    for &pi in &HARVEST_PLOTS {
        let p = plots[pi];
        let x_east = p.x1 - HEADLAND - 0.8;
        let x_west = p.x0 + 1.2;
        let n = ((x_east - x_west) / VINE_STEP).floor() as usize + 1;
        for z in lanes(&p).into_iter().rev() {
            out.push(VineRow { plot: pi, rank: out.len(), z, x_east, x_west: x_east - (n - 1) as f32 * VINE_STEP, n, white: pi % 2 == 1 });
        }
    }
    out
}

/// Проход в ограде участка (юго-восточный угол, к усадьбе): середина прохода.
pub fn plot_gate(pi: usize) -> Vec2 {
    let p = plots()[pi];
    Vec2::new(p.x1 - 2.0, p.z1)
}

/// Поворотная полоса участка: x её середины.
pub fn headland_x(pi: usize) -> f32 {
    plots()[pi].x1 - HEADLAND / 2.0 - 0.3
}

/// Внутри участка земля вскопана — дикая трава не растёт.
pub fn bare(p: Vec2) -> bool {
    plots().iter().any(|r| p.x > r.x0 + 0.35 && p.x < r.x1 - 0.35 && p.y > r.z0 + 0.35 && p.y < r.z1 - 0.35)
}

// ---------------- давильня ----------------

/// Площадка давильни (по краю террасы), перед воротами усадьбы.
pub fn winery_rect() -> Rect {
    Rect::new(-159.0, 280.5, -145.0, 293.5)
}

pub fn winery_floor() -> f32 {
    terrace_levels(winery_rect().inset(-0.6)).1
}

/// Точки давильни для работников и сезонных вещей (мир).
#[derive(Clone, Copy, Debug)]
pub struct Winery {
    pub floor: f32,
    /// Давильная площадка: внутренний прямоугольник, высота пола внутри.
    pub tread: Rect,
    pub tread_y: f32,
    /// Приёмный чан: середина дна и полуразмер внутри, высота края.
    pub vat: Vec3,
    pub vat_half: f32,
    pub vat_rim: f32,
    /// Ложе пресса (середина, верх), свободный конец бревна (винт) и груз.
    pub press_bed: Vec3,
    pub screw: Vec3,
    /// Где носильщик высыпает корзину в тарапан (стоит у края, лицом к нему).
    pub dump: Vec3,
    /// Где стоят и обедают в тени навеса.
    pub shade: Vec3,
    /// Ворота усадьбы (с северной стороны двора).
    pub yard_gate: Vec3,
    /// Вкопанные пифосы (середина горла).
    pub pithoi: [Vec3; 6],
    /// Куда составляют пустые корзины.
    pub baskets: Vec3,
}

pub fn winery() -> Winery {
    let r = winery_rect();
    let y = winery_floor();
    let o = Vec3::new(r.x0, y, r.z0);
    let tr = Rect::new(r.x0 + 1.25, r.z0 + 7.45, r.x0 + 5.15, r.z0 + 11.35);
    let pithoi = std::array::from_fn(|k| o + Vec3::new(9.6 + (k % 3) as f32 * 1.5, 0.75, 8.2 + (k / 3) as f32 * 2.0));
    let yard = super::kleros_yard();
    Winery {
        floor: y,
        tread: tr,
        tread_y: y + 0.8,
        vat: o + Vec3::new(6.8, 0.12, 9.4),
        vat_half: 0.75,
        vat_rim: y + 0.95,
        press_bed: o + Vec3::new(7.0, 0.55, 3.1),
        screw: o + Vec3::new(12.6, 0.0, 3.1),
        dump: o + Vec3::new(3.2, 0.0, 12.15),
        shade: o + Vec3::new(4.0, 0.0, 1.6),
        yard_gate: Vec3::new(yard.x0 + 14.0, super::kleros_floor(), yard.z0 - 0.8),
        pithoi,
        baskets: o + Vec3::new(1.0, 0.0, 12.4),
    }
}

// ---------------- постройка ----------------

/// Виноградник: ограды, плантажные стенки, вскопанная земля, лозы на кольях.
pub(in crate::level) fn vineyard(b: &mut Builder) {
    let mut rng = Rng::new(2051);
    let rows = rows();
    for (pi, p) in plots().iter().enumerate() {
        b.at(p.cx(), p.cz());
        // Ограда сухой кладки; проход — в юго-восточном углу (к усадьбе).
        dry_wall(b, Vec2::new(p.x0, p.z0), Vec2::new(p.x1, p.z0), 0.78, pi as u32 * 10);
        dry_wall(b, Vec2::new(p.x0, p.z1), Vec2::new(p.x1 - 4.0, p.z1), 0.78, pi as u32 * 10 + 1);
        dry_wall(b, Vec2::new(p.x0, p.z0), Vec2::new(p.x0, p.z1), 0.78, pi as u32 * 10 + 2);
        dry_wall(b, Vec2::new(p.x1, p.z0), Vec2::new(p.x1, p.z1), 0.78, pi as u32 * 10 + 3);
        tilled(b, p.inset(0.3), pi as u32);
        // Плантажные стенки между полосами (низкие, из камня с поля).
        let lz = lanes(p);
        for w in lz.windows(2) {
            let z = (w[0] + w[1]) / 2.0;
            stone_bank(b, Vec2::new(p.x0 + 0.3, z), Vec2::new(p.x1 - HEADLAND, z), 0.44, 0.16, 0.3, true, pi as u32 * 100 + (z * 3.0) as u32);
        }
        // Лозы.
        for row in rows.iter().filter(|r| r.plot == pi) {
            for k in 0..row.n {
                let roll = rng.f();
                // Изредка — пропуск (лоза засохла) или молодая лоза на месте старой.
                if roll < 0.025 {
                    continue;
                }
                let young = roll > 0.95;
                let x = row.vine_x(k) + rng.range(-0.08, 0.08);
                let z = row.z + rng.range(-0.07, 0.07);
                let scale = if young { rng.range(0.62, 0.72) } else { rng.range(0.92, 1.06) };
                let model = rng.int(3) as u32;
                let yaw = rng.range(0.0, TAU);
                vine(b, Vec2::new(x, z), scale, yaw, model, row.white, row.rank.min(254) as u32, k as u32, row.n as u32);
            }
        }
    }
}

/// Лоза на колу: кол из жерди и куст-модель (`PlantKind::Vine`, `height` — масштаб модели).
/// `rank`/`k`/`n` — очередь сбора (ряд, лоза в ряду, лоз в ряду); 255 — не на клере.
#[allow(clippy::too_many_arguments)]
pub(in crate::level) fn vine(b: &mut Builder, at: Vec2, scale: f32, yaw: f32, model: u32, white: bool, rank: u32, k: u32, n: u32) {
    let base = Vec3::new(at.x, terrain::mesh_y(at.x, at.y), at.y);
    vine_at(b, base, scale, yaw, model, white, rank, k, n);
}

/// То же с готовой точкой основания (во дворах — на полу).
#[allow(clippy::too_many_arguments)]
pub(in crate::level) fn vine_at(b: &mut Builder, base: Vec3, scale: f32, yaw: f32, model: u32, white: bool, rank: u32, k: u32, n: u32) {
    let top = VINE_TIE * scale + 0.1;
    let lean = Vec3::new(((base.x * 7.1).sin()) * 0.03, 0.0, ((base.z * 5.3).cos()) * 0.03);
    kit::log(b, base - Vec3::Y * 0.3, base + Vec3::Y * top + lean, 0.03, 0.024, (base.x * 13.0 + base.z * 7.0) as i32 as u32);
    kit::hidden(b, base + Vec3::new(-0.05, 0.0, -0.05), base + Vec3::new(0.05, top, 0.05));
    let variant = (model & 3) | if white { 4 } else { 0 } | (rank.min(255) << 8) | (k.min(255) << 16) | (n.min(255) << 24);
    b.plant(PlantKind::Vine, base - Vec3::Y * 0.04, scale, yaw, variant);
}

/// Вскопанная земля участка: плитки по рельефу нарисованной земли, чуть над ней.
fn tilled(b: &mut Builder, r: Rect, seed: u32) {
    let step = 2.0;
    let nx = (r.w() / step).ceil() as usize;
    let nz = (r.d() / step).ceil() as usize;
    let at = |i: usize, j: usize| {
        let x = (r.x0 + i as f32 * r.w() / nx as f32).min(r.x1);
        let z = (r.z0 + j as f32 * r.d() / nz as f32).min(r.z1);
        Vec3::new(x, terrain::mesh_y(x, z) + 0.045, z)
    };
    let _ = seed;
    let m = b.mesh(Mat::Earth);
    for j in 0..nz {
        for i in 0..nx {
            m.quad([at(i, j), at(i + 1, j), at(i + 1, j + 1), at(i, j + 1)], Vec3::Y);
        }
    }
}

/// Ограда сухой кладки по рельефу: коллизия — коробками по 4 м (как `low_wall`), вид —
/// бугристый вал из камня с неровным верхом.
fn dry_wall(b: &mut Builder, a: Vec2, c: Vec2, h: f32, seed: u32) {
    let len = a.distance(c);
    let n = (len / 4.0).ceil() as usize;
    for k in 0..n {
        let p0 = a + (c - a) * (k as f32 / n as f32);
        let p1 = a + (c - a) * ((k + 1) as f32 / n as f32);
        let y0 = ground_y(p0.x, p0.y).min(ground_y(p1.x, p1.y));
        let y1 = ground_y(p0.x, p0.y).max(ground_y(p1.x, p1.y));
        let (min, max) = (p0.min(p1) - Vec2::splat(0.3), p0.max(p1) + Vec2::splat(0.3));
        kit::hidden(b, Vec3::new(min.x, y0 - 0.4, min.y), Vec3::new(max.x, y1 + h - 0.1, max.y));
    }
    stone_bank(b, a, c, 0.4, 0.27, h, false, seed);
}

/// Бугристый вал из камня от `a` до `c` по земле: сечение — трапеция со скруглённым верхом,
/// поверхность в буграх-камнях (шум по длине и по сечению). `solid` — ставит коллизию.
#[allow(clippy::too_many_arguments)]
fn stone_bank(b: &mut Builder, a: Vec2, c: Vec2, base_half: f32, top_half: f32, h: f32, solid: bool, seed: u32) {
    let len = a.distance(c);
    if len < 0.5 {
        return;
    }
    let dir = (c - a) / len;
    let side = Vec2::new(-dir.y, dir.x);
    let mut rng = Rng::new(seed.wrapping_mul(31).wrapping_add(7));
    let step = 0.3;
    let n = (len / step).ceil() as usize;
    // Сечение: (поперёк, вверх) от низа слева через верх до низа справа.
    let prof: [(f32, f32); 7] = [
        (-base_half - 0.04, -0.12),
        (-base_half, 0.18 * h),
        (-top_half - (base_half - top_half) * 0.25, 0.78 * h),
        (0.0, h),
        (top_half + (base_half - top_half) * 0.25, 0.78 * h),
        (base_half, 0.18 * h),
        (base_half + 0.04, -0.12),
    ];
    // Камни: бугры по длине со своим размером; шум — от номера камня и точки сечения.
    let stones: Vec<(f32, f32)> = {
        let mut v = Vec::new();
        let mut s = 0.0;
        while s < len + 0.5 {
            let size = rng.range(0.22, 0.5);
            v.push((s + size / 2.0, rng.range(0.6, 1.0)));
            s += size;
        }
        v
    };
    let bump = |s: f32, j: usize, rng_h: f32| -> f32 {
        // Ближний камень и его выпуклость.
        let k = stones.partition_point(|st| st.0 < s).min(stones.len() - 1);
        let (cs, amp) = stones[k];
        let prev = stones[k.saturating_sub(1)].0;
        let width = ((cs - prev).abs()).max(0.2);
        let t = ((s - cs) / width * 2.0).clamp(-1.0, 1.0);
        let round = (1.0 - t * t).max(0.0).sqrt();
        let jitter = ((s * 9.7 + j as f32 * 2.3 + rng_h).sin() * 0.5 + 0.5) * 0.35;
        (round * 0.75 + jitter) * amp
    };
    let seed_f = rng.range(0.0, 100.0);
    let mut grid: Vec<Vec3> = Vec::with_capacity((n + 1) * prof.len());
    for i in 0..=n {
        let s = (i as f32 * step).min(len);
        let p = a + dir * s;
        let ground = terrain::mesh_y(p.x, p.y);
        // Концы вала — ниже и уже (камень осыпается).
        let end = ((s.min(len - s)) / 0.6).clamp(0.55, 1.0);
        for (j, &(u, v)) in prof.iter().enumerate() {
            let k = bump(s, j, seed_f);
            let out = if j == 0 || j == prof.len() - 1 { 0.0 } else { 0.07 * k };
            let up = if (2..=4).contains(&j) { 0.09 * k * h / 0.8 + 0.02 } else { 0.0 };
            let uu = u * (0.85 + 0.15 * end) + u.signum() * out;
            let vv = if v < 0.0 { v } else { v * end + up };
            let q = p + side * uu;
            // Верх вала — не ниже земли под самой точкой: поперёк склона земля выше середины,
            // и дёрн проступал сквозь верх вала.
            let g = if (2..=4).contains(&j) {
                // и между соседними сечениями (земля там бывает выпуклой).
                let half = dir * (step * 0.5);
                [q, q + half, q - half].iter().fold(ground, |m, r| m.max(terrain::mesh_y(r.x, r.y)))
            } else {
                ground
            };
            grid.push(Vec3::new(q.x, g + vv, q.y));
        }
    }
    let w = prof.len();
    let m = b.mesh(Mat::Rubble);
    let mut idx = vec![0u32; grid.len()];
    for i in 0..=n {
        for j in 0..w {
            let at = |ii: usize, jj: usize| grid[ii.min(n) * w + jj.min(w - 1)];
            let along = at(i + 1, j) - at(i.saturating_sub(1), j);
            let across = at(i, j + 1) - at(i, j.saturating_sub(1));
            let mut nrm = across.cross(along).normalize_or(Vec3::Y);
            if nrm.y < -0.2 {
                nrm = -nrm;
            }
            let p = grid[i * w + j];
            idx[i * w + j] = m.vert(p, nrm, Vec2::new(i as f32 * step, j as f32 * 0.3));
        }
    }
    for i in 0..n {
        for j in 0..w - 1 {
            let (a0, a1, b0, b1) = (idx[i * w + j], idx[i * w + j + 1], idx[(i + 1) * w + j], idx[(i + 1) * w + j + 1]);
            m.index_tri(a0, a1, b1);
            m.index_tri(a0, b1, b0);
        }
    }
    // Торцы — крышки из сечения (у осыпи их почти не видно, но без них вал пустой изнутри).
    for (i, flip) in [(0usize, true), (n, false)] {
        let c0 = grid[i * w + w / 2] - Vec3::Y * h * 0.5;
        let nrm = if flip { -Vec3::new(dir.x, 0.0, dir.y) } else { Vec3::new(dir.x, 0.0, dir.y) };
        let cv = m.vert(c0, nrm, Vec2::ZERO);
        let ring: Vec<u32> = (0..w).map(|j| m.vert(grid[i * w + j], nrm, Vec2::new(j as f32 * 0.3, 0.0))).collect();
        for j in 0..w - 1 {
            if flip {
                m.index_tri(cv, ring[j], ring[j + 1]);
            } else {
                m.index_tri(cv, ring[j + 1], ring[j]);
            }
        }
    }
    if solid {
        let segs = (len / 4.0).ceil() as usize;
        for k in 0..segs {
            let p0 = a + dir * (len * k as f32 / segs as f32);
            let p1 = a + dir * (len * (k + 1) as f32 / segs as f32);
            let y = ground_y(p0.x, p0.y).max(ground_y(p1.x, p1.y));
            let (lo, hi) = (p0.min(p1) - Vec2::splat(base_half * 0.7), p0.max(p1) + Vec2::splat(base_half * 0.7));
            kit::hidden(b, Vec3::new(lo.x, y - 0.5, lo.y), Vec3::new(hi.x, y + h * 0.8, hi.y));
        }
    }
}

/// Давильня перед усадьбой.
pub(in crate::level) fn winery_build(b: &mut Builder) {
    let r = winery_rect();
    let y = terrace(b, r.inset(-0.6), Mat::Rubble);
    b.placed(Vec3::new(r.x0, y, r.z0), |t| {
        let (w, d) = (r.w(), r.d());
        // Задняя стена (север) и западная — под навесом; в задней стене — гнездо бревна пресса.
        kit::wall_x(t, 0.0, w, 0.3, 0.6, 2.9, &[], Mat::Rubble);
        kit::wall_z(t, 0.6, 6.4, 0.3, 0.6, 2.9, &[], Mat::Rubble);
        // Навес на столбах.
        let roof = Rect::new(0.0, 0.0, w, 6.4);
        kit::lean_roof(t, roof, kit::Side::N, 3.25, 2.55, 0.45);
        for (k, x) in [3.6f32, 7.2, 10.6, w - 0.35].into_iter().enumerate() {
            let p = Vec3::new(x, 0.0, 6.15);
            kit::log(t, p - Vec3::Y * 0.1, p + Vec3::Y * 2.62, 0.12, 0.1, 700 + k as u32);
            kit::hidden(t, p - Vec3::new(0.13, 0.0, 0.13), p + Vec3::new(0.13, 2.6, 0.13));
        }
        // Обвязка навеса: прогон по столбам.
        kit::log(t, Vec3::new(0.6, 2.62, 6.15), Vec3::new(w - 0.2, 2.62, 6.15), 0.11, 0.1, 710);
        kit::wall_z(t, 0.6, 6.4, w - 0.3, 0.6, 1.0, &[], Mat::Rubble);

        press(t);
        tarapan(t);
        // Вкопанные пифосы: торчат горла с каменными крышками (одна сдвинута — вино пробуют).
        for k in 0..6 {
            let p = Vec3::new(9.6 + (k % 3) as f32 * 1.5, 0.0, 8.2 + (k / 3) as f32 * 2.0);
            kit::pithos(t, p, 1.55, 1.3);
            let lid = p + Vec3::new(if k == 4 { 0.22 } else { 0.0 }, 0.27, if k == 4 { 0.1 } else { 0.0 });
            t.mesh(Mat::Limestone).lathe(lid, &[(0.0, 0.0), (0.3, 0.0), (0.3, 0.05), (0.26, 0.075), (0.06, 0.09), (0.05, 0.14), (0.0, 0.14)], 14);
            kit::hidden(t, p + Vec3::new(-0.32, 0.0, -0.32), p + Vec3::new(0.32, 0.35, 0.32));
        }
        // Утоптанная площадка вокруг пифосов — плиты.
        t.decor([8.6, 0.0, 7.2], [13.6, 0.025, 11.2], Mat::Paving);
        // Амфоры для вывоза — лёжа у задней стены и стоя в углу.
        for k in 0..5 {
            kit::amphora_lying(t, Vec3::new(1.2 + k as f32 * 0.52, 0.18, 0.95), false, 1.0);
        }
        for k in 0..4 {
            kit::amphora(t, Vec3::new(1.0 + (k % 2) as f32 * 0.42, 0.0, 1.8 + (k / 2) as f32 * 0.42), 1.0, 1);
        }
        kit::hidden(t, Vec3::new(0.6, 0.0, 0.6), Vec3::new(3.9, 0.7, 2.3));
        // Стопка пустых корзин для сбора у тарапана.
        for k in 0..3 {
            let p = Vec3::new(1.0 + k as f32 * 0.62, 0.0, d - 0.65);
            for s in 0..(3 - k) {
                let q = p + Vec3::Y * (s as f32 * 0.3);
                t.mesh(Mat::Wicker).lathe(q, &[(0.0, 0.0), (0.2, 0.0), (0.27, 0.36), (0.28, 0.4), (0.25, 0.4), (0.2, 0.06), (0.0, 0.06)], 12);
            }
        }
        kit::hidden(t, Vec3::new(0.7, 0.0, d - 0.95), Vec3::new(2.5, 0.9, d - 0.35));
    });
}

/// Рычажный пресс: бревно одним концом в гнезде задней стены, над круглым ложем, на
/// свободном конце — деревянный винт, ввёрнутый в каменный груз; вращают винт за ворот.
fn press(t: &mut Builder) {
    let z = 3.1;
    // Ложе: круглая плита на цоколе, с желобом по краю и носиком в чанок.
    let bed = Vec3::new(7.0, 0.0, z);
    t.mesh(Mat::Limestone).lathe(bed, &[(0.0, 0.42), (1.0, 0.42), (1.0, 0.5), (0.92, 0.5), (0.9, 0.46), (0.84, 0.46), (0.82, 0.55), (0.0, 0.55)], 24);
    t.mesh(Mat::Rubble).lathe(bed, &[(1.02, 0.0), (1.02, 0.42), (0.0, 0.42)], 18);
    kit::hidden(t, bed - Vec3::new(1.0, 0.0, 1.0), bed + Vec3::new(1.0, 0.55, 1.0));
    t.mesh(Mat::Limestone).cuboid(bed + Vec3::new(-0.08, 0.36, 0.95), bed + Vec3::new(0.08, 0.46, 1.3));
    let cup = bed + Vec3::new(0.0, 0.0, 1.62);
    t.mesh(Mat::Signinum).lathe(cup, &[(0.0, 0.05), (0.3, 0.05), (0.34, 0.36), (0.4, 0.4), (0.36, 0.4), (0.3, 0.1), (0.0, 0.1)], 14);
    t.mesh(Mat::Coals).disc(cup + Vec3::Y * 0.12, 0.29, 12, true);
    kit::hidden(t, cup - Vec3::new(0.4, 0.0, 0.4), cup + Vec3::new(0.4, 0.4, 0.4));
    // Бревно: из гнезда в стене через ложе к винту.
    let a = Vec3::new(0.35, 1.55, z);
    let c = Vec3::new(12.9, 1.15, z);
    kit::log(t, a, c, 0.19, 0.16, 733);
    kit::hidden(t, Vec3::new(0.6, 1.0, z - 0.2), Vec3::new(13.0, 1.75, z + 0.2));
    // Пара стоек у стены держит бревно (в пазу между ними).
    for dz in [-0.32f32, 0.32] {
        let p = Vec3::new(1.15, 0.0, z + dz);
        kit::log(t, p - Vec3::Y * 0.1, p + Vec3::Y * 2.5, 0.13, 0.11, 740 + (dz > 0.0) as u32);
        kit::hidden(t, p - Vec3::new(0.14, 0.0, 0.14), p + Vec3::new(0.14, 2.5, 0.14));
    }
    kit::log(t, Vec3::new(1.15, 2.45, z - 0.5), Vec3::new(1.15, 2.45, z + 0.5), 0.09, 0.09, 742);
    // Каменный груз (тёсаный, с пазами-«ласточкиными хвостами») и винт через конец бревна.
    let wgt = Vec3::new(12.6, 0.0, z);
    t.solid((wgt - Vec3::new(0.48, 0.0, 0.42)).to_array(), (wgt + Vec3::new(0.48, 0.72, 0.42)).to_array(), Mat::Limestone);
    let m = t.mesh(Mat::Timber);
    m.lathe(wgt + Vec3::Y * 0.72, &[(0.11, 0.0), (0.11, 2.05), (0.0, 2.05)], 12);
    // Резьба винта — витки (кольца со сдвигом).
    for k in 0..12 {
        let y = 0.85 + k as f32 * 0.1;
        m.lathe(wgt + Vec3::Y * y, &[(0.11, 0.0), (0.135, 0.03), (0.11, 0.06)], 12);
    }
    // Ворот — поперечина через винт выше бревна.
    kit::log(t, wgt + Vec3::new(-0.7, 1.62, 0.0), wgt + Vec3::new(0.7, 1.62, 0.0), 0.04, 0.04, 745);
}

/// Тарапан: давильная площадка (кладка, сверху цемянка, бортик), слив в приёмный чан;
/// с юга — две ступени, по ним поднимаются давильщики и носильщики с корзинами.
fn tarapan(t: &mut Builder) {
    let r = Rect::new(1.0, 7.2, 5.4, 11.6);
    let h = 0.8;
    t.solid([r.x0, 0.0, r.z0], [r.x1, h, r.z1], Mat::Rubble);
    // Пол из цемянки и бортик по краю.
    t.decor([r.x0 + 0.25, h, r.z0 + 0.25], [r.x1 - 0.25, h + 0.02, r.z1 - 0.25], Mat::Signinum);
    t.solid([r.x0, h, r.z0], [r.x1, h + 0.3, r.z0 + 0.25], Mat::Signinum);
    t.solid([r.x0, h, r.z1 - 0.25], [r.x1, h + 0.3, r.z1], Mat::Signinum);
    t.solid([r.x0, h, r.z0 + 0.25], [r.x0 + 0.25, h + 0.3, r.z1 - 0.25], Mat::Signinum);
    t.solid([r.x1 - 0.25, h, r.z0 + 0.25], [r.x1, h + 0.3, r.z1 - 0.25], Mat::Signinum);
    // Ступени с юга.
    t.solid([2.2, 0.0, r.z1], [4.2, 0.27, r.z1 + 0.32], Mat::Limestone);
    t.solid([2.2, 0.0, r.z1], [4.2, 0.54, r.z1 + 0.16], Mat::Limestone);
    // Слив: носик из камня через бортик в чан.
    let cz = r.cz();
    t.mesh(Mat::Limestone).cuboid(Vec3::new(r.x1 - 0.1, h + 0.04, cz - 0.1), Vec3::new(r.x1 + 0.4, h + 0.11, cz + 0.1));
    t.mesh(Mat::Signinum).cuboid(Vec3::new(r.x1 - 0.1, h + 0.11, cz - 0.1), Vec3::new(r.x1 + 0.4, h + 0.13, cz - 0.07));
    t.mesh(Mat::Signinum).cuboid(Vec3::new(r.x1 - 0.1, h + 0.11, cz + 0.07), Vec3::new(r.x1 + 0.4, h + 0.13, cz + 0.1));
    // Приёмный чан: стенки из цемянки, тёмное дно.
    let v = Vec3::new(6.8, 0.0, 9.4);
    let (hw, wall, top) = (0.75, 0.22, 0.95);
    t.solid([v.x - hw - wall, 0.0, v.z - hw - wall], [v.x + hw + wall, top, v.z - hw], Mat::Signinum);
    t.solid([v.x - hw - wall, 0.0, v.z + hw], [v.x + hw + wall, top, v.z + hw + wall], Mat::Signinum);
    t.solid([v.x - hw - wall, 0.0, v.z - hw], [v.x - hw, top, v.z + hw], Mat::Signinum);
    t.solid([v.x + hw, 0.0, v.z - hw], [v.x + hw + wall, top, v.z + hw], Mat::Signinum);
    t.decor([v.x - hw, 0.0, v.z - hw], [v.x + hw, 0.1, v.z + hw], Mat::Signinum);
    t.mesh(Mat::Coals).quad(
        [Vec3::new(v.x - hw, 0.105, v.z - hw), Vec3::new(v.x + hw, 0.105, v.z - hw), Vec3::new(v.x + hw, 0.105, v.z + hw), Vec3::new(v.x - hw, 0.105, v.z + hw)],
        Vec3::Y,
    );
    // Черпак на борту чана.
    t.mesh(Mat::Ceramic).lathe(Vec3::new(v.x + 0.55, top, v.z - hw - 0.11), &[(0.0, 0.0), (0.07, 0.0), (0.09, 0.08), (0.08, 0.1), (0.0, 0.03)], 10);
}

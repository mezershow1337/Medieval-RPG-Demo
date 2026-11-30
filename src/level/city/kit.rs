//! Строительный набор Херсонеса: стены с проёмами, черепичные крыши, лестницы,
//! утварь (амфоры, пифосы, столы, ложа), деревья.

use super::super::geom::{self, MeshBuilder, WallFrame, arch_height};
use super::super::{Builder, DoorSpec, Mat, PlantKind};
use crate::collision::Aabb;
use bevy::prelude::*;
use std::f32::consts::{FRAC_PI_2, TAU};

/// Простой детерминированный генератор случайных чисел (одинаково на сервере и клиенте).
#[derive(Clone)]
pub struct Rng(u32);

impl Rng {
    pub fn new(seed: u32) -> Self {
        let mut r = Rng(seed.wrapping_mul(2654435761).wrapping_add(0x9E3779B9));
        r.f();
        r
    }
    pub fn f(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 >> 8) as f32 / (1u32 << 24) as f32
    }
    pub fn range(&mut self, a: f32, b: f32) -> f32 {
        a + (b - a) * self.f()
    }
    pub fn chance(&mut self, p: f32) -> bool {
        self.f() < p
    }
    pub fn int(&mut self, n: usize) -> usize {
        ((self.f() * n as f32) as usize).min(n.saturating_sub(1))
    }
}

/// Прямоугольник на плане (X, Z).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x0: f32,
    pub z0: f32,
    pub x1: f32,
    pub z1: f32,
}

impl Rect {
    pub const fn new(x0: f32, z0: f32, x1: f32, z1: f32) -> Self {
        Rect { x0, z0, x1, z1 }
    }
    pub fn w(&self) -> f32 {
        self.x1 - self.x0
    }
    pub fn d(&self) -> f32 {
        self.z1 - self.z0
    }
    pub fn cx(&self) -> f32 {
        (self.x0 + self.x1) / 2.0
    }
    pub fn cz(&self) -> f32 {
        (self.z0 + self.z1) / 2.0
    }
    pub fn center(&self, y: f32) -> Vec3 {
        Vec3::new(self.cx(), y, self.cz())
    }
    pub fn inset(&self, m: f32) -> Rect {
        Rect::new(self.x0 + m, self.z0 + m, self.x1 - m, self.z1 - m)
    }
    pub fn union(&self, o: &Rect) -> Rect {
        Rect::new(self.x0.min(o.x0), self.z0.min(o.z0), self.x1.max(o.x1), self.z1.max(o.z1))
    }
    pub fn min3(&self, y: f32) -> Vec3 {
        Vec3::new(self.x0, y, self.z0)
    }
    pub fn max3(&self, y: f32) -> Vec3 {
        Vec3::new(self.x1, y, self.z1)
    }
}

/// Проём в стене.
#[derive(Clone, Copy, Debug)]
pub enum Op {
    /// Дверь с деревянной перемычкой: центр `s`, ширина `w`, высота `h`.
    Door { s: f32, w: f32, h: f32 },
    /// Окно: подоконник `sill`, верх `top`. С деревянной решёткой; не проходимо.
    Window { s: f32, w: f32, sill: f32, top: f32 },
    /// Полукруглая арка (проход): пята арки на высоте `spring`.
    Arch { s: f32, w: f32, spring: f32 },
    /// Дверь на верхний этаж: проём от `sill` до `top` (с дверью).
    Upper { s: f32, w: f32, sill: f32, top: f32 },
}

impl Op {
    /// Просвет проёма по высоте (от и до) в стене от `y0` до `y1`.
    fn gap(&self, y0: f32, y1: f32) -> (f32, f32) {
        match *self {
            Op::Door { h, .. } => (y0, (y0 + h).min(y1)),
            Op::Window { sill, top, .. } | Op::Upper { sill, top, .. } => ((y0 + sill).min(y1), (y0 + top).min(y1)),
            Op::Arch { w, spring, .. } => (y0, (y0 + spring + w / 2.0).min(y1)),
        }
    }
    fn s(&self) -> f32 {
        match *self {
            Op::Door { s, .. } | Op::Window { s, .. } | Op::Arch { s, .. } | Op::Upper { s, .. } => s,
        }
    }
    fn w(&self) -> f32 {
        match *self {
            Op::Door { w, .. } | Op::Window { w, .. } | Op::Arch { w, .. } | Op::Upper { w, .. } => w,
        }
    }
}

pub fn fx() -> WallFrame {
    WallFrame { along_x: true }
}
pub fn fz() -> WallFrame {
    WallFrame { along_x: false }
}

/// Стена от `s0` до `s1` (толщина `d0..d1`, высота `y0..y1`) с проёмами.
/// `trim` — материал откосов и перемычек каменных проёмов (обычно известняк).
pub fn wall(b: &mut Builder, f: WallFrame, s0: f32, s1: f32, d0: f32, d1: f32, y0: f32, y1: f32, ops: &[Op], mat: Mat, trim: Mat) {
    let mut ops: Vec<Op> = ops.iter().copied().filter(|o| o.s() > s0 && o.s() < s1).collect();
    ops.sort_by(|a, b| a.s().total_cmp(&b.s()));
    let mut cursor = s0;
    let dm = (d0 + d1) / 2.0;
    let mut i = 0;
    while i < ops.len() {
        // Проёмы, стоящие друг над другом (дверь внизу, окно второго этажа над ней), — одной группой.
        let mut group = vec![ops[i]];
        let (mut gl, mut gr) = (ops[i].s() - ops[i].w() / 2.0, ops[i].s() + ops[i].w() / 2.0);
        while i + 1 < ops.len() && ops[i + 1].s() - ops[i + 1].w() / 2.0 < gr {
            i += 1;
            let o = ops[i];
            gl = gl.min(o.s() - o.w() / 2.0);
            gr = gr.max(o.s() + o.w() / 2.0);
            group.push(o);
        }
        i += 1;
        b.solid_v(f.bounds((cursor, gl), (y0, y1), (d0, d1)), mat);
        socle(b, f, cursor, gl, y0, d0, d1, mat);
        if group.iter().all(|o| matches!(o, Op::Window { .. })) {
            socle(b, f, gl, gr, y0, d0, d1, mat);
        }
        if group.len() == 1 {
            opening(b, f, group[0], gl, gr, y0, y1, d0, d1, dm, mat, trim);
        } else {
            // Сплошная кладка между просветами, обрамления — от каждого проёма.
            let mut gaps: Vec<(f32, f32)> = group.iter().map(|o| o.gap(y0, y1)).collect();
            gaps.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut y = y0;
            for (lo, hi) in gaps {
                b.solid_v(f.bounds((gl, gr), (y, lo), (d0, d1)), mat);
                y = y.max(hi);
            }
            b.solid_v(f.bounds((gl, gr), (y, y1), (d0, d1)), mat);
            for o in group {
                let (l, r) = (o.s() - o.w() / 2.0, o.s() + o.w() / 2.0);
                let n = b.blocks.len();
                opening(b, f, o, l, r, y0, y1, d0, d1, dm, mat, trim);
                // Кладку вокруг уже положили выше.
                let mut k = n;
                while k < b.blocks.len() {
                    if b.blocks[k].solid {
                        b.blocks.remove(k);
                    } else {
                        k += 1;
                    }
                }
            }
        }
        cursor = gr;
    }
    b.solid_v(f.bounds((cursor, s1), (y0, y1), (d0, d1)), mat);
    socle(b, f, cursor, s1, y0, d0, d1, mat);
}

/// Цоколь: ряд тёсаных известняковых блоков у земли, чуть шире кладки стены
/// (так строили в Херсонесе: бут на глине стоит на цоколе из тёсаного камня).
fn socle(b: &mut Builder, f: WallFrame, s0: f32, s1: f32, y0: f32, d0: f32, d1: f32, mat: Mat) {
    if s1 - s0 < 0.05 || y0.abs() > 0.3 || !(mat.plastered() || matches!(mat, Mat::Rubble | Mat::OpusMixtum | Mat::Signinum)) {
        return;
    }
    let (a, c) = f.bounds((s0, s1), (y0 - 0.15, y0 + 0.42), (d0 - 0.05, d1 + 0.05));
    // Как у угловых камней: у соседних домов цоколи общей стены совпадают гранями.
    let keep = b.variant;
    b.variant = 0;
    b.mesh(Mat::Limestone).cuboid(a, c);
    b.variant = keep;
}

/// Один проём: кладка над и под ним, обрамление, решётка, дверь.
fn opening(b: &mut Builder, f: WallFrame, o: Op, l: f32, r: f32, y0: f32, y1: f32, d0: f32, d1: f32, dm: f32, mat: Mat, trim: Mat) {
    match o {
        Op::Door { h, w, .. } => {
            let top = (y0 + h).min(y1);
            // Створка: двустворчатые ворота и ставни лавок (широкие — открыты днём).
            b.door(DoorSpec { center: f.p(o.s(), y0, dm), along_x: f.along_x, width: w, height: top - y0, wall_t: d1 - d0, double: w > 1.9, open: w > 2.5, gate: None, flip: false });
            b.solid_v(f.bounds((l, r), (top, y1), (d0, d1)), mat);
            // Деревянная перемычка и каменные откосы.
            let (a, c) = f.bounds((l - 0.25, r + 0.25), (top - 0.02, top + 0.22), (d0 - 0.03, d1 + 0.03));
            b.mesh(Mat::Wood).cuboid(a, c);
            for s in [l, r] {
                let (a, c) = f.bounds((s - 0.16, s + 0.16), (y0, top), (d0 - 0.02, d1 + 0.02));
                b.mesh(trim).cuboid(a, c);
            }
            // Порог.
            let (a, c) = f.bounds((l, r), (y0, y0 + 0.06), (d0, d1));
            b.mesh(trim).cuboid(a, c);
        }
        Op::Window { sill, top, .. } => {
            let (sill, top) = ((y0 + sill).min(y1), (y0 + top).min(y1));
            b.solid_v(f.bounds((l, r), (y0, sill), (d0, d1)), mat);
            b.solid_v(f.bounds((l, r), (top, y1), (d0, d1)), mat);
            let (a, c) = f.bounds((l - 0.12, r + 0.12), (sill - 0.08, sill), (d0 - 0.06, d1 + 0.06));
            b.mesh(trim).cuboid(a, c);
            let (a, c) = f.bounds((l - 0.15, r + 0.15), (top, top + 0.16), (d0 - 0.03, d1 + 0.03));
            b.mesh(Mat::Wood).cuboid(a, c);
            // Каменные откосы по бокам проёма (как у дверей), чуть выступают из стены.
            for sd in [l, r] {
                let (a, c) = f.bounds((sd - 0.1, sd + 0.1), (sill, top), (d0 - 0.025, d1 + 0.025));
                b.mesh(trim).cuboid(a, c);
            }
            // Деревянная коробка окна и решётка посередине толщины.
            let m = b.mesh(Mat::Wood);
            for (s0, s1, v0, v1) in [(l + 0.1, l + 0.16, sill, top), (r - 0.16, r - 0.1, sill, top), (l + 0.1, r - 0.1, sill, sill + 0.05), (l + 0.1, r - 0.1, top - 0.05, top)] {
                let (a, c) = f.bounds((s0, s1), (v0, v1), (dm - 0.05, dm + 0.05));
                m.cuboid(a, c);
            }
            let bars = ((r - l) / 0.18).floor().max(1.0) as usize;
            for k in 1..=bars {
                let s = l + (r - l) * k as f32 / (bars + 1) as f32;
                let (a, c) = f.bounds((s - 0.02, s + 0.02), (sill, top), (dm - 0.02, dm + 0.02));
                m.cuboid(a, c);
            }
            let (a, c) = f.bounds((l, r), ((sill + top) / 2.0 - 0.02, (sill + top) / 2.0 + 0.02), (dm - 0.02, dm + 0.02));
            m.cuboid(a, c);
            b.invisible.push(Aabb::new(f.p(l, sill, dm - 0.05), f.p(r, top, dm + 0.05)));
            b.windows.push(Aabb::new(f.p(l, sill, dm - 0.01), f.p(r, top, dm + 0.01)));
        }
        Op::Upper { sill, top, w, .. } => {
            let (sill, top) = ((y0 + sill).min(y1), (y0 + top).min(y1));
            b.solid_v(f.bounds((l, r), (y0, sill), (d0, d1)), mat);
            b.solid_v(f.bounds((l, r), (top, y1), (d0, d1)), mat);
            let (a, c) = f.bounds((l - 0.25, r + 0.25), (top - 0.02, top + 0.22), (d0 - 0.03, d1 + 0.03));
            b.mesh(Mat::Wood).cuboid(a, c);
            for s in [l, r] {
                let (a, c) = f.bounds((s - 0.16, s + 0.16), (sill, top), (d0 - 0.02, d1 + 0.02));
                b.mesh(trim).cuboid(a, c);
            }
            b.door(DoorSpec { center: f.p(o.s(), sill, dm), along_x: f.along_x, width: w, height: top - sill, wall_t: d1 - d0, double: false, open: false, gate: None, flip: false });
        }
        Op::Arch { w, spring, .. } => {
            let apex = (y0 + spring + w / 2.0).min(y1);
            b.solid_v(f.bounds((l, r), (apex, y1), (d0, d1)), mat);
            let q = w / 4.0;
            let band = y0 + spring + arch_height(q, w, w / 2.0);
            b.solid_v(f.bounds((l, l + q * 0.6), (band, apex), (d0, d1)), mat);
            b.solid_v(f.bounds((r - q * 0.6, r), (band, apex), (d0, d1)), mat);
            let mut infill = std::mem::take(b.mesh(mat));
            let mut tr = std::mem::take(b.mesh(trim));
            geom::arch_infill(&mut infill, &mut tr, f, o.s(), w, y0 + spring, w / 2.0, apex, d0, d1);
            for s in [l, r] {
                let (a, c) = f.bounds((s - 0.14, s + 0.14), (y0, y0 + spring), (d0 - 0.04, d1 + 0.04));
                tr.cuboid(a, c);
                // Импост.
                let (a, c) = f.bounds((s - 0.25, s + 0.25), (y0 + spring - 0.2, y0 + spring), (d0 - 0.1, d1 + 0.1));
                tr.cuboid(a, c);
            }
            *b.mesh(mat) = infill;
            *b.mesh(trim) = tr;
        }
    }
}

/// Стена вдоль X на линии `z` (толщина `t`, по центру).
pub fn wall_x(b: &mut Builder, x0: f32, x1: f32, z: f32, t: f32, h: f32, ops: &[Op], mat: Mat) {
    wall(b, fx(), x0, x1, z - t / 2.0, z + t / 2.0, 0.0, h, ops, mat, Mat::Limestone);
}
/// Стена вдоль Z на линии `x`.
pub fn wall_z(b: &mut Builder, z0: f32, z1: f32, x: f32, t: f32, h: f32, ops: &[Op], mat: Mat) {
    wall(b, fz(), z0, z1, x - t / 2.0, x + t / 2.0, 0.0, h, ops, mat, Mat::Limestone);
}

/// Угловые камни (крупные тёсаные блоки) на углу дома.
/// Угловые камни на углу кладки: (`x`, `z`) — пересечение осей стен толщиной `t`, (`sx`, `sz`) —
/// куда от угла идут стены (±1). Камни лежат по наружным граням угла, заходя на стены то
/// длинной, то короткой стороной.
pub fn quoins(b: &mut Builder, x: f32, z: f32, sx: f32, sz: f32, h: f32, t: f32) {
    // Один вариант текстуры у всех: у соседних домов угловые камни на общем углу ложатся друг
    // на друга, и при разных вариантах совпадающие грани мерцали.
    let keep = b.variant;
    b.variant = 0;
    let m = b.mesh(Mat::Limestone);
    let mut y = 0.0;
    let mut k = 0;
    while y < h - 0.1 {
        let hh = 0.42f32.min(h - y);
        let (lx, lz) = if k % 2 == 0 { (0.9, 0.5) } else { (0.5, 0.9) };
        // Раньше камни всегда шли в +X и +Z от угла: на трёх углах из четырёх они вылезали
        // за стену на 0,3–0,4 м и висели в стороне от кладки.
        let (ox, oz) = (x - sx * t / 2.0, z - sz * t / 2.0);
        let (ax, cx) = (ox - sx * 0.02, ox + sx * lx);
        let (az, cz) = (oz - sz * 0.02, oz + sz * lz);
        m.cuboid(Vec3::new(ax.min(cx), y, az.min(cz)), Vec3::new(ax.max(cx), y + hh, az.max(cz)));
        y += hh;
        k += 1;
    }
    b.variant = keep;
}

/// Двускатная черепичная крыша над прямоугольником (по наружным граням стен) со свесом.
/// Фронтоны (треугольники) — из `gable_mat`. Снизу — дощатый настил.
pub fn gable_roof(b: &mut Builder, r: Rect, eave: f32, rise: f32, ridge_x: bool, over: f32, gable_mat: Mat) {
    gable_roof_ends(b, r, eave, rise, ridge_x, over, (over, over), gable_mat);
}

/// Как [`gable_roof`], но свес у фронтонов задан для каждого конца отдельно: у кровель,
/// идущих рядом встык (залы терм), между ними свеса нет — иначе два ската лежали бы в одной
/// плоскости внахлёст и рябили.
#[allow(clippy::too_many_arguments)]
pub fn gable_roof_ends(b: &mut Builder, r: Rect, eave: f32, rise: f32, ridge_x: bool, over: f32, ends: (f32, f32), gable_mat: Mat) {
    let ro = if ridge_x { Rect::new(r.x0 - ends.0, r.z0 - over, r.x1 + ends.1, r.z1 + over) } else { Rect::new(r.x0 - over, r.z0 - ends.0, r.x1 + over, r.z1 + ends.1) };
    let drop = rise / ((if ridge_x { r.d() } else { r.w() }) / 2.0) * over;
    let e = eave - drop;
    let top = eave + rise;
    b.roof(Mat::Tile, |m| m.gable_roof_slopes(Vec2::new(ro.x0, ro.z0), Vec2::new(ro.x1, ro.z1), e, top, ridge_x));
    {
        let m = b.mesh(Mat::Wood);
        let mut under = MeshBuilder::default();
        under.gable_roof_slopes(Vec2::new(ro.x0, ro.z0), Vec2::new(ro.x1, ro.z1), e - ROOF_T, top - ROOF_T, ridge_x);
        m.append(under.flipped());
    }
    // Толщина кровли по краям: торцы черепицы на карнизах и на свесах у фронтонов.
    // Точки — в осях крыши: `al` вдоль конька, `ac` поперёк.
    let w = |al: f32, y: f32, ac: f32| if ridge_x { Vec3::new(al, y, ac) } else { Vec3::new(ac, y, al) };
    let (a0, a1, c0, c1, cm) = if ridge_x { (ro.x0, ro.x1, ro.z0, ro.z1, r.cz()) } else { (ro.z0, ro.z1, ro.x0, ro.x1, r.cx()) };
    let slope = Vec2::new((c1 - c0) / 2.0, top - e).length();
    roof_edges(b.mesh(Mat::Tile), &w, (a0, a1), [(c0, -1.0), (c1, 1.0)], e, top, cm, slope);
    // Концы стропил под свесом карниза: брусья через 0,7 м от стены до края кровли.
    if over > 0.15 {
        let (cw0, cw1) = if ridge_x { (r.z0, r.z1) } else { (r.x0, r.x1) };
        let (aw0, aw1) = if ridge_x { (r.x0, r.x1) } else { (r.z0, r.z1) };
        let under = ROOF_T + 0.055;
        let m = b.mesh(Mat::Wood);
        let mut al = aw0 + 0.25;
        while al < aw1 - 0.1 {
            for (cw, ce, s) in [(cw0, c0, 1.0f32), (cw1, c1, -1.0)] {
                m.beam(w(al, eave - under, cw + s * 0.02), w(al, e - under, ce + s * 0.04), 0.04, 0.055, Vec3::Y);
            }
            al += 0.7;
        }
    }
    // Калиптеры — настоящие полукруглые желоба поверх стыков тегул, от конька до карниза через
    // каждые полметра (там же, где они нарисованы в текстуре): скат ребристый, карниз волнистый.
    let mut al = a0 + CALYPTER_STEP;
    while al < a1 - 0.1 {
        for ce in [c0, c1] {
            // Только вид: коллизию ската дают плиты кровли (b.roof), желоба в неё не входят.
            b.mesh(Mat::Tile).ridge_pipe(w(al, top - 0.02, cm), w(al, e - 0.005, ce), CALYPTER_R, 5);
        }
        al += CALYPTER_STEP;
    }
    // Конёк — ряд полукруглых калиптеров на растворе.
    b.roof(Mat::Tile, |m| m.ridge_pipe(w(a0 - 0.04, top - 0.03, cm), w(a1 + 0.04, top - 0.03, cm), 0.13, 8));
    // Фронтоны — с обеих сторон: изнутри дома на их месте иначе видно небо.
    let m = b.mesh(gable_mat);
    if ridge_x {
        for (x, s) in [(r.x0, -1.0f32), (r.x1, 1.0)] {
            for f in [s, -s] {
                m.tri(Vec3::new(x, eave, r.z0), Vec3::new(x, eave, r.z1), Vec3::new(x, top, r.cz()), Vec3::X * f);
            }
        }
    } else {
        for (z, s) in [(r.z0, -1.0f32), (r.z1, 1.0)] {
            for f in [s, -s] {
                m.tri(Vec3::new(r.x0, eave, z), Vec3::new(r.x1, eave, z), Vec3::new(r.cx(), top, z), Vec3::Z * f);
            }
        }
    }
}

/// Шаг и полуширина калиптеров (как в текстуре черепицы: колонна 0,5 м).
const CALYPTER_STEP: f32 = 0.5;
const CALYPTER_R: f32 = 0.085;

/// Толщина кровли: тегула с калиптером над обрешёткой.
const ROOF_T: f32 = 0.11;

/// Торцы кровли двускатной крыши: полосы черепицы на карнизах (последние сантиметры развёртки
/// загнуты вниз — тон и стыки те же, что у нижнего ряда) и на свесах у фронтонов (крайний
/// калиптер). `w` переводит (вдоль конька, высота, поперёк) в мир.
fn roof_edges(t: &mut MeshBuilder, w: &dyn Fn(f32, f32, f32) -> Vec3, (a0, a1): (f32, f32), eaves: [(f32, f32); 2], e: f32, top: f32, cm: f32, slope: f32) {
    let l = a1 - a0;
    let lip = 0.12;
    for (ce, s) in eaves {
        t.quad_uv(
            [w(a0, e, ce), w(a1, e, ce), w(a1, e - ROOF_T, ce), w(a0, e - ROOF_T, ce)],
            [Vec2::new(0.0, slope), Vec2::new(l, slope), Vec2::new(l, slope - lip), Vec2::new(0.0, slope - lip)],
            w(0.0, 0.0, s),
        );
        for (ae, u0, u1, out) in [(a0, 0.0, lip, -1.0f32), (a1, l, l - lip, 1.0)] {
            t.quad_uv(
                [w(ae, e, ce), w(ae, top, cm), w(ae, top - ROOF_T, cm), w(ae, e - ROOF_T, ce)],
                [Vec2::new(u0, slope), Vec2::new(u0, 0.0), Vec2::new(u1, 0.0), Vec2::new(u1, slope)],
                w(out, 0.0, 0.0),
            );
        }
    }
}

/// Сторона прямоугольника.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    N,
    S,
    W,
    E,
}

impl Side {
    pub fn out(&self) -> Vec3 {
        match self {
            Side::N => Vec3::NEG_Z,
            Side::S => Vec3::Z,
            Side::W => Vec3::NEG_X,
            Side::E => Vec3::X,
        }
    }
    pub fn along_x(&self) -> bool {
        matches!(self, Side::N | Side::S)
    }
}

/// Односкатная крыша: высокий край над стороной `high` прямоугольника, низкий — над противоположной.
pub fn lean_roof(b: &mut Builder, r: Rect, high: Side, y_high: f32, y_low: f32, over: f32) {
    let span = if high.along_x() { r.d() } else { r.w() };
    let slope = (y_high - y_low) / span;
    let yh = y_high + slope * 0.25;
    let yl = y_low - slope * over;
    let ro = Rect::new(r.x0 - 0.25, r.z0 - 0.25, r.x1 + 0.25, r.z1 + 0.25);
    let (hi, lo): ([Vec3; 2], [Vec3; 2]) = match high {
        Side::N => ([Vec3::new(ro.x0, yh, r.z0 - 0.25), Vec3::new(ro.x1, yh, r.z0 - 0.25)], [Vec3::new(ro.x0, yl, r.z1 + over), Vec3::new(ro.x1, yl, r.z1 + over)]),
        Side::S => ([Vec3::new(ro.x0, yh, r.z1 + 0.25), Vec3::new(ro.x1, yh, r.z1 + 0.25)], [Vec3::new(ro.x0, yl, r.z0 - over), Vec3::new(ro.x1, yl, r.z0 - over)]),
        Side::W => ([Vec3::new(r.x0 - 0.25, yh, ro.z0), Vec3::new(r.x0 - 0.25, yh, ro.z1)], [Vec3::new(r.x1 + over, yl, ro.z0), Vec3::new(r.x1 + over, yl, ro.z1)]),
        Side::E => ([Vec3::new(r.x1 + 0.25, yh, ro.z0), Vec3::new(r.x1 + 0.25, yh, ro.z1)], [Vec3::new(r.x0 - over, yl, ro.z0), Vec3::new(r.x0 - over, yl, ro.z1)]),
    };
    b.roof(Mat::Tile, |m| m.lean_roof(hi, lo));
    {
        // Калиптеры по скату (см. двускатную крышу).
        let ax = (hi[1] - hi[0]).normalize_or_zero();
        let n = ((hi[1] - hi[0]).length() / CALYPTER_STEP) as usize;
        for k in 1..n {
            let d = ax * (k as f32 * CALYPTER_STEP);
            b.mesh(Mat::Tile).ridge_pipe(hi[0] + d - Vec3::Y * 0.01, lo[0] + d - Vec3::Y * 0.005, CALYPTER_R, 5);
        }
    }
    let down = Vec3::Y * -ROOF_T;
    let mut under = MeshBuilder::default();
    under.lean_roof([hi[0] + down, hi[1] + down], [lo[0] + down, lo[1] + down]);
    b.mesh(Mat::Wood).append(under.flipped());
    // Торцы черепицы: на карнизе и на боковых свесах (как у двускатной).
    let along = (hi[1] - hi[0]).length();
    let slope_len = (lo[0] - hi[0]).length();
    let out = (lo[0] - hi[0]).with_y(0.0).normalize_or_zero();
    let ax = (hi[1] - hi[0]).normalize_or_zero();
    let lip = 0.12;
    let t = b.mesh(Mat::Tile);
    t.quad_uv(
        [lo[0], lo[1], lo[1] + down, lo[0] + down],
        [Vec2::new(0.0, slope_len), Vec2::new(along, slope_len), Vec2::new(along, slope_len - lip), Vec2::new(0.0, slope_len - lip)],
        out,
    );
    for (h, l, u0, u1, f) in [(hi[0], lo[0], 0.0, lip, -ax), (hi[1], lo[1], along, along - lip, ax)] {
        t.quad_uv([h, l, l + down, h + down], [Vec2::new(u0, 0.0), Vec2::new(u0, slope_len), Vec2::new(u1, slope_len), Vec2::new(u1, 0.0)], f);
    }
    // И у высокого края: без торца между черепицей и настилом видна щель на просвет.
    t.quad_uv([hi[0], hi[1], hi[1] + down, hi[0] + down], [Vec2::new(0.0, lip), Vec2::new(along, lip), Vec2::new(along, 0.0), Vec2::new(0.0, 0.0)], -out);
    // Треугольные торцы между стеной и скатом закрываем кладкой — делает вызывающий (стены выше),
    // а здесь — концы стропил под карнизом.
    let m = b.mesh(Mat::Wood);
    let inward = -out * 0.18 + Vec3::Y * -(ROOF_T + 0.05);
    m.beam(lo[0] + inward, lo[1] + inward, 0.05, 0.05, Vec3::Y);
    // И сами концы стропил под свесом, через 0,7 м.
    let sd = (lo[0] - hi[0]).normalize_or_zero();
    let downb = Vec3::Y * -(ROOF_T + 0.055);
    let n = (along / 0.7) as usize;
    for k in 0..=n {
        let d = ax * (0.2 + k as f32 * 0.7).min(along - 0.1);
        m.beam(lo[0] + d - sd * (over + 0.15) + downb, lo[0] + d - sd * 0.04 + downb, 0.04, 0.055, Vec3::Y);
    }
}

/// Насколько кладка под скатом заходит в толщу кровли: выше настила, но ниже черепицы.
const FILL_LIFT: f32 = 0.04;

/// Кладка под односкатной крышей (те же `r`, `high`, `y_high`, `y_low`, что у [`lean_roof`]):
/// стены доводятся от своего верха до низа кровли. Без неё между стеной и черепицей остаётся
/// щель до метра и крыша будто висит над домом.
/// Стена под высоким краем стоит внутри `r` толщиной `t` (0 — её нет) и сверху кончается на
/// `wall_top`. `ends` — торцевые стены: (от, до) по оси вдоль высокого края и высота их верха;
/// над ними кладка идёт от высокой стены до места, где скат опускается на стену.
/// Верх кладки повторяет скат (тупая стена-коробка или пробила бы черепицу, или оставила щель).
pub fn lean_fill(b: &mut Builder, r: Rect, high: Side, y_high: f32, y_low: f32, t: f32, wall_top: f32, ends: &[(f32, f32, f32)], mat: Mat) {
    let span = if high.along_x() { r.d() } else { r.w() };
    let slope = (y_high - y_low) / span;
    // Верх кладки на расстоянии `s` от высокой стороны внутрь.
    let top = |s: f32| y_high - ROOF_T + FILL_LIFT - slope * s;
    // (вдоль, высота, поперёк от высокой стороны) → мир.
    let w = |al: f32, y: f32, s: f32| match high {
        Side::N => Vec3::new(al, y, r.z0 + s),
        Side::S => Vec3::new(al, y, r.z1 - s),
        Side::W => Vec3::new(r.x0 + s, y, al),
        Side::E => Vec3::new(r.x1 - s, y, al),
    };
    let along = if high.along_x() { Vec3::X } else { Vec3::Z };
    let m = b.mesh(mat);
    // Сечение (поперёк, высота) — выпуклый многоугольник против часовой; вытягиваем его вдоль от `l0` до `l1`.
    let prism = |m: &mut MeshBuilder, l0: f32, l1: f32, prof: &[(f32, f32)]| {
        let at = |l: f32| prof.iter().map(|&(s, y)| w(l, y, s)).collect::<Vec<_>>();
        let uv: Vec<Vec2> = prof.iter().map(|&(s, y)| Vec2::new(s, -y)).collect();
        m.polygon(&at(l0), &uv, -along);
        m.polygon(&at(l1), &uv, along);
        for i in 0..prof.len() {
            let (p, q) = (prof[i], prof[(i + 1) % prof.len()]);
            // Наружу от сечения — перпендикуляр к ребру; снизу кладка стоит на стене, там граней нет.
            let e = Vec2::new(q.0 - p.0, q.1 - p.1);
            if e.length() < 1e-4 || (p.1 == q.1 && e.x > 0.0) {
                continue;
            }
            let n = w(0.0, -e.x, e.y) - w(0.0, 0.0, 0.0);
            let len = e.length();
            m.quad_uv([w(l0, p.1, p.0), w(l1, p.1, p.0), w(l1, q.1, q.0), w(l0, q.1, q.0)], [Vec2::ZERO, Vec2::new(l1 - l0, 0.0), Vec2::new(l1 - l0, len), Vec2::new(0.0, len)], n);
        }
    };
    let (a0, a1) = if high.along_x() { (r.x0, r.x1) } else { (r.z0, r.z1) };
    // Высокая стена: трапеция от её верха до ската.
    if t > 0.0 && top(t) > wall_top + 0.005 {
        prism(m, a0, a1, &[(0.0, wall_top), (t, wall_top), (t, top(t)), (0.0, top(0.0))]);
    }
    // Торцы: треугольник от высокой стены до места, где скат садится на стену (у самого низа —
    // трапеция, если стена торца ниже низкого края крыши).
    for &(l0, l1, y0) in ends {
        let s_end = ((top(0.0) - y0) / slope).min(span);
        if s_end <= t + 0.01 || top(t) <= y0 + 0.005 {
            continue;
        }
        let prof: Vec<(f32, f32)> = if top(s_end) > y0 + 0.005 { vec![(t, y0), (s_end, y0), (s_end, top(s_end)), (t, top(t))] } else { vec![(t, y0), (s_end, y0), (t, top(t))] };
        prism(m, l0, l1, &prof);
    }
}

/// Треугольный кусок кладки под односкатной крышей на торце крыла.
pub fn lean_gable(b: &mut Builder, mat: Mat, a: Vec3, c: Vec3, rise_at_a: f32, facing: Vec3, t: f32) {
    let m = b.mesh(mat);
    let top = a + Vec3::Y * rise_at_a;
    for off in [facing * t / 2.0, -facing * t / 2.0] {
        m.tri(a + off, c + off, top + off, if off.dot(facing) > 0.0 { facing } else { -facing });
    }
    let up = (top - c).cross(facing);
    m.quad([c + facing * t / 2.0, top + facing * t / 2.0, top - facing * t / 2.0, c - facing * t / 2.0], if up.y > 0.0 { up } else { -up });
}

/// Пирамидальная черепичная крыша (башни).
pub fn hip_roof(b: &mut Builder, walls: Rect, eave: f32, rise: f32, over: f32) {
    // Свес опускает карниз: скат ложится на наружную кромку стены, а не висит над ней щелью.
    let r = walls.inset(-over);
    let half = (walls.w().min(walls.d()) / 2.0).max(0.1);
    let eave = eave - rise / half * over;
    let rise = rise + rise / half * over;
    let c = r.center(eave);
    let pts = [Vec3::new(r.x0, eave, r.z0), Vec3::new(r.x1, eave, r.z0), Vec3::new(r.x1, eave, r.z1), Vec3::new(r.x0, eave, r.z1)];
    let apex = c + Vec3::Y * rise;
    let faces = |m: &mut MeshBuilder, lift: f32| {
        for i in 0..4 {
            let (a, bb) = (pts[i] - Vec3::Y * lift, pts[(i + 1) % 4] - Vec3::Y * lift);
            let top = apex - Vec3::Y * lift;
            let out = ((a + bb) / 2.0 - c).normalize() + Vec3::Y * 0.5;
            let w = a.distance(bb);
            let sl = ((a + bb) / 2.0).distance(top);
            m.quad_uv([a, bb, top, top], [Vec2::new(0.0, sl), Vec2::new(w, sl), Vec2::new(w / 2.0, 0.0), Vec2::new(w / 2.0, 0.0)], out);
        }
    };
    b.roof(Mat::Tile, |m| faces(m, 0.0));
    // Снизу — дощатый настил (иначе из-под свеса крыша видна насквозь).
    let mut under = MeshBuilder::default();
    faces(&mut under, ROOF_T);
    b.mesh(Mat::Wood).append(under.flipped());
}

/// Лестница вдоль X или Z из ступеней 0.4 × 0.6 м, от `start` в сторону `dir`, до высоты `h`.
pub fn stairs(b: &mut Builder, start: Vec3, dir: Vec3, width: f32, h: f32, mat: Mat) {
    let n = (h / 0.4).ceil() as usize;
    let side = Vec3::new(dir.z, 0.0, -dir.x).abs() * (width / 2.0);
    for i in 0..n {
        let top = start.y + (0.4 * (i + 1) as f32).min(h);
        let a = start + dir * 0.6 * i as f32;
        let c = start + dir * 0.6 * (i + 1) as f32;
        let min = a.min(c) - side;
        let max = a.max(c) + side;
        b.solid([min.x, start.y, min.z], [max.x, top, max.z], mat);
    }
}

// ---------------- утварь ----------------

/// Профили амфор по типам: 0 — LR2 (шаровидная, рифлёная), 1 — херсонесская узкогорлая,
/// 2 — LR1 (цилиндрическая).
fn amphora_profile(kind: u32) -> &'static [(f32, f32)] {
    match kind % 3 {
        0 => &[(0.0, 0.0), (0.04, 0.01), (0.1, 0.06), (0.17, 0.16), (0.2, 0.3), (0.19, 0.42), (0.13, 0.52), (0.06, 0.57), (0.05, 0.66), (0.06, 0.68), (0.0, 0.69)],
        1 => &[(0.0, 0.0), (0.025, 0.0), (0.06, 0.08), (0.12, 0.22), (0.15, 0.38), (0.14, 0.5), (0.09, 0.6), (0.045, 0.66), (0.035, 0.8), (0.05, 0.82), (0.0, 0.83)],
        _ => &[(0.0, 0.0), (0.05, 0.0), (0.1, 0.05), (0.14, 0.15), (0.15, 0.4), (0.13, 0.55), (0.07, 0.62), (0.05, 0.7), (0.06, 0.72), (0.0, 0.73)],
    }
}

/// Амфора: тело вращения с ручками. `tilt` — наклон (лежит в штабеле ≈ π/2).
pub fn amphora(b: &mut Builder, p: Vec3, scale: f32, kind: u32) {
    let prof = amphora_profile(kind);
    let scaled: Vec<(f32, f32)> = prof.iter().map(|&(r, y)| (r * scale, y * scale)).collect();
    // Твёрдая: сквозь амфору не проходят, и житель не встаёт в неё у кладовой.
    let rmax = scaled.iter().fold(0.0f32, |a, s| a.max(s.0)) * 0.85;
    let top = scaled.last().map_or(0.0, |s| s.1);
    hidden(b, p - Vec3::new(rmax, 0.0, rmax), p + Vec3::new(rmax, top, rmax));
    let m = b.mesh(Mat::Ceramic);
    m.lathe(p, &scaled, 16);
    let neck_y = scaled[scaled.len() - 3].1;
    let shoulder = scaled[scaled.len() / 2 + 1];
    for s in [-1.0f32, 1.0] {
        let a = p + Vec3::new(s * 0.05 * scale, neck_y - 0.02 * scale, 0.0);
        let mid = p + Vec3::new(s * (shoulder.0 * 0.75 + 0.03 * scale), neck_y, 0.0);
        let c = p + Vec3::new(s * shoulder.0 * 0.8, shoulder.1, 0.0);
        m.beam_path(&[a, mid, c], 0.012 * scale, 0.02 * scale, Vec3::Z);
    }
}

/// Радиус тулова амфоры `kind` масштаба `scale` на высоте `y` над её дном.
pub fn amphora_radius(kind: u32, scale: f32, y: f32) -> f32 {
    let prof = amphora_profile(kind);
    let y = y / scale;
    for w in prof.windows(2) {
        if y >= w[0].1 && y <= w[1].1 && w[1].1 > w[0].1 {
            let t = (y - w[0].1) / (w[1].1 - w[0].1);
            return (w[0].0 + (w[1].0 - w[0].0) * t) * scale;
        }
    }
    0.0
}

/// Лежащая амфора (в штабеле): тело вращения на боку вдоль X или Z, горлом в +X/+Z.
/// `p` — середина тела, нижний бок — на 0,17·scale ниже.
pub fn amphora_lying(b: &mut Builder, p: Vec3, along_x: bool, scale: f32) {
    let len = 0.7 * scale;
    let r = 0.17 * scale;
    // Узкогорлая херсонесская: пяточка, тулово, плечо, горло с венчиком.
    let prof: Vec<(f32, f32)> = [(0.0, 0.0), (0.06, 0.02), (0.6, 0.18), (0.95, 0.38), (1.0, 0.55), (0.82, 0.74), (0.34, 0.86), (0.26, 0.97), (0.32, 1.0), (0.0, 1.0)]
        .iter()
        .map(|&(k, t)| (k * r, t * len))
        .collect();
    let mut body = MeshBuilder::default();
    let base = p - Vec3::Y * (len / 2.0);
    body.lathe(base, &prof, 12);
    let rot = if along_x { Quat::from_rotation_z(-std::f32::consts::FRAC_PI_2) } else { Quat::from_rotation_x(std::f32::consts::FRAC_PI_2) };
    b.mesh(Mat::Ceramic).append(body.rotated(p, rot));
}

/// Пифос — большой зерновой или винный сосуд. `buried` — врыт в землю на столько метров.
pub fn pithos(b: &mut Builder, p: Vec3, h: f32, buried: f32) {
    // Модель из Blender: лепка жгутами (стенка и ось чуть кривые), венчик-валик, налепные пояса
    // с защипами, просмолённое нутро. У трети — трещина, стянутая свинцовыми скобами; у части
    // стоящих — известняковая крышка. Вариант и поворот — от места (ГСЧ уровня не трогаем).
    // Раньше это был гладкий токарный профиль — «оранжевое яйцо».
    let r = h * 0.38;
    let base = p - Vec3::Y * buried;
    let hash = |k: f32| ((p.x * 12.9898 + p.z * 78.233 + k).sin() * 43758.547).fract().abs();
    let v = if hash(1.0) < 0.5 { 0 } else { 1 };
    let turn = hash(2.0) * TAU;
    let s = Vec3::splat(h);
    let find = |name: &str| pithos_meshes().iter().find(|c| c.name == name);
    if let Some(c) = find(&format!("pithos_{v}")) {
        put_mesh(b, Mat::Ceramic, c, base, s, turn);
    }
    if let Some(c) = find(&format!("pithos_{v}.in")) {
        put_mesh(b, Mat::Soot, c, base, s, turn);
    }
    if hash(3.0) < 0.34 && h - buried > 0.6 {
        if let Some(c) = find(&format!("pithos_{v}.crack")) {
            put_mesh(b, Mat::Soot, c, base, s, turn);
        }
        if let Some(c) = find(&format!("pithos_{v}.clamp")) {
            put_mesh(b, Mat::Lead, c, base, s, turn);
        }
    }
    if hash(4.0) < 0.5 {
        if let Some(c) = find("pithos_lid") {
            put_mesh(b, Mat::Limestone, c, base + Vec3::Y * (h * 1.002), s, hash(5.0) * TAU);
        }
    }
    let hh = h - buried;
    if hh > 0.3 {
        hidden(b, Vec3::new(p.x - r * 0.8, p.y, p.z - r * 0.8), Vec3::new(p.x + r * 0.8, p.y + hh, p.z + r * 0.8));
    }
}

/// Сетка поверхности по двум параметрам: `pt(i, j)` — точка (i по кругу или вдоль, j — по
/// высоте), нормали — по соседям (гладко). `inward` — лицом внутрь.
pub fn grid_shell(m: &mut MeshBuilder, na: usize, nh: usize, inward: bool, pt: &dyn Fn(usize, usize) -> Vec3, uv: &dyn Fn(usize, usize) -> Vec2) {
    let mut ids = vec![vec![0u32; nh + 1]; na + 1];
    for i in 0..=na {
        for j in 0..=nh {
            let c = pt(i, j);
            let du = pt((i + 1).min(na), j) - pt(i.saturating_sub(1), j);
            let dv = pt(i, (j + 1).min(nh)) - pt(i, j.saturating_sub(1));
            let mut n = dv.cross(du).normalize_or(Vec3::Y);
            if inward {
                n = -n;
            }
            ids[i][j] = m.vert(c, n, uv(i, j));
        }
    }
    for i in 0..na {
        for j in 0..nh {
            let (q0, q1, q2, q3) = (ids[i][j], ids[i + 1][j], ids[i + 1][j + 1], ids[i][j + 1]);
            if inward {
                m.index_tri(q0, q1, q2);
                m.index_tri(q0, q2, q3);
            } else {
                m.index_tri(q0, q2, q1);
                m.index_tri(q0, q3, q2);
            }
        }
    }
}

/// Сохнущее бельё, перекинутое через верёвку или жердь от `p0` до `p1`: полотно сложено
/// пополам через верёвку (сзади короткий конец, спереди длинный), внизу расходится складками,
/// край неровный. `n` — сторона «лица». Плоские прямоугольники издали читались красными и
/// синими кубами. Иногда это туника: рукава свисают по бокам, по полотну — две полосы-клавы
/// (крашеная шерсть), как носили в VI веке.
pub fn laundry(b: &mut Builder, mat: Mat, p0: Vec3, p1: Vec3, drop: f32, n: Vec3, seed: u32) {
    let mut rng = Rng::new(seed.wrapping_mul(2654435761) ^ 0x1A0D);
    let w = p0.distance(p1);
    if w < 0.05 {
        return;
    }
    let along = (p1 - p0) / w;
    let n = (n - along * n.dot(along)).with_y(0.0).normalize_or(Vec3::X);
    let ph = rng.range(0.0, TAU);
    let folds = (w / 0.2).max(1.5);
    let tunic = mat == Mat::Canvas && w > 0.32 && rng.chance(0.4);
    let (cols, rows) = (((w / 0.07) as usize).clamp(4, 14), 5usize);
    let wave = move |u: f32, v: f32| 0.022 * v * (u * TAU * folds * 0.5 + ph).sin() + 0.008 * (u * 17.0 + ph * 2.0).sin() * v;
    // Длинный конец спереди и короткий сзади; край внизу чуть неровный.
    let front = move |u: f32, v: f32| -> Vec3 {
        let hem = 1.0 + 0.05 * (u * 9.0 + ph).sin();
        let top = p0 + along * (u * w);
        top - Vec3::Y * (v * drop * hem) + n * (0.005 + wave(u, v)) + along * (0.015 * v * (u - 0.5))
    };
    let back = move |u: f32, v: f32| -> Vec3 {
        let top = p0 + along * (u * w);
        top - Vec3::Y * (v * drop * 0.38 * (1.0 + 0.08 * (u * 6.0 + ph).cos())) - n * (0.005 + 0.6 * wave(u, v))
    };
    let uvs = move |i: usize, j: usize| Vec2::new(i as f32 / cols as f32 * w, j as f32 / rows as f32 * drop);
    for layer in [&front as &dyn Fn(f32, f32) -> Vec3, &back] {
        let pt = |i: usize, j: usize| layer(i as f32 / cols as f32, j as f32 / rows as f32);
        let m = b.mesh(mat);
        grid_shell(m, cols, rows, false, &pt, &uvs);
        grid_shell(m, cols, rows, true, &pt, &uvs);
    }
    if tunic {
        // Клавы: две узкие полосы от плеч вниз по лицевой стороне.
        let stripe = if rng.chance(0.6) { Mat::Rug } else { Mat::Cloth };
        for c in [0.3f32, 0.7] {
            let pts: Vec<Vec3> = (0..=rows).map(|j| front(c, j as f32 / rows as f32 * 0.92) + n * 0.004).collect();
            b.mesh(stripe).beam_path(&pts, 0.018, 0.0015, n);
        }
        // Рукава свисают по бокам от плеч.
        for (edge, out) in [(p0, -along), (p1, along)] {
            let len = drop * 0.42;
            let sl = |i: usize, j: usize| -> Vec3 {
                let (u, v) = (i as f32 / 3.0, j as f32 / 3.0);
                edge + out * (0.03 + 0.1 * v) - Vec3::Y * (v * len) + along * 0.0 + n * (0.006 + 0.03 * u - 0.015)
            };
            let sv = |i: usize, j: usize| Vec2::new(i as f32 * 0.1, j as f32 * 0.1);
            let m = b.mesh(mat);
            grid_shell(m, 3, 3, false, &sl, &sv);
            grid_shell(m, 3, 3, true, &sl, &sv);
        }
    }
}

/// Кувшин/горшок (мелкая посуда на полках и столах).
pub fn jug(b: &mut Builder, p: Vec3, h: f32, mat: Mat) {
    let r = h * 0.35;
    let prof = [(0.0, 0.0), (r * 0.6, 0.0), (r, h * 0.35), (r * 0.9, h * 0.65), (r * 0.45, h * 0.85), (r * 0.5, h), (0.0, h)];
    b.mesh(mat).lathe(p, &prof, 12);
}

/// Невидимая коллизия (форму рисует декоративный меш).
pub fn hidden(b: &mut Builder, min: Vec3, max: Vec3) {
    b.invisible.push(Aabb::new(min, max));
}

/// Стол на четырёх ножках: столешница из отдельных досок, царги под ней, проножки.
pub fn table(b: &mut Builder, r: Rect, h: f32) {
    b.invisible.push(Aabb::new(r.min3(0.0), r.max3(h)));
    let m = b.mesh(Mat::Wood);
    let along_x = r.w() > r.d();
    // Доски идут вдоль длинной стороны; между ними щели, толщина чуть гуляет.
    let width = if along_x { r.d() } else { r.w() };
    let n = ((width / 0.17).round() as usize).max(2);
    let pw = width / n as f32;
    for i in 0..n {
        let (a, c) = (i as f32 * pw + 0.004, (i + 1) as f32 * pw - 0.004);
        let dy = ((i * 7 + 3) % 5) as f32 * 0.0015;
        let end = ((i * 5 + 1) % 4) as f32 * 0.006;
        if along_x {
            m.cuboid(Vec3::new(r.x0 + end, h - 0.045, r.z0 + a), Vec3::new(r.x1 - end * 0.5, h - dy, r.z0 + c));
        } else {
            m.cuboid(Vec3::new(r.x0 + a, h - 0.045, r.z0 + end), Vec3::new(r.x0 + c, h - dy, r.z1 - end * 0.5));
        }
    }
    let leg = 0.045;
    let ins = 0.09;
    for (x, z) in [(r.x0 + ins, r.z0 + ins), (r.x1 - ins, r.z0 + ins), (r.x0 + ins, r.z1 - ins), (r.x1 - ins, r.z1 - ins)] {
        m.cuboid(Vec3::new(x - leg, 0.0, z - leg), Vec3::new(x + leg, h - 0.045, z + leg));
    }
    // Царги под столешницей и проножки у пола.
    for (y0, y1, t) in [(h - 0.14, h - 0.045, 0.018), (h * 0.22, h * 0.22 + 0.05, 0.02)] {
        if r.w() > 0.4 {
            for z in [r.z0 + ins, r.z1 - ins] {
                m.cuboid(Vec3::new(r.x0 + ins, y0, z - t), Vec3::new(r.x1 - ins, y1, z + t));
            }
        }
        if r.d() > 0.4 {
            for x in [r.x0 + ins, r.x1 - ins] {
                m.cuboid(Vec3::new(x - t, y0, r.z0 + ins), Vec3::new(x + t, y1, r.z1 - ins));
            }
        }
    }
}

/// Скамья.
pub fn bench(b: &mut Builder, r: Rect) {
    table(b, r, 0.45);
}

/// Ложе (кровать) с соломенным тюфяком.
pub fn bed(b: &mut Builder, r: Rect) {
    bed_frame(b, r);
    // Шерстяное одеяло, сложенное в ногах, и подушка в изголовье (у стены с меньшим x/z).
    let along_x = r.w() > r.d();
    let (foot, head) = if along_x {
        (Rect::new(r.x1 - r.w() * 0.66, r.z0 + 0.03, r.x1 - 0.05, r.z1 - 0.03), Rect::new(r.x0 + 0.1, r.z0 + 0.14, r.x0 + 0.5, r.z1 - 0.14))
    } else {
        (Rect::new(r.x0 + 0.03, r.z1 - r.d() * 0.66, r.x1 - 0.03, r.z1 - 0.05), Rect::new(r.x0 + 0.14, r.z0 + 0.1, r.x1 - 0.14, r.z0 + 0.5))
    };
    // Шерстяное одеяло на две трети тюфяка: голый тюфяк в полутьме читался белой доской, а
    // светлый войлок — тоже. Одеяла крашеные (вайда, марена) — у каждой кровати своё.
    let pick = ((r.x0 * 7.3 + r.z0 * 3.1).abs() as u32) % 3;
    let blanket = if pick == 0 { Mat::Rug } else { Mat::Cloth };
    pillow(b, blanket, foot, MATTRESS_TOP - 0.02, 0.07);
    // Одеяло свисает с тюфяка по бокам и в ногах складками (край не висит в воздухе над
    // скруглённым боком тюфяка).
    let y = MATTRESS_TOP - 0.02;
    let (c0, c1, c2, c3) = (Vec3::new(foot.x0, y, foot.z0), Vec3::new(foot.x1, y, foot.z0), Vec3::new(foot.x1, y, foot.z1), Vec3::new(foot.x0, y, foot.z1));
    let sides: [(Vec3, Vec3, Vec3); 3] = if along_x { [(c0, c1, -Vec3::Z), (c2, c3, Vec3::Z), (c1, c2, Vec3::X)] } else { [(c3, c0, -Vec3::X), (c1, c2, Vec3::X), (c2, c3, Vec3::Z)] };
    for (k, (a, e, out)) in sides.into_iter().enumerate() {
        drape(b, blanket, a, e, out, 0.24, k as f32);
    }
    pillow(b, Mat::Canvas, head, MATTRESS_TOP - 0.01, 0.12);
    let along = if along_x { Vec3::X } else { Vec3::Z };
    b.bed(r.center(0.62), along);
}

/// Солдатская койка (казармы, палаты ксенона): модель из Blender (`build_props.py bunk`) —
/// рама на шипах, верёвочное ложе, соломенный тюфяк, одеяло в ногах, валик в изголовье.
/// Изголовье — к стороне с большей координатой, если `head_max`.
pub fn bunk(b: &mut Builder, r: Rect, head_max: bool) {
    b.invisible.push(Aabb::new(r.min3(0.0), r.max3(0.58)));
    let along_x = r.w() > r.d();
    let along = match (along_x, head_max) {
        (true, true) => Vec3::X,
        (true, false) => -Vec3::X,
        (false, true) => Vec3::Z,
        (false, false) => -Vec3::Z,
    };
    let (len, wid) = if along_x { (r.w(), r.d()) } else { (r.d(), r.w()) };
    // Модель — 1,9 × 0,85 м.
    b.prop("bunk", r.center(0.0), along, Vec3::new(len / 1.9, 1.0, wid / 0.85));
    b.bed(r.center(0.62), along);
}

/// Свисающий край ткани (одеяла, покрывала) от `a` до `e`: полоса глубиной ~`depth` складками,
/// низ гуляет внутрь-наружу. Видна с обеих сторон (изнанка — та же ткань).
pub fn drape(b: &mut Builder, mat: Mat, a: Vec3, e: Vec3, out: Vec3, depth: f32, phase: f32) {
    let m = b.mesh(mat);
    let n = ((a.distance(e) / 0.1).ceil() as usize).max(2);
    let f = |j: usize| {
        let u = j as f32 / n as f32;
        let fold = ((u * n as f32 * 0.5 + phase) * std::f32::consts::PI).sin();
        let top = a.lerp(e, u) + out * 0.012;
        (top, top + out * (0.02 + 0.015 * fold) - Vec3::Y * (depth + 0.025 * fold))
    };
    for i in 0..n {
        let ((t0, b0), (t1, b1)) = (f(i), f(i + 1));
        m.quad([t0, t1, b1, b0], out);
        m.quad([t1, t0, b0, b1], -out);
    }
}

/// Верх тюфяка на кровати.
pub const MATTRESS_TOP: f32 = 0.6;

/// Кровать без постели: рама на четырёх столбиках (в изголовье выше), царги, поперечные
/// доски, на них — тюфяк, набитый соломой (мягкий, с округлыми краями, а не коробка).
pub fn bed_frame(b: &mut Builder, r: Rect) {
    b.invisible.push(Aabb::new(r.min3(0.0), r.max3(0.45)));
    let along_x = r.w() > r.d();
    let m = b.mesh(Mat::Wood);
    let post = 0.04;
    let rail = 0.42;
    for (x, z) in [(r.x0 + post, r.z0 + post), (r.x1 - post, r.z0 + post), (r.x0 + post, r.z1 - post), (r.x1 - post, r.z1 - post)] {
        let head = if along_x { x < r.cx() } else { z < r.cz() };
        let h = if head { 0.78 } else { 0.52 };
        m.cuboid(Vec3::new(x - post, 0.0, z - post), Vec3::new(x + post, h, z + post));
        m.cuboid(Vec3::new(x - post - 0.008, h, z - post - 0.008), Vec3::new(x + post + 0.008, h + 0.025, z + post + 0.008));
    }
    // Царги по периметру и спинка в изголовье.
    let t = 0.025;
    m.cuboid(Vec3::new(r.x0 + post, rail - 0.11, r.z0), Vec3::new(r.x1 - post, rail, r.z0 + t * 2.0));
    m.cuboid(Vec3::new(r.x0 + post, rail - 0.11, r.z1 - t * 2.0), Vec3::new(r.x1 - post, rail, r.z1));
    m.cuboid(Vec3::new(r.x0, rail - 0.11, r.z0 + post), Vec3::new(r.x0 + t * 2.0, rail, r.z1 - post));
    m.cuboid(Vec3::new(r.x1 - t * 2.0, rail - 0.11, r.z0 + post), Vec3::new(r.x1, rail, r.z1 - post));
    if along_x {
        m.cuboid(Vec3::new(r.x0, 0.55, r.z0 + post), Vec3::new(r.x0 + t * 2.0, 0.7, r.z1 - post));
    } else {
        m.cuboid(Vec3::new(r.x0 + post, 0.55, r.z0), Vec3::new(r.x1 - post, 0.7, r.z0 + t * 2.0));
    }
    // Поперечные доски под тюфяком.
    let len = if along_x { r.w() } else { r.d() };
    let n = (len / 0.22).floor().max(3.0) as usize;
    for k in 0..n {
        let s = 0.12 + (len - 0.24) * k as f32 / (n - 1) as f32;
        if along_x {
            m.cuboid(Vec3::new(r.x0 + s - 0.045, rail - 0.03, r.z0 + 0.05), Vec3::new(r.x0 + s + 0.045, rail - 0.005, r.z1 - 0.05));
        } else {
            m.cuboid(Vec3::new(r.x0 + 0.05, rail - 0.03, r.z0 + s - 0.045), Vec3::new(r.x1 - 0.05, rail - 0.005, r.z0 + s + 0.045));
        }
    }
    pillow(b, Mat::Sacking, Rect::new(r.x0 + 0.05, r.z0 + 0.05, r.x1 - 0.05, r.z1 - 0.05), rail - 0.01, MATTRESS_TOP - rail + 0.01);
}

/// Мягкое тело, висящее на стене (сума, мешочек): верх — в точке `top`, ширина `w` вдоль

/// Мешок из мешковины, набитый зерном (бобами, мукой): осевший под весом, бугристый, у горла
/// перетянут верёвкой, выше узла — смятый раструб. `open` — горло развязано и отвёрнуто,
/// видно содержимое `fill`. Высота `h`, радиус по пузу ~0,4 h. Сам по себе без коллизии.
pub fn grain_sack(b: &mut Builder, p: Vec3, h: f32, open: Option<Mat>, seed: u32) {
    let r = h * 0.4;
    let ph = (seed % 97) as f32 * 0.37;
    // Профиль (доля радиуса, доля высоты): плоское дно, осевшее пузо, плечи, узел, раструб.
    let prof: &[(f32, f32)] = if open.is_some() {
        &[(0.0, 0.0), (0.86, 0.0), (1.06, 0.08), (1.1, 0.3), (1.02, 0.62), (0.9, 0.84), (0.86, 0.92), (0.96, 0.97), (0.9, 1.0)]
    } else {
        &[(0.0, 0.0), (0.86, 0.0), (1.06, 0.08), (1.1, 0.3), (1.0, 0.6), (0.74, 0.79), (0.18, 0.9), (0.15, 0.93), (0.34, 0.99), (0.24, 1.03)]
    };
    let n = 16usize;
    let m = b.mesh(Mat::Sacking);
    let ring = |j: usize, i: usize| -> Vec3 {
        let (k, t) = prof[j];
        let a = i as f32 / n as f32 * std::f32::consts::TAU;
        // Бугры от зерна и складки ткани; у дна и в узле — меньше.
        let lump = 1.0 + (0.05 * (3.0 * a + ph).sin() + 0.035 * (5.0 * a + ph * 1.7 + t * 6.0).sin()) * (t * 3.0).min(1.0) * if t > 0.86 && t < 0.95 { 0.3 } else { 1.0 };
        // Раструб над узлом мнётся сильнее.
        let crumple = if t > 0.94 { 1.0 + 0.22 * (7.0 * a + ph).sin() } else { 1.0 };
        let rr = r * k * lump * crumple;
        // Осел набок: верх чуть уходит в сторону.
        let lean = Vec3::new(ph.cos(), 0.0, ph.sin()) * (h * 0.04 * t * t);
        p + Vec3::new(a.cos() * rr, t * h, a.sin() * rr) + lean
    };
    let mut ids = Vec::new();
    for j in 0..prof.len() {
        let row: Vec<u32> = (0..=n).map(|i| {
            let q = ring(j, i % n);
            let up = if j + 1 < prof.len() { ring(j + 1, i % n) } else { q + Vec3::Y * 0.01 };
            let dn = if j > 0 { ring(j - 1, i % n) } else { q - Vec3::Y * 0.01 };
            let side = (ring(j, (i + 1) % n) - ring(j, (i + n - 1) % n)).normalize_or_zero();
            let along = (up - dn).normalize_or_zero();
            let mut nrm = side.cross(along).normalize_or_zero();
            let radial = Vec3::new(q.x - p.x, 0.0, q.z - p.z);
            if nrm.dot(radial) < 0.0 {
                nrm = -nrm;
            }
            if j == 0 {
                nrm = Vec3::NEG_Y;
            }
            let a = i as f32 / n as f32 * std::f32::consts::TAU;
            m.vert(q, nrm, Vec2::new(a * r, q.y - p.y))
        }).collect();
        ids.push(row);
    }
    for j in 0..prof.len() - 1 {
        for i in 0..n {
            let (a, c, d, e) = (ids[j][i], ids[j][i + 1], ids[j + 1][i + 1], ids[j + 1][i]);
            m.index_tri(a, d, c);
            m.index_tri(a, e, d);
        }
    }
    // Узел: верёвка в два оборота поверх перетяжки.
    if open.is_none() {
        let (k, t) = prof[7];
        let c = p + Vec3::new(ph.cos(), 0.0, ph.sin()) * (h * 0.04 * t * t) + Vec3::Y * (t * h - 0.01);
        for turn in 0..2 {
            let rr = r * k + 0.026;
            let pts: Vec<Vec3> = (0..=12).map(|i| {
                let a = i as f32 / 12.0 * std::f32::consts::TAU;
                c + Vec3::new(a.cos() * rr, turn as f32 * 0.014, a.sin() * rr)
            }).collect();
            b.mesh(Mat::Rope).beam_path(&pts, 0.007, 0.007, Vec3::Y);
        }
    }
    if let Some(fill) = open {
        let top = p + Vec3::Y * (h * 0.93);
        b.mesh(fill).lathe(top, &[(r * 0.9, 0.0), (r * 0.55, h * 0.06), (0.0, h * 0.09)], 12);
    }
}

/// Скатерть на столе `t` (верх столешницы — `top`): полотно чуть больше стола и свес по
/// краям на 14 см, края свеса волнятся складками.
pub fn tablecloth(b: &mut Builder, t: Rect, top: f32, mat: Mat) {
    let r = t.inset(-0.03);
    let y = top + 0.002;
    let m = b.mesh(mat);
    let c = [Vec3::new(r.x0, y, r.z0), Vec3::new(r.x1, y, r.z0), Vec3::new(r.x1, y, r.z1), Vec3::new(r.x0, y, r.z1)];
    m.quad(c, Vec3::Y);
    // Свес: полосы по краю, складками (низ гуляет на ±2 см и уходит то внутрь, то наружу).
    for k in 0..4 {
        let (a, e) = (c[k], c[(k + 1) % 4]);
        let out = (a + e - (c[0] + c[2])).with_y(0.0).normalize_or_zero();
        let n = ((a.distance(e) / 0.12).ceil() as usize).max(2);
        for i in 0..n {
            let f = |j: usize| {
                let u = j as f32 / n as f32;
                let fold = ((u * n as f32 * 0.5 + k as f32) * std::f32::consts::PI).sin();
                (a.lerp(e, u), out * (0.012 * fold), 0.14 + 0.02 * fold)
            };
            let (p0, o0, d0) = f(i);
            let (p1, o1, d1) = f(i + 1);
            m.quad([p0, p1, p1 + o1 - Vec3::Y * d1, p0 + o0 - Vec3::Y * d0], out);
        }
    }
}

/// Тюк товара (шерсть, лён, войлок) в обёртке из мешковины, перетянутый верёвкой крест-накрест:
/// скруглённые набитые бока, бугры, осевший верх. `lo`/`hi` — габарит; ось длины — та, что длиннее
/// по X/Z. Голые белые кубы в таможне и на складах читались пустышками.
pub fn bale(b: &mut Builder, lo: Vec3, hi: Vec3, seed: u32) {
    let c = (lo + hi) * 0.5;
    let h = (hi - lo) * 0.5;
    let r = h.min_element().min(0.16) * 0.75;
    let ph = (seed % 89) as f32 * 0.53;
    // Точки по оси: края скругления гуще, середина реже.
    let ticks = |e: f32| -> Vec<f32> {
        let k = e - r;
        let mut t = vec![-e, -k - r * 0.62, -k - r * 0.25, -k];
        let mid = 4;
        for i in 1..mid {
            t.push(-k + 2.0 * k * i as f32 / mid as f32);
        }
        t.extend([k, k + r * 0.25, k + r * 0.62, e]);
        t
    };
    let inner = h - Vec3::splat(r);
    let shape = |s: Vec3| -> (Vec3, Vec3) {
        let q = s.clamp(-inner, inner);
        let d = (s - q).normalize_or(Vec3::Y);
        // Набитые бока выпирают, верх осел; бугры от свёрнутой шерсти.
        let fu = (1.0 - (q / inner.max(Vec3::splat(0.01))).powf(2.0).min(Vec3::ONE)).max(Vec3::ZERO);
        let bulge = 0.025 * (fu.x * fu.y + fu.y * fu.z + fu.x * fu.z) * if d.y > 0.5 { -0.6 } else { 1.0 };
        let lump = 0.008 * ((s.x * 11.0 + ph).sin() * (s.z * 9.0 + ph * 1.3).sin() + (s.y * 13.0 + ph * 0.7).sin());
        (c + q + d * (r + bulge + lump), d)
    };
    let m = b.mesh(Mat::Sacking);
    // Шесть граней сеткой: ось грани `a`, знак `sg`, две другие оси — по сетке.
    for a in 0..3usize {
        for sg in [-1.0f32, 1.0] {
            let (u, v) = ((a + 1) % 3, (a + 2) % 3);
            let tu = ticks(h[u]);
            let tv = ticks(h[v]);
            let mut ids = vec![vec![0u32; tv.len()]; tu.len()];
            for (i, &x) in tu.iter().enumerate() {
                for (j, &y) in tv.iter().enumerate() {
                    let mut s = Vec3::ZERO;
                    s[a] = sg * h[a];
                    s[u] = x;
                    s[v] = y;
                    let (pnt, nrm) = shape(s);
                    ids[i][j] = m.vert(pnt, nrm, Vec2::new(x, y));
                }
            }
            for i in 0..tu.len() - 1 {
                for j in 0..tv.len() - 1 {
                    let (p0, p1, p2, p3) = (ids[i][j], ids[i + 1][j], ids[i + 1][j + 1], ids[i][j + 1]);
                    // Обход наружу: для оси a с осями (u, v) по правилу правой руки нормаль = sg * a.
                    if sg > 0.0 {
                        m.index_tri(p0, p1, p2);
                        m.index_tri(p0, p2, p3);
                    } else {
                        m.index_tri(p0, p2, p1);
                        m.index_tri(p0, p3, p2);
                    }
                }
            }
        }
    }
    // Верёвка: две перетяжки поперёк длинной оси и одна вдоль — по поверхности тюка.
    let long = if h.x >= h.z { 0usize } else { 2 };
    let cross_ax = 2 - long;
    let band = |b: &mut Builder, ax: usize, at: f32| {
        let (u, v) = if ax == 0 { (1usize, 2usize) } else if ax == 2 { (0, 1) } else { (0, 2) };
        let pts: Vec<Vec3> = (0..=28).map(|i| {
            let t = i as f32 / 28.0 * std::f32::consts::TAU;
            let mut s = Vec3::ZERO;
            s[ax] = at;
            // Точка на «квадрате» периметра сечения, дальше — проекция на скруглённый тюк.
            let (cu, cv) = (t.cos(), t.sin());
            let k = cu.abs().max(cv.abs());
            s[u] = cu / k * h[u];
            s[v] = cv / k * h[v];
            let (pnt, nrm) = shape(s);
            // Мешковина раздута сдвигом против мерцания на 1,65 см (depth_rank) — верёвка поверх.
            pnt + nrm * 0.024
        }).collect();
        let mut axis = Vec3::ZERO;
        axis[ax] = 1.0;
        b.mesh(Mat::Rope).beam_path(&pts, 0.008, 0.008, axis);
    };
    for f in [-0.45f32, 0.45] {
        band(b, long, f * h[long]);
    }
    band(b, cross_ax, 0.0);
}

/// `side`, высота `h`, толщина `t` от стены (по `out`).
pub fn pillow_wall(b: &mut Builder, mat: Mat, top: Vec3, side: Vec3, out: Vec3, w: f32, h: f32, t: f32) {
    let (nu, nv) = (8usize, 8usize);
    let m = b.mesh(mat);
    for face in [1.0f32, -1.0] {
        let pos = |i: usize, k: usize| {
            let u = i as f32 / nu as f32 * 2.0 - 1.0;
            let v = k as f32 / nv as f32;
            let width = w * 0.5 * (0.55 + 0.45 * (v * 1.6).min(1.0));
            let bulge = t * (1.0 - u * u).max(0.0).sqrt() * (std::f32::consts::PI * v).sin().max(0.0).sqrt();
            top + side * (u * width) - Vec3::Y * (h * v) + out * (t * 0.5 + face * bulge * 0.5)
        };
        let mut ids = vec![vec![0u32; nv + 1]; nu + 1];
        for i in 0..=nu {
            for k in 0..=nv {
                let du = pos((i + 1).min(nu), k) - pos(i.saturating_sub(1), k);
                let dv = pos(i, (k + 1).min(nv)) - pos(i, k.saturating_sub(1));
                let mut n = du.cross(dv).normalize_or(out * face);
                if n.dot(out * face) < 0.0 {
                    n = -n;
                }
                let p = pos(i, k);
                ids[i][k] = m.vert(p, n, Vec2::new(i as f32 * w / nu as f32, k as f32 * h / nv as f32));
            }
        }
        for i in 0..nu {
            for k in 0..nv {
                let (a, c, d, e) = (ids[i][k], ids[i + 1][k], ids[i + 1][k + 1], ids[i][k + 1]);
                let flip = ((pos(i + 1, k) - pos(i, k)).cross(pos(i, k + 1) - pos(i, k)).dot(out * face) > 0.0) as u8;
                if flip == 1 {
                    m.index_tri(a, c, d);
                    m.index_tri(a, d, e);
                } else {
                    m.index_tri(a, d, c);
                    m.index_tri(a, e, d);
                }
            }
        }
    }
}

/// Мягкое тело — тюфяк, подушка, сложенное одеяло, мешок на боку: плоское дно на `y0`,
/// верх поднимается на `h` с округлыми краями (не коробка с острыми рёбрами).
pub fn pillow(b: &mut Builder, mat: Mat, r: Rect, y0: f32, h: f32) {
    let (nx, nz) = (((r.w() / 0.08).ceil() as usize).clamp(4, 24), ((r.d() / 0.08).ceil() as usize).clamp(4, 24));
    let rr = (h * 1.1).min(r.w() * 0.45).min(r.d() * 0.45);
    // Высота над дном: в середине — h, к краю спадает по четверти круга радиуса rr.
    let height = |x: f32, z: f32| {
        let e = (x - r.x0).min(r.x1 - x).min(z - r.z0).min(r.z1 - z).max(0.0);
        let t = (e / rr).min(1.0);
        let sag = 1.0 - 0.06 * ((x - r.cx()) / (r.w() * 0.5)).powi(2) - 0.04 * ((z - r.cz()) / (r.d() * 0.5)).powi(2);
        h * (1.0 - (1.0 - t).powi(2)).sqrt() * sag
    };
    // Сетка гуще у краёв: там и изгиб.
    let coord = |a: f32, c: f32, n: usize, k: usize| {
        let t = k as f32 / n as f32;
        let s = 0.5 - 0.5 * (std::f32::consts::PI * t).cos();
        let u = t * 0.4 + s * 0.6;
        a + (c - a) * u
    };
    let m = b.mesh(mat);
    let mut ids = vec![vec![0u32; nz + 1]; nx + 1];
    for i in 0..=nx {
        for k in 0..=nz {
            let (x, z) = (coord(r.x0, r.x1, nx, i), coord(r.z0, r.z1, nz, k));
            let e = 0.01;
            let n = Vec3::new(height(x - e, z) - height(x + e, z), 2.0 * e, height(x, z - e) - height(x, z + e)).normalize_or(Vec3::Y);
            ids[i][k] = m.vert(Vec3::new(x, y0 + height(x, z), z), n, Vec2::new(x - r.x0, z - r.z0));
        }
    }
    for i in 0..nx {
        for k in 0..nz {
            m.index_tri(ids[i][k], ids[i][k + 1], ids[i + 1][k + 1]);
            m.index_tri(ids[i][k], ids[i + 1][k + 1], ids[i + 1][k]);
        }
    }
}

/// Сундук.
/// Сундук, который можно обыскать (добыча — по текущей таблице сборщика).
pub fn chest(b: &mut Builder, p: Vec3, along_x: bool) {
    chest_body(b, p, along_x);
    b.container(p + Vec3::Y * 0.7, "Сундук");
}

/// Только сам сундук (без добычи): ящик на ножках, выступающая крышка, железные полосы,
/// петли и накладка замка.
pub fn chest_body(b: &mut Builder, p: Vec3, along_x: bool) {
    let (hx, hz) = if along_x { (0.5, 0.3) } else { (0.3, 0.5) };
    hidden(b, Vec3::new(p.x - hx, 0.0, p.z - hz), Vec3::new(p.x + hx, 0.57, p.z + hz));
    let m = b.mesh(Mat::Wood);
    // Ножки-бруски и корпус.
    for (sx, sz) in [(-1.0f32, -1.0f32), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
        let c = Vec3::new(p.x + sx * (hx - 0.05), 0.0, p.z + sz * (hz - 0.05));
        m.cuboid(c - Vec3::new(0.05, 0.0, 0.05), c + Vec3::new(0.05, 0.06, 0.05));
    }
    m.cuboid(Vec3::new(p.x - hx + 0.012, 0.04, p.z - hz + 0.012), Vec3::new(p.x + hx - 0.012, 0.44, p.z + hz - 0.012));
    // Крышка: шире корпуса, с двускатной «спинкой».
    m.cuboid(Vec3::new(p.x - hx, 0.445, p.z - hz), Vec3::new(p.x + hx, 0.52, p.z + hz));
    let (lx, lz) = if along_x { (hx, hz * 0.55) } else { (hx * 0.55, hz) };
    m.cuboid(Vec3::new(p.x - lx, 0.52, p.z - lz), Vec3::new(p.x + lx, 0.57, p.z + lz));
    let i = b.mesh(Mat::Iron);
    let e = 0.006;
    // Полосы поперёк сундука (через корпус и крышку), петли и замок.
    for s in [-0.62f32, 0.62] {
        if along_x {
            let x = p.x + s * hx;
            i.cuboid(Vec3::new(x - 0.025, 0.04, p.z - hz + 0.012 - e), Vec3::new(x + 0.025, 0.44, p.z + hz - 0.012 + e));
            i.cuboid(Vec3::new(x - 0.025, 0.445, p.z - hz - e), Vec3::new(x + 0.025, 0.52 + e, p.z + hz + e));
        } else {
            let z = p.z + s * hz;
            i.cuboid(Vec3::new(p.x - hx + 0.012 - e, 0.04, z - 0.025), Vec3::new(p.x + hx - 0.012 + e, 0.44, z + 0.025));
            i.cuboid(Vec3::new(p.x - hx - e, 0.445, z - 0.025), Vec3::new(p.x + hx + e, 0.52 + e, z + 0.025));
        }
    }
    for s in [-1.0f32, 1.0] {
        if along_x {
            let z = p.z + s * hz;
            i.cuboid(Vec3::new(p.x - 0.045, 0.33, z - 0.012 - e), Vec3::new(p.x + 0.045, 0.5, z + e));
        } else {
            let x = p.x + s * hx;
            i.cuboid(Vec3::new(x - 0.012 - e, 0.33, p.z - 0.045), Vec3::new(x + e, 0.5, p.z + 0.045));
        }
    }
}

/// Стеллаж: четыре стойки, полки из досок, по бокам — перекладины; на полках товар по роду
/// `wares`: `Canvas` — свитки (стопками) и кодексы, `Ceramic` — кувшины, стопки мисок,
/// горшки с крышками, `Leather` — сложенные кожи и сумы, прочее — сосуды из этого материала.
/// Раньше на всех полках стояли одинаковые «кувшины», и свитки в библиотеке были белыми
/// сосудами.
pub fn shelf(b: &mut Builder, r: Rect, levels: usize, rng: &mut Rng, wares: Mat) {
    let top = 0.4 + 0.5 * levels as f32;
    b.invisible.push(Aabb::new(r.min3(0.0), r.max3(top)));
    let along_x = r.w() > r.d();
    let (len, depth) = if along_x { (r.w(), r.d()) } else { (r.d(), r.w()) };
    let at = |t: f32, dd: f32, y: f32| if along_x { Vec3::new(r.x0 + t, y, r.z0 + dd) } else { Vec3::new(r.x0 + dd, y, r.z0 + t) };
    let along = if along_x { Vec3::X } else { Vec3::Z };
    let across = if along_x { Vec3::Z } else { Vec3::X };
    let m = b.mesh(Mat::Wood);
    for (t, dd) in [(0.0, 0.0), (len, 0.0), (0.0, depth), (len, depth)] {
        let c = at(t.clamp(0.025, len - 0.025), dd.clamp(0.025, depth - 0.025), 0.0);
        m.cuboid(c - Vec3::new(0.025, 0.0, 0.025), c + Vec3::new(0.025, top + 0.02, 0.025));
    }
    // Длинный стеллаж делится на пролёты: промежуточные стойки спереди и сзади полок
    // (полки прибиты к ним), иначе четырёхметровые доски висели без опоры.
    let bays = (len / 1.0).round().max(1.0) as usize;
    for k in 1..bays {
        let t = len * k as f32 / bays as f32;
        for (d0, d1) in [(-0.04, 0.0), (depth, depth + 0.04)] {
            let (a, c) = (at(t - 0.025, d0, 0.0), at(t + 0.025, d1, top + 0.02));
            m.cuboid(a.min(c), a.max(c));
        }
    }
    for k in 0..levels {
        let y = 0.4 + 0.5 * k as f32;
        m.cuboid(r.min3(y - 0.035), r.max3(y));
        // Бортик сзади и перекладины по бокам — полки держатся, а не висят на двух стойках.
        let (b0, b1) = (at(0.03, depth - 0.02, y), at(len - 0.03, depth - 0.02, y));
        m.beam_along(b0 + Vec3::Y * 0.05, b1 + Vec3::Y * 0.05, 0.012, 0.03, Vec3::Y);
        for t in [0.025, len - 0.025] {
            m.beam_along(at(t, 0.02, y + 0.2), at(t, depth - 0.02, y + 0.2), 0.012, 0.012, Vec3::Y);
        }
    }
    m.cuboid(r.min3(top - 0.02), r.max3(top + 0.01));
    for k in 0..levels {
        let y = 0.4 + 0.5 * k as f32;
        let mut t = 0.08;
        while t < len - 0.1 {
            if rng.chance(0.15) {
                t += 0.18;
                continue;
            }
            let p = at(t, depth * 0.5, y);
            let used = match wares {
                Mat::Canvas => {
                    if rng.chance(0.25) {
                        // Кодекс плашмя: кожаный переплёт, обрез страниц.
                        let (w, h, th) = (rng.range(0.16, 0.22), (depth - 0.08).min(0.26), rng.range(0.04, 0.07));
                        let c = p + along * (w * 0.5);
                        let half = (along * (w * 0.5) + across * (h * 0.5)).abs();
                        let inset = Vec3::new(0.008, 0.0, 0.008);
                        let lm = b.mesh(Mat::Leather);
                        lm.cuboid(c - half, c + half + Vec3::Y * 0.008);
                        lm.cuboid(c - half + Vec3::Y * (th - 0.008), c + half + Vec3::Y * th);
                        // Корешок — по ближнему к началу полки краю.
                        let sp = c - along * (w * 0.5);
                        lm.cuboid(sp - (across * (h * 0.5)).abs(), sp + (across * (h * 0.5)).abs() + along.abs() * 0.01 + Vec3::Y * th);
                        b.mesh(Mat::Canvas).cuboid(c - half + inset + Vec3::Y * 0.008, c + half - inset + Vec3::Y * (th - 0.008));
                        w + 0.04
                    } else {
                        // Стопка свитков поперёк полки: торцы с деревянными навершиями.
                        let n = 2 + rng.int(3) as usize;
                        let rr = rng.range(0.022, 0.034);
                        let ln = (depth - 0.06).min(rng.range(0.24, 0.32));
                        let mut placed = 0.0f32;
                        for row in 0..2usize {
                            let cnt = if row == 0 { n } else { n.saturating_sub(1) };
                            for i in 0..cnt {
                                let x = t + rr + (i as f32 + row as f32 * 0.5) * rr * 2.05;
                                let c = at(x, depth * 0.5, y + rr + row as f32 * rr * 1.7);
                                let a0 = c - across * (ln * 0.5);
                                let a1 = c + across * (ln * 0.5);
                                rod(b, Mat::Canvas, a0, a1, rr, 9);
                                for (e, s) in [(a0, -1.0f32), (a1, 1.0)] {
                                    rod(b, Mat::Wood, e, e + across * (s * 0.02), rr * 0.45, 6);
                                }
                                placed = placed.max(x + rr - t);
                            }
                        }
                        placed + 0.03
                    }
                }
                Mat::Ceramic => match rng.int(4) {
                    0 => {
                        super::cozy::bowl_stack(b, p + along * 0.1, 2 + rng.int(4) as usize);
                        0.22
                    }
                    1 => {
                        super::cozy::lidded_pot(b, p + along * 0.1);
                        0.22
                    }
                    _ => {
                        let h = rng.range(0.14, 0.3);
                        jug(b, p + along * (h * 0.35), h, Mat::Ceramic);
                        h * 0.7 + 0.06
                    }
                },
                Mat::Leather => {
                    // Сложенные кожи стопкой.
                    let (w, n) = (rng.range(0.25, 0.4), 2 + rng.int(3) as usize);
                    for i in 0..n {
                        let c0 = at(t, 0.04, y + 0.002 + i as f32 * 0.035);
                        let c1 = at(t + w, depth - 0.04, y);
                        let rr = Rect::new(c0.x.min(c1.x), c0.z.min(c1.z), c0.x.max(c1.x), c0.z.max(c1.z));
                        pillow(b, Mat::Leather, rr.inset(0.01 * i as f32), y + i as f32 * 0.035, 0.032);
                    }
                    w + 0.05
                }
                _ => {
                    let h = rng.range(0.14, 0.3);
                    jug(b, p + along * (h * 0.35), h, wares);
                    h * 0.7 + 0.06
                }
            };
            t += used.max(0.1);
        }
    }
}

/// Круглый стержень (свиток, навершие, прут) от `a` до `c`, с торцами.
pub fn rod(b: &mut Builder, mat: Mat, a: Vec3, c: Vec3, r: f32, sides: usize) {
    let len = a.distance(c);
    if len < 1e-3 {
        return;
    }
    let d = (c - a) / len;
    let up = if d.y.abs() > 0.9 { Vec3::X } else { Vec3::Y };
    let s = d.cross(up).normalize();
    let w = s.cross(d);
    let m = b.mesh(mat);
    let ids: Vec<(u32, u32)> = (0..=sides)
        .map(|k| {
            let ang = TAU * k as f32 / sides as f32;
            let dir = s * ang.cos() + w * ang.sin();
            let v = ang * r;
            (m.vert(a + dir * r, dir, Vec2::new(0.0, v)), m.vert(c + dir * r, dir, Vec2::new(len, v)))
        })
        .collect();
    for k in 0..sides {
        let ((a0, b0), (a1, b1)) = (ids[k], ids[k + 1]);
        m.index_tri(a0, b0, b1);
        m.index_tri(a0, b1, a1);
    }
    for (e, out) in [(a, -d), (c, d)] {
        let cv = m.vert(e, out, Vec2::ZERO);
        let rim: Vec<u32> = (0..=sides).map(|k| {
            let ang = TAU * k as f32 / sides as f32;
            m.vert(e + (s * ang.cos() + w * ang.sin()) * r, out, Vec2::new(ang.cos() * r, ang.sin() * r))
        }).collect();
        for k in 0..sides {
            if out.dot(d) > 0.0 {
                m.index_tri(cv, rim[k + 1], rim[k]);
            } else {
                m.index_tri(cv, rim[k], rim[k + 1]);
            }
        }
    }
}

/// Очаг: каменное кольцо с углями.
pub fn hearth(b: &mut Builder, p: Vec3) {
    b.hearths.push(p);
    let mut rng = Rng::new(((p.x * 13.0 + p.z * 7.0) as i32 as u32) ^ 0x4EA7);
    // Очаг на полу: кольцо из обожжённых камней, внутри — зола, головни и угли. Не точёное
    // «блюдце», а сложенные руками камни (у каждого свой размер и наклон).
    ash_bed(b, p, 0.5, &mut rng);
    let n = 12;
    for k in 0..n {
        let a = TAU * k as f32 / n as f32 + rng.range(-0.08, 0.08);
        let r = 0.52 + rng.range(-0.03, 0.04);
        let size = rng.range(0.1, 0.14);
        let mat = if rng.chance(0.35) { Mat::Limestone } else { Mat::Rubble };
        stone(b, mat, p + Vec3::new(a.cos() * r, size * 0.45, a.sin() * r), size, &mut rng);
    }
    embers(b, p, 0.32, &mut rng);
    // Без коллизии, как и раньше: камни по колено не выше ступеньки, а места (грот, дом)
    // часто ставят точку прямо у очага.
}

/// Зола и сажа под костром: неровное пятно (не круг), к краю светлее.
pub fn ash_bed(b: &mut Builder, p: Vec3, r: f32, rng: &mut Rng) {
    let n = 14;
    // Под открытым небом зола лежит по склону (ровный диск на скате торчал «жерновом» с
    // толстым краем); в доме пол ровный.
    let local = b.local;
    let lay = move |q: Vec3, lift: f32| if local { Vec3::new(q.x, p.y + lift, q.z) } else { Vec3::new(q.x, crate::level::ground_y(q.x, q.z) + lift, q.z) };
    let rim: Vec<f32> = (0..n).map(|_| r * rng.range(0.85, 1.12)).collect();
    let ring = |f: f32, lift: f32| -> Vec<Vec3> {
        (0..n).map(|k| {
            let a = TAU * k as f32 / n as f32;
            lay(p + Vec3::new(a.cos(), 0.0, a.sin()) * (rim[k] * f), lift)
        }).collect()
    };
    let (outer, inner) = (ring(1.0, 0.012), ring(0.5, 0.02));
    let c = lay(p, 0.024);
    let m = b.mesh(Mat::Soot);
    for k in 0..n {
        let j = (k + 1) % n;
        m.tri(c, inner[j], inner[k], Vec3::Y);
        m.tri(inner[k], inner[j], outer[j], Vec3::Y);
        m.tri(inner[k], outer[j], outer[k], Vec3::Y);
    }
}

/// Угли и головни в очаге: тлеющая середина, обугленные поленья крест-накрест, мелкие угольки.
pub fn embers(b: &mut Builder, p: Vec3, r: f32, rng: &mut Rng) {
    b.mesh(Mat::Coals).lathe(p + Vec3::Y * 0.015, &[(0.0, 0.0), (r, 0.0), (r * 0.7, 0.04), (0.0, 0.07)], 10);
    for k in 0..3 {
        let a = TAU * k as f32 / 3.0 + rng.range(0.0, 0.6);
        let d = Vec3::new(a.cos(), 0.0, a.sin());
        let (a0, a1) = (p + d * (r * 1.2) + Vec3::Y * 0.04, p - d * (r * 0.35) + Vec3::Y * 0.09);
        charred_log(b, a0, a1, rng.range(0.035, 0.05), (k as u32).wrapping_add((p.x * 3.0) as i32 as u32));
    }
    for _ in 0..6 {
        let a = rng.range(0.0, TAU);
        let d = rng.range(0.0, r * 0.8);
        stone(b, Mat::Soot, p + Vec3::new(a.cos() * d, 0.04, a.sin() * d), rng.range(0.025, 0.045), rng);
    }
}

/// Головня: бревно, обугленное к горящему концу (`c`): кора к комлю, уголь — к огню.
pub fn charred_log(b: &mut Builder, a: Vec3, c: Vec3, r: f32, seed: u32) {
    let mid = a + (c - a) * 0.45;
    log(b, a, mid, r, r * 0.97, seed);
    let m = b.mesh(Mat::Soot);
    let d = (c - mid).normalize_or_zero();
    let up = if d.y.abs() > 0.9 { Vec3::X } else { Vec3::Y };
    let s = d.cross(up).normalize_or_zero();
    let w = s.cross(d);
    let sides = 7;
    let ring = |q: Vec3, rr: f32| -> Vec<Vec3> { (0..=sides).map(|k| q + (s * (TAU * k as f32 / sides as f32).cos() + w * (TAU * k as f32 / sides as f32).sin()) * rr).collect() };
    let (r0, r1) = (ring(mid - d * 0.01, r * 0.99), ring(c, r * 0.55));
    for k in 0..sides {
        m.quad([r0[k], r0[k + 1], r1[k + 1], r1[k]], (r0[k] + r0[k + 1]) * 0.5 - mid);
    }
    m.disc(c, r * 0.55, sides, true);
}

/// Окатанный камень (булыжник, камень очага, кусок породы): неровный многогранник со
/// сглаженными рёбрами, приплюснутый; у каждого своя форма.
pub fn stone(b: &mut Builder, mat: Mat, c: Vec3, size: f32, rng: &mut Rng) {
    use std::f32::consts::PI;
    let (seg, rows) = (7usize, 5usize);
    let yaw = rng.range(0.0, TAU);
    let flat = rng.range(0.5, 0.8);
    let stretch = rng.range(0.8, 1.35);
    let scale = Vec3::new(stretch, flat, 1.0);
    let (sy, cy) = yaw.sin_cos();
    let rot = |v: Vec3| Vec3::new(v.x * cy - v.z * sy, v.y, v.x * sy + v.z * cy);
    let mut pts = vec![vec![Vec3::ZERO; seg]; rows + 1];
    let mut nrm = vec![vec![Vec3::Y; seg]; rows + 1];
    for i in 0..=rows {
        let lat = -PI / 2.0 + PI * i as f32 / rows as f32;
        for k in 0..seg {
            let lon = TAU * k as f32 / seg as f32 + if i % 2 == 0 { 0.0 } else { 0.45 };
            let r = size * rng.range(0.78, 1.1) * if i == 0 || i == rows { 0.45 } else { 1.0 };
            let unit = Vec3::new(lat.cos() * lon.cos(), lat.sin(), lat.cos() * lon.sin());
            pts[i][k] = c + rot(unit * scale * r);
            nrm[i][k] = rot(unit / scale).normalize();
        }
    }
    let m = b.mesh(mat);
    for i in 0..rows {
        for k in 0..seg {
            let q = [(i, k), (i + 1, k), (i + 1, (k + 1) % seg), (i, (k + 1) % seg)];
            let face = (pts[q[1].0][q[1].1] - pts[q[0].0][q[0].1]).cross(pts[q[2].0][q[2].1] - pts[q[0].0][q[0].1]).normalize_or_zero();
            let ids: Vec<u32> = q.iter().map(|&(a, cc)| {
                let n = (nrm[a][cc] * 0.55 + face * 0.45).normalize_or(nrm[a][cc]);
                let p = pts[a][cc];
                m.vert(p, n, Vec2::new(p.x + p.z, p.y))
            }).collect();
            m.index_tri(ids[0], ids[1], ids[2]);
            m.index_tri(ids[0], ids[2], ids[3]);
        }
    }
}

/// Костёр под открытым небом: кольцо камней (сканы), зола, угли, шалашик из поленьев, огонь
/// и свет. `ring` — радиус кольца камней (0,85 — обычный костёр стана).
pub fn campfire(b: &mut Builder, p: Vec3, ring: f32) {
    b.at(p.x, p.z);
    b.hearths.push(p);
    let mut rng = Rng::new(((p.x * 7.0 + p.z * 3.0) as i32 as u32) ^ 0xF1DE);
    ash_bed(b, p, ring * 0.9, &mut rng);
    let n = ((ring * TAU / 0.48).round() as usize).max(8);
    for k in 0..n {
        let a = TAU * k as f32 / n as f32 + rng.range(-0.1, 0.1);
        let q = p + Vec3::new(a.cos(), 0.0, a.sin()) * ring;
        let y = if b.local { 0.0 } else { crate::level::ground_y(q.x, q.z) };
        b.plant(PlantKind::Rock, Vec3::new(q.x, y - 0.02, q.z), rng.range(0.3, 0.42), rng.range(0.0, TAU), rng.int(64) as u32);
    }
    embers(b, p, ring * 0.42, &mut rng);
    // Шалашик из поленьев: верхушки сведены над серединой, концы обуглены.
    for k in 0..5 {
        let a = TAU * k as f32 / 5.0 + 0.3 + rng.range(-0.15, 0.15);
        let d = Vec3::new(a.cos(), 0.0, a.sin());
        let foot = p + d * (ring * 0.62) + Vec3::Y * 0.03;
        let top = p + d * 0.06 + Vec3::Y * (ring * 0.62);
        charred_log(b, foot, top, rng.range(0.04, 0.06), 7000 + k);
    }
    // Огонь — языки пламени прямо над углями, без держателя (раньше факел на подставке).
    b.fire(p + Vec3::Y * 0.06, ring * 0.42);
    hidden(b, p - Vec3::new(ring, 0.0, ring), p + Vec3::new(ring, 0.3, ring));
}

/// Тренога из трёх жердей, связанных ремнём у вершины, на цепи — котёл с дужкой. Жерди —
/// окорённый кругляк и выходят за вязку (так треногу и ставят); котёл — кованый, закопчённый
/// снизу, с толстым краем, внутри — варево.
pub fn tripod_cauldron(b: &mut Builder, p: Vec3) {
    let mut rng = Rng::new(((p.x * 11.0 + p.z * 5.0) as i32 as u32) ^ 0x7121);
    // Под котлом огонь невысокий: языки лижут дно, а не встают сквозь котёл.
    if let Some(f) = b.torches.iter_mut().rev().find(|t| t.fire > 0.0 && Vec2::new(t.pos.x - p.x, t.pos.z - p.z).length() < 0.3) {
        f.fire = f.fire.min(0.2);
    }
    let apex = p + Vec3::Y * 1.65;
    for k in 0..3 {
        let a = TAU * k as f32 / 3.0 + 0.35 + rng.range(-0.08, 0.08);
        let d = Vec3::new(a.cos(), 0.0, a.sin());
        let foot = p + d * 0.78 - Vec3::Y * 0.06;
        let dir = (apex - foot).normalize();
        let top = apex + dir * 0.22 + d * -0.03;
        log(b, foot, top, 0.034, 0.026, 7300 + k);
    }
    // Вязка: несколько витков ремня вокруг сведённых жердей.
    for k in 0..4 {
        let y = apex + Vec3::Y * (0.03 * k as f32 - 0.05);
        b.mesh(Mat::Leather).lathe(y, &[(0.07, 0.0), (0.075, 0.008), (0.075, 0.018), (0.07, 0.026)], 9);
    }
    // Цепь: звенья поочерёдно в двух плоскостях.
    let hook_y = 0.98;
    let n = ((apex.y - p.y - hook_y) / 0.055) as usize;
    for k in 0..n {
        let c = apex - Vec3::Y * (0.06 + 0.055 * k as f32);
        chain_link(b, c, k % 2 == 0);
    }
    // Котёл: кованый, с отбортованным краем; внутри — похлёбка.
    let base = p + Vec3::Y * 0.42;
    let outer = [(0.0, 0.0), (0.12, 0.005), (0.22, 0.05), (0.28, 0.14), (0.3, 0.24), (0.29, 0.33), (0.275, 0.37), (0.29, 0.385), (0.295, 0.395)];
    b.mesh(Mat::Iron).lathe(base, &outer, 18);
    // Изнанка стенок и край — чтобы сверху был виден толстый обод, а не лист.
    b.mesh(Mat::Iron).lathe_arc(base, &[(0.0, 0.03), (0.2, 0.07), (0.265, 0.2), (0.27, 0.34), (0.272, 0.38), (0.295, 0.395)], 0.0, TAU, 18, true);
    b.mesh(Mat::Soot).lathe(base - Vec3::Y * 0.003, &[(0.0, 0.0), (0.123, 0.004), (0.223, 0.049), (0.283, 0.14), (0.296, 0.2)], 18);
    // Похлёбка — бурая, не жёлтая (хлебный цвет в котле светился).
    b.mesh(Mat::Leather).lathe(base + Vec3::Y * 0.27, &[(0.0, 0.0), (0.268, 0.0), (0.262, 0.004), (0.0, 0.01)], 16);
    // Ушки и дужка: дуга от ушка до ушка, на крюке цепи.
    let m = b.mesh(Mat::Iron);
    let ear = |s: f32| base + Vec3::new(s * 0.3, 0.36, 0.0);
    for s in [-1.0f32, 1.0] {
        m.cuboid(ear(s) - Vec3::new(0.012, 0.03, 0.025), ear(s) + Vec3::new(0.012, 0.03, 0.025));
    }
    let top = Vec3::new(p.x, p.y + hook_y, p.z);
    let pts: Vec<Vec3> = (0..=10).map(|k| {
        let t = k as f32 / 10.0 * std::f32::consts::PI;
        let e = ear(-1.0);
        let x = -t.cos() * 0.31;
        let y = e.y + (top.y - e.y) * t.sin();
        Vec3::new(p.x + x, y, p.z)
    }).collect();
    m.beam_path(&pts, 0.006, 0.006, Vec3::Z);
    hidden(b, p - Vec3::new(0.32, 0.0, 0.32), p + Vec3::new(0.32, 0.85, 0.32));
}

/// Звено цепи: вытянутое кольцо из прутка; `turn` — повёрнуто на четверть.
fn chain_link(b: &mut Builder, c: Vec3, turn: bool) {
    let (w, h) = (0.018, 0.035);
    let side = if turn { Vec3::X } else { Vec3::Z };
    let pts: Vec<Vec3> = (0..=10).map(|k| {
        let a = TAU * k as f32 / 10.0;
        c + side * (a.cos() * w) + Vec3::Y * (a.sin() * h)
    }).collect();
    let n = side.cross(Vec3::Y);
    b.mesh(Mat::Iron).beam_path(&pts, 0.004, 0.004, n);
}

/// Хлебная печь во дворе: на бутовом подиуме с плитой — глиняный купол ручной лепки (не
/// точёный, с подтёками обмазки), спереди арка устья с закопчённым сводом и тёмным нутром,
/// наверху дымник. У устья — зола, рядом прислонены лопата для хлеба и глиняная заслонка.
/// Белое гладкое «яйцо» без устья было пустышкой. `out` — куда смотрит устье.
pub fn bread_oven(b: &mut Builder, p: Vec3, r: f32, out: Vec3) {
    let out = out.with_y(0.0).normalize_or(Vec3::X);
    let side = Vec3::Y.cross(out);
    let ph = (p.x * 3.7 + p.z * 1.3).sin() * 3.0;
    let plinth_h = 0.55;
    let half = r * 0.98;
    // Спереди подиум длиннее: рабочий уступ перед устьем, куда выгребают золу.
    let ledge = 0.22;
    hidden(b, Vec3::new(p.x - half - ledge, p.y, p.z - half - ledge), Vec3::new(p.x + half + ledge, p.y + plinth_h + r * 0.85, p.z + half + ledge));
    // Подиум: бутовая кладка и известняковая плита сверху с напуском.
    let corners = |h: f32, e: f32| {
        let f = half + e + ledge;
        [p - out * (half + e) - side * (half + e), p + out * f - side * (half + e), p + out * f + side * (half + e), p - out * (half + e) + side * (half + e)].map(|q| q + Vec3::Y * h)
    };
    {
        let m = b.mesh(Mat::Rubble);
        let lo = corners(0.0, 0.0);
        let hi = corners(plinth_h - 0.07, 0.0);
        for k in 0..4 {
            let (a, c) = (lo[k], lo[(k + 1) % 4]);
            let (a2, c2) = (hi[k], hi[(k + 1) % 4]);
            let n = (c - a).cross(Vec3::Y).normalize_or(Vec3::X);
            m.quad([a, c, c2, a2], n);
        }
        let m = b.mesh(Mat::Limestone);
        let top = corners(plinth_h, 0.04);
        let low = corners(plinth_h - 0.07, 0.04);
        m.quad(top, Vec3::Y);
        for k in 0..4 {
            let n = (top[(k + 1) % 4] - top[k]).cross(Vec3::Y).normalize_or(Vec3::X);
            m.quad([low[k], low[(k + 1) % 4], top[(k + 1) % 4], top[k]], n);
        }
    }
    // Купол: обмазка из глины с соломой, чуть кривой; к макушке — дымник. Сдвинут назад,
    // чтобы спереди уместилось выступающее устье.
    let base = p + Vec3::Y * plinth_h - out * 0.08;
    let (rd, hd) = (r * 0.83, r * 0.76);
    let segs = 28;
    let rows = 9;
    let dome = move |a: f32, t: f32| -> Vec3 {
        let wob = 1.0 + 0.035 * (3.0 * a + ph).sin() + 0.02 * (5.0 * a + ph * 1.7).sin() * t;
        let e = t * 0.94 * FRAC_PI_2;
        let rr = rd * e.cos() * wob + 0.03 * (1.0 - t);
        let yy = hd * e.sin() * (1.0 + 0.03 * (2.0 * a + ph).cos());
        Vec3::new(a.cos() * rr, yy, a.sin() * rr)
    };
    let m = b.mesh(Mat::PlasterOchre);
    grid_shell(m, segs, rows, false, &|i, j| base + dome(TAU * i as f32 / segs as f32, j as f32 / rows as f32), &|i, j| Vec2::new(i as f32 / segs as f32 * TAU * rd, (rows - j) as f32 / rows as f32 * hd * 1.4));
    // Дымник: глиняное горлышко с закопчённым краем.
    let top_r = rd * (0.94 * FRAC_PI_2).cos();
    let top_y = hd * (0.94 * FRAC_PI_2).sin();
    b.mesh(Mat::PlasterOchre).lathe(base + Vec3::Y * (top_y - 0.03), &[(top_r + 0.02, 0.0), (0.09, 0.07), (0.085, 0.12)], 12);
    b.mesh(Mat::Soot).lathe_arc(base + Vec3::Y * (top_y + 0.09), &[(0.085, 0.03), (0.06, -0.12)], 0.0, TAU, 10, true);
    b.mesh(Mat::Coals).disc(base + Vec3::Y * (top_y - 0.03), 0.06, 8, true);
    // Устье: короткий выступающий «козырёк» из обмазки; свод внутри закопчён, в глубине —
    // тёмный под с углями. Задняя стенка лежит чуть перед куполом (с запасом на его кривизну),
    // так обмазка купола не закрывает проём.
    let (aw, ah) = (0.24f32, 0.34f32);
    let front = base + out * (rd + 0.2);
    let inside = base + out * (rd * 0.75);
    let arch = |c: Vec3, w: f32, h: f32, s: f32| -> Vec3 {
        let a = s * std::f32::consts::PI;
        let (x, y) = if a < 0.0 { (0.0, 0.0) } else { (a.cos(), a.sin()) };
        c + side * (x * w) + Vec3::Y * (h - w + y * w).max(0.0)
    };
    // Точка задней стенки за вершиной `q` лицевой арки: по глубине купола на её высоте.
    let back_of = |q: Vec3| -> Vec3 {
        let rel = q - base;
        let (x, y) = (rel.dot(side), rel.y);
        let e = (y / (hd * 0.97)).clamp(0.0, 0.999).asin();
        let rr = rd * 1.06 * e.cos() + 0.03;
        let d = (rr * rr - x * x).max(0.0).sqrt() + 0.008;
        base + side * x + Vec3::Y * y + out * d
    };
    let n = 10;
    {
        let m = b.mesh(Mat::PlasterOchre);
        // Лицевое кольцо арки (толщина 9 см).
        for k in 0..n {
            let (s0, s1) = (k as f32 / n as f32, (k + 1) as f32 / n as f32);
            let (i0, i1) = (arch(front, aw, ah, s0), arch(front, aw, ah, s1));
            let (o0, o1) = (arch(front, aw + 0.09, ah + 0.09, s0), arch(front, aw + 0.09, ah + 0.09, s1));
            m.quad([o0, o1, i1, i0], out);
            // Наружная поверхность козырька — уходит в купол.
            let (b0, b1) = (arch(inside, aw + 0.09, ah + 0.09, s0), arch(inside, aw + 0.09, ah + 0.09, s1));
            let up = ((o0 + o1) * 0.5 - (front + Vec3::Y * (ah - aw))).normalize_or(Vec3::Y);
            m.quad([b0, b1, o1, o0], up);
        }
        // Щёки арки до плиты.
        for sgn in [-1.0f32, 1.0] {
            let (i0, o0) = (front + side * (sgn * aw), front + side * (sgn * (aw + 0.09)));
            let (i1, o1) = (i0 + Vec3::Y * (ah - aw), o0 + Vec3::Y * (ah - aw));
            m.quad([o0, i0, i1, o1], out);
            let (bo0, bo1) = (inside + side * (sgn * (aw + 0.09)), inside + side * (sgn * (aw + 0.09)) + Vec3::Y * (ah - aw));
            m.quad([bo0, o0, o1, bo1], side * sgn);
        }
    }
    {
        // Туннель устья одной гладкой сеткой: правая щека, свод, левая щека — сажа.
        // Отдельные квады со своими нормалями расходились при сдвиге по глубине, светились щели.
        let path = |i: usize| -> Vec3 {
            match i {
                0 => front + side * aw,
                i if i == n + 2 => front - side * aw,
                i => arch(front, aw, ah, (i - 1) as f32 / n as f32),
            }
        };
        let m = b.mesh(Mat::Soot);
        grid_shell(m, n + 2, 1, true, &|i, j| if j == 0 { path(i) } else { back_of(path(i)) }, &|i, j| Vec2::new(i as f32 * 0.08, j as f32 * 0.2));
        // Под устья — закопчённая плита до самой задней стенки (по тем же точкам, что и туннель).
        let floor = |i: usize, j: usize| -> Vec3 {
            let q = path(i).with_y(front.y);
            (if j == 0 { q } else { back_of(q) }) + Vec3::Y * 0.008
        };
        grid_shell(m, n + 2, 1, false, &floor, &|i, j| Vec2::new(i as f32 * 0.06, j as f32 * 0.2));
        // Копоть над устьем: полоса по краю кольца и на козырьке сверху.
        let m = b.mesh(Mat::Soot);
        let ring = |j: usize, s: f32| -> Vec3 {
            match j {
                // С запасом в сантиметр: обмазку сдвиг против мерцания выносит вперёд, и
                // копоть в 3 мм пряталась под ней.
                0 => arch(front + out * 0.012, aw + 0.055, ah + 0.055, s),
                1 => arch(front + out * 0.012, aw + 0.102, ah + 0.102, s),
                _ => arch(front - out * 0.09, aw + 0.103, ah + 0.103, s),
            }
        };
        grid_shell(m, n, 2, false, &|i, j| ring(j, i as f32 / n as f32), &|i, j| Vec2::new(i as f32 * 0.08, j as f32 * 0.04));
        // Задняя стенка: угли и темнота в глубине — сеткой по кривизне купола, иначе
        // выпуклая обмазка пробивала плоскую стенку посередине.
        let m = b.mesh(Mat::Coals);
        let rws = 4usize;
        // Колонки стенки — по тем же точкам кромки, что и свод туннеля: иначе между ними
        // светились щели.
        let wall = |i: usize, j: usize| -> Vec3 {
            let q = path(i);
            back_of(q.with_y(front.y + (q.y - front.y) * j as f32 / rws as f32))
        };
        grid_shell(m, n + 2, rws, false, &wall, &|i, j| Vec2::new(i as f32 * 0.06, j as f32 * 0.08));
    }
    // На уступе перед устьем — зола; у подиума — лопата для хлеба и глиняная заслонка.
    let mut rng = Rng::new(((p.x * 11.0 + p.z * 5.0) as i32 as u32) ^ 0x0E77);
    let ash = p + Vec3::Y * (plinth_h + 0.004) + out * (half + ledge * 0.45);
    let mt = b.mesh(Mat::Soot);
    let pts: Vec<Vec3> = (0..14).map(|k| {
        let a = k as f32 / 14.0 * TAU;
        ash + (out * a.cos() * 0.06 + side * a.sin() * 0.15) * rng.range(0.45, 1.1)
    }).collect();
    for k in 0..14 {
        mt.tri(ash + Vec3::Y * 0.004, pts[(k + 1) % 14], pts[k], Vec3::Y);
    }
    // Лопата прислонена к подиуму сбоку: лопасть стоит на земле, черенок лежит на ребре
    // плиты и торчит вверх рядом с куполом, не касаясь его.
    let dir = (side + out * 0.6).normalize();
    let d_edge = (half + 0.04) / dir.dot(side);
    let edge = p + dir * d_edge + Vec3::Y * (plinth_h + 0.02);
    let foot = p + dir * (d_edge + 0.32) + Vec3::Y * 0.015;
    let ax = (edge - foot).normalize();
    let top = foot + ax * 1.55;
    pole(b, foot + ax * 0.36, top, 0.018);
    {
        let m = b.mesh(Mat::Wood);
        let across = ax.cross(dir).normalize_or(Vec3::X);
        let nrm = across.cross(ax).normalize_or(dir);
        let w = across * 0.14;
        let th = nrm * 0.008;
        let b1 = foot + ax * 0.38;
        m.quad([foot - w + th, foot + w + th, b1 + w * 0.6 + th, b1 - w * 0.6 + th], nrm);
        m.quad([foot - w - th, b1 - w * 0.6 - th, b1 + w * 0.6 - th, foot + w - th], -nrm);
    }
    // Заслонка — круглая глиняная плита с ручкой, лежит у подиума.
    let lid = p + out * (half + ledge + 0.32) - side * (half * 0.45);
    b.mesh(Mat::PlasterOchre).lathe(lid, &[(0.0, 0.0), (0.23, 0.0), (0.24, 0.025), (0.2, 0.04), (0.04, 0.04), (0.035, 0.09), (0.0, 0.1)], 12);
}

/// Устье цистерны: круглый каменный венец, внутри — тёмная вода.
pub fn cistern_mouth(b: &mut Builder, p: Vec3) {
    hidden(b, Vec3::new(p.x - 0.5, 0.0, p.z - 0.5), Vec3::new(p.x + 0.5, 0.65, p.z + 0.5));
    b.mesh(Mat::Limestone).lathe(p, &[(0.62, 0.0), (0.62, 0.55), (0.66, 0.6), (0.66, 0.68), (0.42, 0.68), (0.42, 0.3)], 14);
    b.mesh(Mat::Water).disc(p + Vec3::Y * 0.32, 0.42, 12, true);
    // Деревянный ворот с ведром.
    let m = b.mesh(Mat::Wood);
    m.cuboid(p + Vec3::new(-0.7, 0.0, -0.06), p + Vec3::new(-0.6, 1.5, 0.06));
    m.cuboid(p + Vec3::new(0.6, 0.0, -0.06), p + Vec3::new(0.7, 1.5, 0.06));
    m.beam(p + Vec3::new(-0.65, 1.35, 0.0), p + Vec3::new(0.65, 1.35, 0.0), 0.06, 0.06, Vec3::Y);
}

/// Давильня для винограда (тарапан): площадка с бортиком и сток в чан.
pub fn wine_press(b: &mut Builder, r: Rect) {
    let m = b.mesh(Mat::Signinum);
    m.cuboid(r.min3(0.0), Vec3::new(r.x1, 0.08, r.z1));
    b.solid([r.x0, 0.0, r.z0], [r.x1, 0.45, r.z0 + 0.25], Mat::Limestone);
    b.solid([r.x0, 0.0, r.z1 - 0.25], [r.x1, 0.45, r.z1], Mat::Limestone);
    b.solid([r.x0, 0.0, r.z0], [r.x0 + 0.25, 0.45, r.z1], Mat::Limestone);
    b.solid([r.x1 - 0.25, 0.0, r.z0], [r.x1, 0.45, r.z1], Mat::Limestone);
    // Чан для сусла рядом.
    let p = Vec3::new(r.x1 + 0.7, 0.0, r.cz());
    b.mesh(Mat::Signinum).lathe(p, &[(0.55, 0.0), (0.55, 0.5), (0.45, 0.5), (0.45, 0.1)], 12);
    b.mesh(Mat::Coals).disc(p + Vec3::Y * 0.12, 0.45, 12, true);
    b.invisible.push(Aabb::new(p - Vec3::new(0.5, 0.0, 0.5), p + Vec3::new(0.5, 0.5, 0.5)));
    // Желоб.
    b.mesh(Mat::Limestone).cuboid(Vec3::new(r.x1 - 0.1, 0.25, r.cz() - 0.08), Vec3::new(r.x1 + 0.3, 0.33, r.cz() + 0.08));
}

/// Ручная ротационная мельница: два жернова на подставке.
pub fn hand_mill(b: &mut Builder, p: Vec3) {
    hidden(b, Vec3::new(p.x - 0.35, 0.0, p.z - 0.35), Vec3::new(p.x + 0.35, 0.55, p.z + 0.35));
    let m = b.mesh(Mat::Limestone);
    m.lathe(p, &[(0.3, 0.0), (0.3, 0.3)], 10);
    m.lathe(p + Vec3::Y * 0.3, &[(0.0, 0.0), (0.33, 0.0), (0.33, 0.14), (0.28, 0.16), (0.05, 0.2)], 12);
    m.lathe(p + Vec3::Y * 0.46, &[(0.32, 0.0), (0.32, 0.12), (0.08, 0.14), (0.08, 0.06)], 12);
    pole(b, p + Vec3::new(0.22, 0.58, 0.0), p + Vec3::new(0.22, 0.85, 0.0), 0.025);
}

/// Жердь, черенок, колышек: тонкий кругляк от `a` до `c` толщиной `r` (полутолщина бруса,
/// которым её раньше рисовали). Волокна идут вдоль, а не по осям мира, как у досок: тонкие
/// косые брусья с фото досок выглядели мраморными.
pub fn pole(b: &mut Builder, a: Vec3, c: Vec3, r: f32) {
    log(b, a, c, r * 1.04, r * 0.9, pole_seed(a, c));
}

fn pole_seed(a: Vec3, c: Vec3) -> u32 {
    ((a.x * 31.0 + a.z * 17.0 + c.y * 7.0) as i32 as u32) ^ 0x9E37
}

/// Ось жерди [`pole`] от `a` до `c` в доле `t` длины — с её изгибом: за прямую a→c не цеплять
/// подвешенное (шнуры не доставали до кривой жерди и висели в воздухе).
pub fn pole_at(a: Vec3, c: Vec3, t: f32) -> Vec3 {
    log_center(a, c, pole_seed(a, c), t)
}

fn log_bow(a: Vec3, c: Vec3, seed: u32) -> Vec3 {
    let len = a.distance(c);
    let d = (c - a) / len.max(1e-4);
    let up = if d.y.abs() > 0.9 { Vec3::X } else { Vec3::Y };
    let s = d.cross(up).normalize();
    let w = s.cross(d);
    let mut rng = Rng::new(seed.wrapping_mul(7919).wrapping_add(17));
    let ba = rng.range(0.0, TAU);
    (s * ba.cos() + w * ba.sin()) * len * rng.range(0.005, 0.014)
}

fn log_center(a: Vec3, c: Vec3, seed: u32, t: f32) -> Vec3 {
    a.lerp(c, t) + log_bow(a, c, seed) * (std::f32::consts::PI * t).sin()
}

/// Бревно от `a` до `c` (радиус у комля `r0`, у вершины `r1`): чуть кривое, неровное, с торцами.
/// Развёртка: u — вдоль ствола (м), v — по окружности (м); торцы — u = 1000 + доля радиуса.
pub fn log(b: &mut Builder, a: Vec3, c: Vec3, r0: f32, r1: f32, seed: u32) {
    let len = a.distance(c);
    if len < 0.02 {
        return;
    }
    let d = (c - a) / len;
    let up = if d.y.abs() > 0.9 { Vec3::X } else { Vec3::Y };
    let s = d.cross(up).normalize();
    let w = s.cross(d);
    let mut rng = Rng::new(seed.wrapping_mul(7919).wrapping_add(17));
    let ba = rng.range(0.0, TAU);
    let bow = (s * ba.cos() + w * ba.sin()) * len * rng.range(0.005, 0.014);
    let phase = rng.range(0.0, 10.0);
    let knot = rng.range(0.03, 0.06);
    let sides = if r0.max(r1) > 0.075 { 11 } else { 7 };
    let n = ((len / 0.4).ceil() as usize).max(2);
    let circ = TAU * (r0 + r1) * 0.5;
    let ring_r = |t: f32, k: usize| {
        let r = r0 + (r1 - r0) * t;
        let ang = k as f32 / sides as f32 * TAU;
        r * (1.0 + knot * (ang * 2.0 + phase + t * len * 2.3).sin() * (t * len * 1.7 + phase).cos() + 0.03 * (t * len * 4.1 + phase).sin())
    };
    let center = |t: f32| a + d * (len * t) + bow * (std::f32::consts::PI * t).sin();
    let m = b.mesh(Mat::Timber);
    let mut rings: Vec<Vec<u32>> = Vec::with_capacity(n + 1);
    for i in 0..=n {
        let t = i as f32 / n as f32;
        let ctr = center(t);
        let ring: Vec<u32> = (0..=sides)
            .map(|k| {
                let ang = k as f32 / sides as f32 * TAU;
                let dir = s * ang.cos() + w * ang.sin();
                m.vert(ctr + dir * ring_r(t, k % sides), dir, Vec2::new(t * len, k as f32 / sides as f32 * circ))
            })
            .collect();
        rings.push(ring);
    }
    for i in 0..n {
        for k in 0..sides {
            let (a0, a1, b0, b1) = (rings[i][k], rings[i][k + 1], rings[i + 1][k], rings[i + 1][k + 1]);
            m.index_tri(a0, b0, b1);
            m.index_tri(a0, b1, a1);
        }
    }
    // Торцы: срез топором — не плоский диск, а пологий скос к краю (кромка снята), с кольцами.
    for (t, out) in [(0.0f32, -d), (1.0, d)] {
        let ctr = center(t);
        let r = r0 + (r1 - r0) * t;
        let cv = m.vert(ctr + out * (r * 0.1), out, Vec2::new(1000.0, r));
        let ring = |m: &mut MeshBuilder, f: f32, lift: f32, tilt: f32| -> Vec<u32> {
            (0..=sides)
                .map(|k| {
                    let ang = k as f32 / sides as f32 * TAU;
                    let dir = s * ang.cos() + w * ang.sin();
                    let n = (out + dir * tilt).normalize();
                    m.vert(ctr + dir * (ring_r(t, k % sides) * f) + out * (r * lift), n, Vec2::new(1000.0 + f, r))
                })
                .collect()
        };
        let mid = ring(m, 0.72, 0.07, 0.15);
        let rim = ring(m, 1.0, 0.0, 0.55);
        for k in 0..sides {
            if t == 0.0 {
                m.index_tri(cv, mid[k], mid[k + 1]);
                m.index_tri(mid[k], rim[k], rim[k + 1]);
                m.index_tri(mid[k], rim[k + 1], mid[k + 1]);
            } else {
                m.index_tri(cv, mid[k + 1], mid[k]);
                m.index_tri(mid[k], rim[k + 1], rim[k]);
                m.index_tri(mid[k], mid[k + 1], rim[k + 1]);
            }
        }
    }
}

/// Штабель дров: настоящие круглые поленья с торцами, уложенные «в шахматку».
pub fn woodpile(b: &mut Builder, r: Rect, h: f32) {
    hidden(b, r.min3(0.0), r.max3(h));
    let along_x = r.w() > r.d();
    let (len, depth) = if along_x { (r.w(), r.d()) } else { (r.d(), r.w()) };
    let mut rng = Rng::new((r.x0 * 37.0 + r.z0 * 91.0) as i32 as u32 ^ 0x51ED);
    let rr = 0.075;
    let rows = ((h - rr) / (rr * 1.74)).floor().max(0.0) as usize + 1;
    for j in 0..rows {
        let y = rr + j as f32 * rr * 1.74;
        let n = (len / (rr * 2.0)) as usize - (j % 2);
        let off = (len - n as f32 * rr * 2.0) * 0.5 + rr;
        for i in 0..n {
            // Верхний ряд неполный — как у начатой поленницы.
            if j + 1 == rows && rows > 1 && rng.chance(0.3) {
                continue;
            }
            let t = off + i as f32 * rr * 2.0 + rng.range(-0.008, 0.008);
            let rad = rr * rng.range(0.78, 1.0);
            let yy = y - (rr - rad) + rng.range(0.0, 0.006);
            let (o0, o1) = (rng.range(-0.07, 0.03), rng.range(-0.03, 0.07));
            let (a, c) = if along_x {
                (Vec3::new(r.x0 + t, yy, r.z0 + o0), Vec3::new(r.x0 + t + rng.range(-0.01, 0.01), yy, r.z0 + depth + o1))
            } else {
                (Vec3::new(r.x0 + o0, yy, r.z0 + t), Vec3::new(r.x0 + depth + o1, yy, r.z0 + t + rng.range(-0.01, 0.01)))
            };
            log(b, a, c, rad, rad * rng.range(0.86, 0.98), rng.f().to_bits());
        }
    }
}

/// Ткацкий станок (вертикальный, с грузилами).
pub fn loom(b: &mut Builder, p: Vec3, along_x: bool) {
    let side = if along_x { Vec3::X } else { Vec3::Z };
    let m = b.mesh(Mat::Wood);
    for s in [-0.8f32, 0.8] {
        m.beam(p + side * s, p + side * s + Vec3::new(0.0, 1.9, 0.0) + Vec3::new(side.z, 0.0, side.x) * 0.3, 0.04, 0.04, Vec3::Y);
    }
    let top = p + Vec3::Y * 1.85 + Vec3::new(side.z, 0.0, side.x) * 0.28;
    m.beam(top - side * 0.9, top + side * 0.9, 0.04, 0.04, Vec3::Y);
    let cloth = b.mesh(Mat::Canvas);
    let lo = p + Vec3::Y * 0.7 + Vec3::new(side.z, 0.0, side.x) * 0.17;
    cloth.quad([lo - side * 0.7, lo + side * 0.7, top + side * 0.7 - Vec3::Y * 0.05, top - side * 0.7 - Vec3::Y * 0.05], Vec3::new(side.z, 0.3, side.x));
    let w = b.mesh(Mat::Ceramic);
    for k in 0..8 {
        let q = lo - side * 0.6 + side * (k as f32 * 0.17) - Vec3::Y * 0.2;
        w.lathe(q, &[(0.0, 0.0), (0.05, 0.02), (0.04, 0.1), (0.0, 0.12)], 6);
    }
    // Пучки нитей основы, к которым привязаны грузила (сантиметр-два внутрь полотна и грузила).
    let threads = b.mesh(Mat::Canvas);
    for k in 0..8 {
        let q = lo - side * 0.6 + side * (k as f32 * 0.17);
        threads.beam(q + Vec3::Y * 0.02, q - Vec3::Y * 0.095, 0.006, 0.006, side);
    }
    b.invisible.push(Aabb::new(p - side * 0.85 - Vec3::new(side.z, 0.0, side.x) * 0.1, p + side * 0.85 + Vec3::new(side.z, 1.9, side.x) * 0.4));
}

/// Навес из небелёного льна на жердях перед лавкой.
pub fn awning(b: &mut Builder, a: Vec3, c: Vec3, out: Vec3, depth: f32, h: f32) {
    awning_of(b, a, c, out, depth, h, Mat::Canvas);
}

/// Навес из полотна `cloth` (некрашеный холст, крашенная мареной или вайдой шерсть).
pub fn awning_of(b: &mut Builder, a: Vec3, c: Vec3, out: Vec3, depth: f32, h: f32, cloth: Mat) {
    let low = h - 0.5;
    let p = [a + Vec3::Y * h, c + Vec3::Y * h, c + out * depth + Vec3::Y * low, a + out * depth + Vec3::Y * low];
    // Полотно натянуто — по нему, как по крыше, не провалиться. Ткань провисает между стеной и
    // передней жердью и чуть волнится вдоль (а не ровная доска), с обеих сторон.
    let (nu, nv) = (((c - a).length() / 0.4).ceil().max(2.0) as usize, 5usize);
    let at = |i: usize, j: usize| {
        let (u, v) = (i as f32 / nu as f32, j as f32 / nv as f32);
        let back = p[0] + (p[1] - p[0]) * u;
        let front = p[3] + (p[2] - p[3]) * u;
        let wave = (u * nu as f32 * 0.5 * std::f32::consts::PI).sin() * 0.015;
        back + (front - back) * v - Vec3::Y * ((depth * 0.035 + wave) * 4.0 * v * (1.0 - v))
    };
    b.roof(cloth, |m| {
        for i in 0..nu {
            for j in 0..nv {
                let q = [at(i, j), at(i + 1, j), at(i + 1, j + 1), at(i, j + 1)];
                m.quad(q, Vec3::Y + out * 0.3);
                m.quad([q[1], q[0], q[3], q[2]], -Vec3::Y - out * 0.3);
            }
        }
    });
    let m = b.mesh(cloth);
    // Подзор: полотно свисает с переднего края полосой с вырезами-«языками».
    let drop = Vec3::Y * -0.24;
    let edge = p[2] - p[3];
    let n = ((edge.length() / 0.45).round() as usize).max(2);
    for k in 0..n {
        let a = p[3] + edge * (k as f32 / n as f32);
        let c = p[3] + edge * ((k + 1) as f32 / n as f32);
        let mid = (a + c) * 0.5 + drop * 1.25;
        let quad = [a, c, c + drop, a + drop];
        m.quad(quad, out);
        m.quad([quad[1], quad[0], quad[3], quad[2]], -out);
        m.tri(a + drop, c + drop, mid, out);
        m.tri(a + drop, c + drop, mid, -out);
    }
    // Жерди — от земли под каждой (а не от нуля мира: у моря земля ниже нуля, и жерди
    // уходили в небо): в своих координатах постройки земля — уровень `a`/`c`, в мировых — рельеф.
    let local = b.local;
    for (q, base) in [(p[2], c.y), (p[3], a.y)] {
        let foot = if local { base } else { crate::level::ground_y(q.x, q.z).min(base) };
        pole(b, Vec3::new(q.x, foot - 0.15, q.z), q + Vec3::Y * 0.06, 0.045);
    }
    // Жердь по переднему краю, на ней натянуто полотно; к стене — по жерди на краях.
    pole(b, p[3] + out * 0.02 - Vec3::Y * 0.03, p[2] + out * 0.02 - Vec3::Y * 0.03, 0.035);
    for (e, f) in [(p[0], p[3]), (p[1], p[2])] {
        pole(b, e - Vec3::Y * 0.03, f - Vec3::Y * 0.03, 0.025);
    }
}

// ---------------- растения ----------------


/// Поворот и вариант модели дерева. Берёт из `rng` ровно `draws` чисел — столько же, сколько
/// брали прежние деревья из примитивов, чтобы остальная планировка (сады, дворы, жители) не сдвинулась.
fn look_of(rng: &mut Rng, draws: usize) -> (f32, u32) {
    let (a, c) = (rng.f(), rng.f());
    for _ in 2..draws {
        rng.f();
    }
    (a * TAU, (c * 16.0) as u32 % 16)
}

/// Инжир (смоковница) — обычное дерево херсонесских дворов.
pub fn fig_tree(b: &mut Builder, p: Vec3, h: f32, rng: &mut Rng) {
    let (yaw, v) = look_of(rng, 16);
    if b.plant(PlantKind::Fig, p, h, yaw, v) {
        b.invisible.push(Aabb::new(p - Vec3::new(0.18, 0.0, 0.18), p + Vec3::new(0.18, h * 0.5, 0.18)));
    }
}

/// Кипарис.
pub fn cypress(b: &mut Builder, p: Vec3, h: f32) {
    let v = ((p.x * 7.3 + p.z * 3.1).abs() as u32) % 16;
    if b.plant(PlantKind::Cypress, p, h, (p.x * 0.37 + p.z * 0.11) % TAU, v) {
        b.invisible.push(Aabb::new(p - Vec3::new(0.3, 0.0, 0.3), p + Vec3::new(0.3, h * 0.6, 0.3)));
    }
}

/// Можжевельник высокий (Juniperus excelsa) — кустарник или невысокое дерево крымских склонов.
pub fn juniper(b: &mut Builder, p: Vec3, h: f32, rng: &mut Rng) {
    let n = 3 + rng.int(3);
    let (yaw, v) = look_of(rng, 3 * n);
    if b.plant(PlantKind::Juniper, p, h, yaw, v) {
        b.invisible.push(Aabb::new(p - Vec3::new(0.25, 0.0, 0.25), p + Vec3::new(0.25, h * 0.5, 0.25)));
    }
}

/// Крымская сосна.
pub fn pine(b: &mut Builder, p: Vec3, h: f32, rng: &mut Rng) {
    let (yaw, v) = look_of(rng, 3);
    // В бору сосны стройные, конусом, с хвоей до земли (три из четырёх); старые одиночные —
    // зонтиком. Вид берём из номера варианта — лишних чисел из `rng` не тянем.
    let grown = if v % 4 != 0 { b.plant(PlantKind::Fir, p, h * 1.3, yaw, v / 4 + v) } else { b.plant(PlantKind::Pine, p, h, yaw, v) };
    if grown {
        b.invisible.push(Aabb::new(p - Vec3::new(0.25, 0.0, 0.25), p + Vec3::new(0.25, h * 0.6, 0.25)));
    }
}

/// Дуб пушистый (предгорья).
pub fn oak(b: &mut Builder, p: Vec3, h: f32, rng: &mut Rng) {
    let (yaw, v) = look_of(rng, 17);
    if b.plant(PlantKind::Oak, p, h, yaw, v) {
        b.invisible.push(Aabb::new(p - Vec3::new(0.3, 0.0, 0.3), p + Vec3::new(0.3, h * 0.5, 0.3)));
    }
}

/// Огородное растение из Blender (tools/models/blender_crops.py → assets/models/crops/crops.bin):
/// меш в своих осях (Y вверх, основание в нуле), у листьев в UV метка жилок для шейдера.
struct CropMesh {
    name: String,
    pos: Vec<Vec3>,
    nrm: Vec<Vec3>,
    uv: Vec<Vec2>,
    idx: Vec<u32>,
}

fn crop_meshes() -> &'static [CropMesh] {
    static MESHES: std::sync::OnceLock<Vec<CropMesh>> = std::sync::OnceLock::new();
    MESHES.get_or_init(|| parse_crop_bin(include_bytes!("../../../assets/models/crops/crops.bin")))
}

/// Пифосы из Blender (tools/models/blender_pithos.py): тот же формат, что у растений.
fn pithos_meshes() -> &'static [CropMesh] {
    static MESHES: std::sync::OnceLock<Vec<CropMesh>> = std::sync::OnceLock::new();
    MESHES.get_or_init(|| parse_crop_bin(include_bytes!("../../../assets/models/pithos/pithos.bin")))
}

fn parse_crop_bin(data: &[u8]) -> Vec<CropMesh> {
    {
        let mut at = 4usize;
        let u32_at = |at: &mut usize| {
            let v = u32::from_le_bytes(data[*at..*at + 4].try_into().unwrap());
            *at += 4;
            v
        };
        let f32_at = |at: &mut usize| {
            let v = f32::from_le_bytes(data[*at..*at + 4].try_into().unwrap());
            *at += 4;
            v
        };
        assert_eq!(&data[..4], b"CROP");
        let n = u32_at(&mut at);
        let mut out = Vec::new();
        for _ in 0..n {
            let len = data[at] as usize;
            at += 1;
            let name = String::from_utf8_lossy(&data[at..at + len]).into_owned();
            at += len;
            let (nv, ni) = (u32_at(&mut at) as usize, u32_at(&mut at) as usize);
            let (mut pos, mut nrm, mut uv) = (Vec::with_capacity(nv), Vec::with_capacity(nv), Vec::with_capacity(nv));
            for _ in 0..nv {
                let mut f = [0f32; 8];
                for x in &mut f {
                    *x = f32_at(&mut at);
                }
                pos.push(Vec3::new(f[0], f[1], f[2]));
                nrm.push(Vec3::new(f[3], f[4], f[5]));
                uv.push(Vec2::new(f[6], f[7]));
            }
            let idx = (0..ni).map(|_| u32_at(&mut at)).collect();
            out.push(CropMesh { name, pos, nrm, uv, idx });
        }
        out
    }
}

/// Кладёт меш `c` в точку `p` с масштабом и поворотом вокруг Y.
fn put_mesh(b: &mut Builder, mat: Mat, c: &CropMesh, p: Vec3, scale: Vec3, turn: f32) {
    let rot = Quat::from_rotation_y(turn);
    let inv = Vec3::ONE / scale.max(Vec3::splat(1e-3));
    let m = b.mesh(mat);
    let mut first = None;
    for i in 0..c.pos.len() {
        let q = p + rot * (c.pos[i] * scale);
        let n = (rot * (c.nrm[i] * inv)).normalize_or(Vec3::Y);
        let id = m.vert(q, n, c.uv[i]);
        first.get_or_insert(id);
    }
    let o = first.unwrap_or(0);
    for t in c.idx.chunks_exact(3) {
        m.index_tri(o + t[0], o + t[1], o + t[2]);
    }
}

/// Ставит растение `name_v` (вариант по `turn`) в точку `p`: масштаб по осям, поворот `turn`.
fn place_crop(b: &mut Builder, mat: Mat, name: &str, p: Vec3, scale: Vec3, turn: f32) {
    let v = if ((turn * 7.31).sin() * 43758.547).fract().abs() < 0.5 { 0 } else { 1 };
    let full = format!("{name}_{v}");
    let Some(c) = crop_meshes().iter().find(|c| c.name == full) else { return };
    put_mesh(b, mat, c, p, scale, turn);
}

/// Капуста (у ромеев VI века — листовая «крамбе», кочанной ещё не знали): кочерыжка, розетка
/// больших волнистых листьев, внутренние стоят чашей. Модель из Blender, два варианта; у листьев
/// жилки и светлый черешок (шейдер по UV). `tall` вытягивает растение вверх. Сизые сорта —
/// `Mat::HerbSilver`. Раньше кочан собирался из угловатых пластин — издали «бумажные» лопасти.
pub fn cabbage(b: &mut Builder, mat: Mat, p: Vec3, s: f32, tall: f32, turn: f32) {
    place_crop(b, mat, "krambe", p, Vec3::new(s, s * tall, s), turn);
}

/// Лук-порей и чеснок: белый ложный стебель и веер сложенных по жилке перьев, концы поникают.
pub fn leek(b: &mut Builder, mat: Mat, p: Vec3, s: f32, turn: f32) {
    place_crop(b, mat, "prason", p, Vec3::splat(s * 0.95), turn);
}

/// Кустик зелени (салат, мангольд, мята): низкая розетка морщинистых листьев по спирали.
pub fn herb(b: &mut Builder, mat: Mat, p: Vec3, s: f32, turn: f32) {
    place_crop(b, mat, "greens", p, Vec3::splat(s), turn);
}

/// Куст шибляка (шиповник, боярышник, держидерево) — без коллизии.
/// Поворот и вариант — от положения, `rng` не трогаем (куст встал на место прежних «холмиков»).
pub fn shrub(b: &mut Builder, p: Vec3, h: f32) {
    let k = (p.x * 12.9898 + p.z * 78.233).sin() * 43758.547;
    let f = k - k.floor();
    b.plant(PlantKind::Shrub, p, h, f * TAU, (f * 997.0) as u32 % 16);
}

/// Виноградная лоза на шпалере (беседка во дворе или ряд в винограднике).
pub fn vine_row(b: &mut Builder, a: Vec3, c: Vec3, h: f32) {
    // Лозы на кольях (модель куста — `PlantKind::Vine`, см. outside/vineyard.rs). Высота по
    // земле: точки ряда в городе лежат на полу двора (y задан), за стенами — по рельефу.
    let len = a.xz().distance(c.xz());
    let n = (len / 1.5).floor() as usize + 1;
    let scale = ((h - 0.1) / super::outside::vineyard::VINE_TIE).clamp(0.8, 1.15);
    for k in 0..n {
        let t = if n > 1 { k as f32 / (n - 1) as f32 } else { 0.5 };
        let p = a.lerp(c, t);
        let f = ((p.x * 12.9898 + p.z * 78.233).sin() * 43758.547).fract().abs();
        super::outside::vineyard::vine_at(b, p, scale * (0.94 + 0.1 * f), f * TAU, (f * 97.0) as u32 % 3, f > 0.5, 255, 0, 1);
    }
}

// ---------------- кузнечный горн ----------------

/// Где стоят части кузницы относительно горна (`o` — пол у горна, `out` — к наковальне).
pub struct ForgeLayout {
    pub fire: Vec3,
    pub anvil: Vec3,
    pub trough: Vec3,
    pub grind: Vec3,
}

pub fn forge_layout(o: Vec3, out: Vec3) -> ForgeLayout {
    let side = Vec3::new(-out.z, 0.0, out.x);
    ForgeLayout { fire: o, anvil: o + out * 2.7, trough: o + out * 1.4 + side * 1.6, grind: o + out * 2.9 - side * 1.9 }
}

/// Полный набор кузнеца: горн (кирпичный под колпаком или полевой из камня и глины),
/// мехи, наковальня на колоде, корыто с водой, точило. Регистрирует рабочее место.
pub fn forge_set(b: &mut Builder, name: &'static str, o: Vec3, out: Vec3, field: bool) {
    let l = forge_layout(o, out);
    let side = Vec3::new(-out.z, 0.0, out.x);
    let h = if field { 0.55 } else { 0.9 };
    // Горн.
    let (mat, hw) = if field { (Mat::Rubble, 0.65) } else { (Mat::Brick, 0.85) };
    b.solid((o - Vec3::new(hw, 0.0, hw)).to_array(), (o + Vec3::new(hw, h, hw)).to_array(), mat);
    b.mesh(Mat::Coals).cuboid(o + Vec3::new(-hw + 0.25, h, -hw + 0.25), o + Vec3::new(hw - 0.25, h + 0.08, hw - 0.25));
    if !field {
        b.mesh(Mat::Brick).spire(o + Vec3::Y * 2.3, 1.0, 1.4, 4);
        b.mesh(Mat::Brick).prism(o + Vec3::Y * 3.4, 0.3, 1.4, 4);
    } else {
        // Глиняная обмазка с соплом для мехов.
        b.mesh(Mat::Earth).lathe(o + Vec3::Y * h, &[(hw, 0.0), (hw * 0.8, 0.18), (hw * 0.6, 0.2)], 10);
    }
    // Мехи (кожаные, с доской) сбоку, сопло — в угли.
    let m = o - side * (hw + 0.7) + Vec3::Y * (h * 0.6);
    b.mesh(if field { Mat::Felt } else { Mat::Canvas }).lathe(m - Vec3::Y * 0.2, &[(0.0, 0.0), (0.38, 0.08), (0.42, 0.25), (0.0, 0.42)], 8);
    pole(b, m + Vec3::Y * 0.1, o - side * (hw - 0.1) + Vec3::Y * (h * 0.8), 0.04);
    hidden(b, m - Vec3::new(0.45, 0.6, 0.45), m + Vec3::new(0.45, 0.4, 0.45));
    // Наковальня на колоде.
    let a = l.anvil;
    let along = out;
    anvil(b, a, side, out);
    // Вёдра, окалина у горна, прутки.
    bucket(b, a - side * 0.7 + out * 0.3);
    let mut r = Rng::new((o.x * 13.0 + o.z * 7.0) as i32 as u32);
    scrap(b, o + out * 1.3 - side * 1.1, &mut r);
    if !field {
        bar_stock(b, o - out * (hw + 0.1) + side * 1.3, out, side);
    }
    // Молоты и клещи на колоде.
    pole(b, a + Vec3::Y * 0.82 - side * 0.1, a + Vec3::Y * 0.82 - side * 0.1 + along * 0.35, 0.015);
    b.mesh(Mat::Iron).cuboid(a + Vec3::Y * 0.8 - side * 0.16 - along * 0.05, a + Vec3::Y * 0.88 - side * 0.04 + along * 0.05);
    // Корыто для закалки.
    let t = l.trough;
    let half = along.abs() * 0.35 + side.abs() * 0.7 + Vec3::Y * 0.5;
    b.solid((t - half.with_y(0.0)).to_array(), (t + half).to_array(), Mat::Wood);
    b.decor((t - half.with_y(0.0) + Vec3::new(0.06, 0.5, 0.06)).to_array(), (t + half.with_y(0.51) - Vec3::new(0.06, 0.0, 0.06)).to_array(), Mat::Water);
    // Точило: круг на станке.
    let g = l.grind;
    for s in [-1.0f32, 1.0] {
        b.mesh(Mat::Wood).cuboid(g + side * (0.3 * s) - Vec3::new(0.05, 0.0, 0.05), g + side * (0.3 * s) + Vec3::new(0.05, 0.75, 0.05));
    }
    let c = g + Vec3::Y * 0.75;
    let mm = b.mesh(Mat::Stone);
    for k in 0..10 {
        let ang = k as f32 / 10.0 * TAU;
        let r = (out * ang.cos() + Vec3::Y * ang.sin()) * 0.38;
        mm.beam(c, c + r, 0.13, 0.06, side);
    }
    pole(b, c - side * 0.35, c + side * 0.45, 0.025);
    hidden(b, g - Vec3::new(0.45, 0.0, 0.45), g + Vec3::new(0.45, 1.1, 0.45));
    b.lamp(o + Vec3::Y * (h + 0.8), Color::srgb(1.0, 0.45, 0.15), 16_000.0, 7.0);
    b.forges.push(crate::level::ForgeSpec { name, kind: crate::smithing_net::StationKind::Forge, fire: o + Vec3::Y * (h + 0.08), anvil: a, trough: l.trough + Vec3::Y * 0.51, grind: l.grind + Vec3::Y * 0.75 });
}

/// Наковальня на дубовой колоде: широкое основание, перехват, рабочая плита и короткий рог
/// (поздняя античность — блочная наковальня с небольшим клювом). `along` — вдоль плиты.
pub fn anvil(b: &mut Builder, a: Vec3, along: Vec3, side: Vec3) {
    b.mesh(Mat::Wood).lathe(a, &[(0.34, 0.0), (0.31, 0.06), (0.3, 0.5), (0.27, 0.55), (0.0, 0.55)], 12);
    // Железные обручи на колоде.
    for y in [0.08, 0.45] {
        b.mesh(Mat::Iron).lathe(a + Vec3::Y * y, &[(0.315, 0.0), (0.315, 0.035), (0.0, 0.035)], 12);
    }
    let y0 = a + Vec3::Y * 0.55;
    let m = b.mesh(Mat::Iron);
    m.beam(y0 - along * 0.17, y0 + along * 0.17, 0.13, 0.06, side);
    m.beam(y0 + Vec3::Y * 0.06 - along * 0.11, y0 + Vec3::Y * 0.06 + along * 0.11, 0.08, 0.07, side);
    m.beam(y0 + Vec3::Y * 0.16 - along * 0.26, y0 + Vec3::Y * 0.16 + along * 0.2, 0.12, 0.055, side);
    // Клюв.
    m.beam(y0 + Vec3::Y * 0.17 + along * 0.2, y0 + Vec3::Y * 0.2 + along * 0.4, 0.06, 0.035, side);
    m.beam(y0 + Vec3::Y * 0.2 + along * 0.4, y0 + Vec3::Y * 0.23 + along * 0.48, 0.02, 0.015, side);
    hidden(b, a - Vec3::new(0.38, 0.0, 0.38), a + Vec3::new(0.38, 0.8, 0.38));
}

/// Молот: рукоять и железный боёк. `p` — конец рукояти, `dir` — к бойку.
pub fn hammer(b: &mut Builder, p: Vec3, dir: Vec3, up: Vec3, len: f32, head: f32) {
    let top = p + dir * len;
    b.mesh(Mat::Wood).beam(p, top, 0.018, 0.022, up);
    b.mesh(Mat::Iron).beam(top - up * head * 0.5, top + up * head * 0.5, 0.034, 0.034, dir);
}

/// Клещи: две сведённые губки и расходящиеся рукояти.
pub fn tongs(b: &mut Builder, jaw: Vec3, dir: Vec3, open: Vec3, len: f32) {
    let pivot = jaw + dir * 0.12;
    let m = b.mesh(Mat::Iron);
    for s in [-1.0f32, 1.0] {
        m.beam(jaw + open * 0.015 * s, pivot - open * 0.015 * s, 0.014, 0.018, open);
        m.beam(pivot, pivot + dir * len + open * 0.06 * s, 0.011, 0.011, open);
    }
}

/// Доска с инструментом на стене: клещи, молоты, напильник. `p` — середина доски у стены,
/// `n` — от стены в комнату, `along` — вдоль стены.
pub fn tool_rack(b: &mut Builder, p: Vec3, n: Vec3, along: Vec3) {
    b.mesh(Mat::Wood).beam(p - along * 0.8 + n * 0.02, p + along * 0.8 + n * 0.02, 0.2, 0.02, n);
    // Колышки.
    for k in 0..7 {
        let q = p + along * (-0.69 + k as f32 * 0.23) + Vec3::Y * 0.12 + n * 0.04;
        pole(b, q, q + n * 0.08, 0.01);
        let hang = q + n * 0.07;
        match k {
            0 | 2 | 5 => tongs(b, hang - Vec3::Y * 0.62, Vec3::Y, along, 0.42),
            1 | 4 => hammer(b, hang - Vec3::Y * 0.5, Vec3::Y, n, 0.42, 0.16),
            3 => b.mesh(Mat::Iron).beam(hang, hang - Vec3::Y * 0.4, 0.012, 0.004, n),
            _ => hammer(b, hang - Vec3::Y * 0.36, Vec3::Y, n, 0.3, 0.1),
        }
    }
}

/// Прутки и полосы железа, прислонённые к стене. `p` — у основания стены, `n` — от стены.
pub fn bar_stock(b: &mut Builder, p: Vec3, n: Vec3, along: Vec3) {
    let m = b.mesh(Mat::Iron);
    for k in 0..8 {
        let o = along * (k as f32 * 0.06 - 0.21);
        let h = 1.1 + (k % 3) as f32 * 0.15;
        let foot = p + o + n * (0.28 + (k % 2) as f32 * 0.05);
        let w = if k % 3 == 0 { 0.018 } else { 0.01 };
        m.beam(foot, p + o + n * 0.03 + Vec3::Y * h, w, 0.008, n);
    }
}

/// Готовый товар кузнеца на верстаке: наконечники копий, ножи, топор, гвозди.
pub fn smith_goods(b: &mut Builder, top: Vec3, along: Vec3, depth: Vec3) {
    let m = b.mesh(Mat::Iron);
    for k in 0..3 {
        let c = top + along * (-0.55 + k as f32 * 0.2) + Vec3::Y * 0.01;
        m.beam(c - depth * 0.18, c + depth * 0.12, 0.012, 0.006, Vec3::Y);
        m.beam(c + depth * 0.12, c + depth * 0.25, 0.03, 0.005, Vec3::Y);
    }
    for k in 0..2 {
        let c = top + along * (0.1 + k as f32 * 0.12) + Vec3::Y * 0.01;
        b.mesh(Mat::Iron).beam(c - depth * 0.12, c + depth * 0.14, 0.016, 0.004, Vec3::Y);
        pole(b, c - depth * 0.22, c - depth * 0.12, 0.012);
    }
    // Топор.
    let c = top + along * 0.5 + Vec3::Y * 0.02;
    pole(b, c - depth * 0.25, c + depth * 0.2, 0.015);
    b.mesh(Mat::Iron).beam(c + depth * 0.16 - along * 0.02, c + depth * 0.16 + along * 0.12, 0.03, 0.04, Vec3::Y);
    // Горка гвоздей.
    b.mesh(Mat::Iron).lathe(top + along * 0.32 - depth * 0.15, &[(0.07, 0.0), (0.0, 0.04)], 7);
}

/// Деревянное ведро с водой.
pub fn bucket(b: &mut Builder, p: Vec3) {
    b.mesh(Mat::Wood).lathe(p, &[(0.0, 0.0), (0.15, 0.0), (0.18, 0.32), (0.16, 0.32), (0.13, 0.03), (0.0, 0.03)], 10);
    b.mesh(Mat::Iron).lathe(p + Vec3::Y * 0.24, &[(0.176, 0.0), (0.176, 0.03), (0.0, 0.03)], 10);
    b.mesh(Mat::Water).disc(p + Vec3::Y * 0.26, 0.16, 10, true);
}

/// Куча окалины и обрезков у горна.
pub fn scrap(b: &mut Builder, p: Vec3, rng: &mut Rng) {
    b.mesh(Mat::DarkStone).lathe(p, &[(0.3, 0.0), (0.15, 0.08), (0.0, 0.1)], 9);
    let m = b.mesh(Mat::Iron);
    for _ in 0..6 {
        let a = rng.range(0.0, TAU);
        let c = p + Vec3::new(a.cos(), 0.0, a.sin()) * rng.range(0.0, 0.35) + Vec3::Y * 0.06;
        let d = Vec3::new(rng.range(-1.0, 1.0), 0.1, rng.range(-1.0, 1.0)).normalize() * rng.range(0.1, 0.3);
        m.beam(c - d, c + d, 0.012, 0.008, Vec3::Y);
    }
}

/// Сыродутный горн: глиняная шахта в рост человека, мехи у фурмы, куча шлака и руды.
/// `stand` — где стоит дующий мехами.
pub fn bloomery(b: &mut Builder, name: &'static str, p: Vec3, out: Vec3) {
    let side = Vec3::new(-out.z, 0.0, out.x);
    b.mesh(Mat::Earth).lathe(p, &[(0.75, 0.0), (0.72, 0.4), (0.55, 1.2), (0.36, 1.75), (0.26, 1.78), (0.24, 1.6)], 12);
    b.mesh(Mat::Coals).disc(p + Vec3::Y * 1.62, 0.25, 10, true);
    hidden(b, p - Vec3::new(0.7, 0.0, 0.7), p + Vec3::new(0.7, 1.8, 0.7));
    // Мехи у фурмы.
    let m = p + out * 1.25 + Vec3::Y * 0.3;
    b.mesh(Mat::Felt).lathe(m - Vec3::Y * 0.25, &[(0.0, 0.0), (0.36, 0.08), (0.4, 0.25), (0.0, 0.4)], 8);
    b.mesh(Mat::Earth).beam(m, p + out * 0.6 + Vec3::Y * 0.25, 0.06, 0.06, Vec3::Y);
    // Шлак и руда.
    b.mesh(Mat::DarkStone).lathe(p - side * 1.6 - out * 0.4, &[(0.7, 0.0), (0.0, 0.35)], 8);
    b.mesh(Mat::Rubble).lathe(p + side * 1.6 - out * 0.3, &[(0.55, 0.0), (0.0, 0.4)], 8);
    b.mesh(Mat::Coals).lathe(p + side * 1.5 + out * 1.3, &[(0.5, 0.0), (0.0, 0.3)], 8);
    b.lamp(p + Vec3::Y * 2.0, Color::srgb(1.0, 0.5, 0.2), 8_000.0, 6.0);
    b.forges.push(crate::level::ForgeSpec { name, kind: crate::smithing_net::StationKind::Bloomery, fire: p + Vec3::Y * 1.6, anvil: p + out * 1.9, trough: p + out * 1.9, grind: p + out * 1.9 });
}

/// Плоское покрытие на земле (утоптанная площадь, пашня, стерня): лежит по самому мешу рельефа
/// (`level::mesh_y`) на высоте `lift` и нарезано клетками не больше 0,75 м. Плитка в 2–4 м,
/// поставленная углами на землю, на буграх уходила под рельеф — земля проступала клиньями.
pub fn ground_quad(m: &mut MeshBuilder, x0: f32, z0: f32, x1: f32, z1: f32, lift: f32) {
    let (nx, nz) = (((x1 - x0) / 0.75).ceil().max(1.0) as usize, ((z1 - z0) / 0.75).ceil().max(1.0) as usize);
    let at = |i: usize, j: usize| {
        let (x, z) = (x0 + (x1 - x0) * i as f32 / nx as f32, z0 + (z1 - z0) * j as f32 / nz as f32);
        Vec3::new(x, crate::level::mesh_y(x, z) + lift, z)
    };
    for j in 0..nz {
        for i in 0..nx {
            m.quad([at(i, j), at(i + 1, j), at(i + 1, j + 1), at(i, j + 1)], Vec3::Y);
        }
    }
}

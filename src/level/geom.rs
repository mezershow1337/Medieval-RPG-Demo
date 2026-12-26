//! Процедурная геометрия: сборщик мешей и готические элементы
//! (стрельчатые арки, своды с нервюрами, шпили, крыши, окна).
//!
//! Все детали одного материала сливаются в один меш, чтобы сцена рисовалась быстро.

use bevy::asset::RenderAssetUsages;
use bevy::mesh::Indices;
use bevy::prelude::*;
use bevy::render::render_resource::PrimitiveTopology;

/// Допуск нормалей у упрощённых копий для дали ([`MeshBuilder::simplified`]): длина разности
/// единичных векторов, 0,06 ≈ 3,4°.
pub const LOD_NORMAL_DEV: f32 = 0.06;
/// Допуск контактной тени у упрощённых копий (0 — открыто, 1 — в тени).
pub const LOD_OCC_DEV: f32 = 0.1;

/// Собирает треугольники с плоскими нормалями и UV.
#[derive(Default, Clone)]
pub struct MeshBuilder {
    pos: Vec<[f32; 3]>,
    nrm: Vec<[f32; 3]>,
    uv: Vec<[f32; 2]>,
    idx: Vec<u32>,
    /// Вариант текстуры по отрезкам вершин: (с какой вершины, вариант). Вершины до первой
    /// метки — вариант 0. См. [`MeshBuilder::mark`].
    marks: Vec<(u32, u8)>,
    /// Контактная тень по вершинам (0 — открыто, 1 — в тени под предметом), см.
    /// [`MeshBuilder::occlude_from`]. Может быть короче `pos`: недостающие — 0.
    occ: Vec<f32>,
}

impl MeshBuilder {
    /// Всё, что добавится дальше, рисуется вариантом текстуры `variant` (у каждого дома свой:
    /// другая черепица, кладка, штукатурка — см. `graphics::variant_layers`). Вариант едет
    /// во втором наборе UV, сам материал и число вызовов отрисовки не меняются.
    pub fn mark(&mut self, variant: u8) {
        let at = self.pos.len() as u32;
        match self.marks.last_mut() {
            Some(last) if last.1 == variant => {}
            Some(last) if last.0 == at => last.1 = variant,
            None if variant == 0 => {}
            _ => self.marks.push((at, variant)),
        }
    }

    /// Контактная тень вершин с номера `from` до конца: `f(p)` — 0 (открыто) … 1 (под самым
    /// предметом). Едет во втором наборе UV (y), шейдер темнит по ней рассеянный свет: так у
    /// ножек трона, скамей и у стен на полу лежат мягкие тени даже без SSAO.
    pub fn occlude_from(&mut self, from: u32, f: impl Fn(Vec3) -> f32) {
        self.occ.resize(self.pos.len(), 0.0);
        for i in from as usize..self.pos.len() {
            self.occ[i] = f(Vec3::from(self.pos[i])).clamp(0.0, 1.0);
        }
    }

    /// Контактная тень вершины `i`.
    fn occ_at(&self, i: usize) -> f32 {
        self.occ.get(i).copied().unwrap_or(0.0)
    }

    /// Вариант текстуры вершины `i`.
    fn variant_at(&self, i: u32) -> u8 {
        let k = self.marks.partition_point(|m| m.0 <= i);
        if k == 0 { 0 } else { self.marks[k - 1].1 }
    }

    /// Сколько вершин у каждого варианта текстуры (для проверок).
    #[cfg(test)]
    pub fn variant_counts(&self) -> [usize; 16] {
        let mut out = [0; 16];
        let mut from = 0usize;
        let mut cur = 0u8;
        for (at, v) in self.marks.iter().copied().chain(std::iter::once((self.pos.len() as u32, 0))) {
            out[cur as usize % 16] += at as usize - from;
            (from, cur) = (at as usize, v);
        }
        out
    }

    /// Вариант, которым пойдут следующие вершины.
    pub fn current_mark(&self) -> u8 {
        self.marks.last().map_or(0, |m| m.1)
    }

    pub fn is_empty(&self) -> bool {
        self.idx.is_empty()
    }

    /// Все треугольники (для расчётов на процессоре: над чем крыша и т. п.).
    pub fn triangles(&self) -> impl Iterator<Item = [Vec3; 3]> + '_ {
        self.idx.chunks_exact(3).map(|t| [0, 1, 2].map(|k| Vec3::from_array(self.pos[t[k] as usize])))
    }

    /// Треугольники с нормалями вершин, UV и вариантом текстуры (для поиска мерцающих граней).
    #[cfg(test)]
    pub fn triangles_full(&self) -> impl Iterator<Item = ([Vec3; 3], [Vec3; 3], [Vec2; 3], u8)> + '_ {
        self.idx.chunks_exact(3).map(|t| {
            let p = [0, 1, 2].map(|k| Vec3::from_array(self.pos[t[k] as usize]));
            let n = [0, 1, 2].map(|k| Vec3::from_array(self.nrm[t[k] as usize]));
            let uv = [0, 1, 2].map(|k| Vec2::from_array(self.uv[t[k] as usize]));
            (p, n, uv, self.variant_at(t[0]))
        })
    }

    /// Треугольники с вариантом текстуры (для проверки уровня: совпадающие грани разных вариантов мерцают).
    pub fn triangles_with_variant(&self) -> impl Iterator<Item = ([Vec3; 3], u8)> + '_ {
        self.idx.chunks_exact(3).map(|t| ([0, 1, 2].map(|k| Vec3::from_array(self.pos[t[k] as usize])), self.variant_at(t[0])))
    }

    /// Четырёхугольник. Порядок вершин переворачивается так, чтобы лицевая сторона смотрела по `facing`.
    pub fn quad_uv(&mut self, v: [Vec3; 4], uv: [Vec2; 4], facing: Vec3) {
        let mut n = (v[1] - v[0]).cross(v[2] - v[0]);
        if n.length_squared() < 1e-12 {
            n = (v[2] - v[0]).cross(v[3] - v[0]);
        }
        let flip = n.dot(facing) < 0.0;
        let n = if flip { -n } else { n }.normalize_or_zero();
        let base = self.pos.len() as u32;
        for i in 0..4 {
            self.pos.push(v[i].to_array());
            self.nrm.push(n.to_array());
            self.uv.push(uv[i].to_array());
        }
        if flip {
            self.idx.extend_from_slice(&[base, base + 2, base + 1, base, base + 3, base + 2]);
        } else {
            self.idx.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
        }
    }

    pub fn quad(&mut self, v: [Vec3; 4], facing: Vec3) {
        // UV в метрах по двум рёбрам — пригодится для узоров, завязанных на UV.
        let u = (v[1] - v[0]).length();
        let w = (v[3] - v[0]).length();
        self.quad_uv(v, [Vec2::ZERO, Vec2::new(u, 0.0), Vec2::new(u, w), Vec2::new(0.0, w)], facing);
    }

    pub fn tri(&mut self, a: Vec3, b: Vec3, c: Vec3, facing: Vec3) {
        let mut n = (b - a).cross(c - a);
        let flip = n.dot(facing) < 0.0;
        if flip {
            n = -n;
        }
        let n = n.normalize_or_zero();
        let base = self.pos.len() as u32;
        for p in [a, b, c] {
            self.pos.push(p.to_array());
            self.nrm.push(n.to_array());
        }
        self.uv.extend_from_slice(&tri_uv(a, b, c));
        if flip {
            self.idx.extend_from_slice(&[base, base + 2, base + 1]);
        } else {
            self.idx.extend_from_slice(&[base, base + 1, base + 2]);
        }
    }

    /// Плоский выпуклый многоугольник (веером), с UV.
    pub fn polygon(&mut self, pts: &[Vec3], uvs: &[Vec2], facing: Vec3) {
        if pts.len() < 3 {
            return;
        }
        let n = facing.normalize_or_zero();
        let base = self.pos.len() as u32;
        for (p, uv) in pts.iter().zip(uvs) {
            self.pos.push(p.to_array());
            self.nrm.push(n.to_array());
            self.uv.push(uv.to_array());
        }
        let geo = (pts[1] - pts[0]).cross(pts[2] - pts[0]);
        let flip = geo.dot(facing) < 0.0;
        for i in 1..pts.len() as u32 - 1 {
            if flip {
                self.idx.extend_from_slice(&[base, base + i + 1, base + i]);
            } else {
                self.idx.extend_from_slice(&[base, base + i, base + i + 1]);
            }
        }
    }

    /// Коробка по осям. UV — в метрах (для узоров по UV).
    pub fn cuboid(&mut self, min: Vec3, max: Vec3) {
        let c = (min + max) / 2.0;
        let h = (max - min) / 2.0;
        for axis in 0..3 {
            for sign in [-1.0f32, 1.0] {
                let mut n = Vec3::ZERO;
                n[axis] = sign;
                let (ua, va) = match axis {
                    0 => (2, 1),
                    1 => (0, 2),
                    _ => (0, 1),
                };
                let mut u = Vec3::ZERO;
                u[ua] = h[ua];
                let mut v = Vec3::ZERO;
                v[va] = h[va];
                let fc = c + n * h[axis];
                self.quad([fc - u - v, fc + u - v, fc + u + v, fc - u + v], n);
            }
        }
    }

    /// Призма вдоль отрезка a→b с прямоугольным сечением (для нервюр, обрамлений).
    pub fn beam(&mut self, a: Vec3, b: Vec3, half_w: f32, half_h: f32, up_hint: Vec3) {
        let dir = (b - a).normalize_or_zero();
        if dir == Vec3::ZERO {
            return;
        }
        let mut side = dir.cross(up_hint);
        if side.length_squared() < 1e-6 {
            side = dir.cross(Vec3::X);
        }
        let side = side.normalize() * half_w;
        let up = side.normalize().cross(dir).normalize() * half_h;
        let corners = |p: Vec3| [p - side - up, p + side - up, p + side + up, p - side + up];
        let ca = corners(a);
        let cb = corners(b);
        for i in 0..4 {
            let j = (i + 1) % 4;
            let mid = (ca[i] + ca[j]) / 2.0 - a;
            self.quad([ca[i], ca[j], cb[j], cb[i]], mid);
        }
    }

    /// Брус/жердь как [`MeshBuilder::beam`], но развёртка как у бревна: u — вдоль (м), v — по
    /// обходу сечения (м), торцы — u = 1000 + доля (годичные кольца в шейдере кругляка). Для
    /// `Mat::Timber`: волокна идут вдоль бруса, куда бы он ни был повёрнут.
    pub fn beam_along(&mut self, a: Vec3, b: Vec3, half_w: f32, half_h: f32, up_hint: Vec3) {
        let len = a.distance(b);
        let dir = (b - a).normalize_or_zero();
        if dir == Vec3::ZERO {
            return;
        }
        let mut side = dir.cross(up_hint);
        if side.length_squared() < 1e-6 {
            side = dir.cross(Vec3::X);
        }
        let side = side.normalize() * half_w;
        let up = side.normalize().cross(dir).normalize() * half_h;
        let corners = |p: Vec3| [p - side - up, p + side - up, p + side + up, p - side + up];
        let (ca, cb) = (corners(a), corners(b));
        let mut v = 0.0;
        for i in 0..4 {
            let j = (i + 1) % 4;
            let e = ca[i].distance(ca[j]);
            let mid = (ca[i] + ca[j]) / 2.0 - a;
            self.quad_uv([ca[i], ca[j], cb[j], cb[i]], [Vec2::new(0.0, v), Vec2::new(0.0, v + e), Vec2::new(len, v + e), Vec2::new(len, v)], mid);
            v += e;
        }
        let r = half_w.max(half_h);
        let ends = [Vec2::new(1001.0, r), Vec2::new(1001.0, r), Vec2::new(1001.0, r), Vec2::new(1001.0, r)];
        self.quad_uv(ca, ends, -dir);
        self.quad_uv(cb, ends, dir);
    }

    /// Нервюра или обрамление вдоль ломаной.
    pub fn beam_path(&mut self, pts: &[Vec3], half_w: f32, half_h: f32, up_hint: Vec3) {
        for (i, w) in pts.windows(2).enumerate() {
            // Чуть удлиняем сегменты, чтобы не было щелей на изгибах. На прямом участке концы
            // соседних сегментов заходят друг в друга в одной плоскости — каждый второй на
            // полмиллиметра тоньше, чтобы грани нахлёста не мерцали.
            let d = (w[1] - w[0]).normalize_or_zero() * half_h.min(half_w) * 0.5;
            let thin = if i % 2 == 1 { 0.0005f32.min(half_w.min(half_h) * 0.1) } else { 0.0 };
            self.beam(w[0] - d, w[1] + d, half_w - thin, half_h - thin, up_hint);
        }
    }

    /// Многогранная пирамида (шпиль). `sides` = 4 — квадратный, 8 — восьмигранный.
    pub fn spire(&mut self, base: Vec3, radius: f32, height: f32, sides: usize) {
        let apex = base + Vec3::Y * height;
        let offset = if sides == 4 { std::f32::consts::FRAC_PI_4 } else { 0.0 };
        let ring: Vec<Vec3> = (0..sides)
            .map(|i| {
                let a = offset + i as f32 / sides as f32 * std::f32::consts::TAU;
                base + Vec3::new(a.cos() * radius, 0.0, a.sin() * radius)
            })
            .collect();
        for i in 0..sides {
            let a = ring[i];
            let b = ring[(i + 1) % sides];
            let out = ((a + b) / 2.0 - base).normalize() + Vec3::Y * (radius / height);
            self.tri(a, b, apex, out);
        }
    }

    /// Восьмигранная призма (колонна, барабан башенки).
    pub fn prism(&mut self, base: Vec3, radius: f32, height: f32, sides: usize) {
        let offset = if sides == 4 { std::f32::consts::FRAC_PI_4 } else { std::f32::consts::PI / sides as f32 };
        let ring: Vec<Vec3> = (0..sides)
            .map(|i| {
                let a = offset + i as f32 / sides as f32 * std::f32::consts::TAU;
                Vec3::new(a.cos() * radius, 0.0, a.sin() * radius)
            })
            .collect();
        for i in 0..sides {
            let a = base + ring[i];
            let b = base + ring[(i + 1) % sides];
            let up = Vec3::Y * height;
            self.quad([a, b, b + up, a + up], (ring[i] + ring[(i + 1) % sides]) / 2.0);
        }
        let top: Vec<Vec3> = ring.iter().map(|p| base + *p + Vec3::Y * height).collect();
        let uvs: Vec<Vec2> = ring.iter().map(|p| Vec2::new(p.x, p.z)).collect();
        self.polygon(&top, &uvs, Vec3::Y);
    }

    /// Двускатная крыша над прямоугольником. Конёк идёт вдоль оси X (`ridge_x`) или Z.
    pub fn gable_roof(&mut self, min: Vec2, max: Vec2, eave_y: f32, ridge_y: f32, ridge_x: bool) {
        let (x0, z0, x1, z1) = (min.x, min.y, max.x, max.y);
        if ridge_x {
            let zm = (z0 + z1) / 2.0;
            let half = (z1 - z0) / 2.0;
            let slope = Vec2::new(half, ridge_y - eave_y).length();
            let l = x1 - x0;
            for (ze, s) in [(z0, -1.0f32), (z1, 1.0)] {
                self.quad_uv(
                    [Vec3::new(x0, eave_y, ze), Vec3::new(x1, eave_y, ze), Vec3::new(x1, ridge_y, zm), Vec3::new(x0, ridge_y, zm)],
                    [Vec2::new(0.0, slope), Vec2::new(l, slope), Vec2::new(l, 0.0), Vec2::new(0.0, 0.0)],
                    Vec3::new(0.0, half / (ridge_y - eave_y).max(0.01), s),
                );
            }
            for (xe, s) in [(x0, -1.0f32), (x1, 1.0)] {
                self.tri(Vec3::new(xe, eave_y, z0), Vec3::new(xe, eave_y, z1), Vec3::new(xe, ridge_y, zm), Vec3::X * s);
            }
        } else {
            let xm = (x0 + x1) / 2.0;
            let half = (x1 - x0) / 2.0;
            let slope = Vec2::new(half, ridge_y - eave_y).length();
            let l = z1 - z0;
            for (xe, s) in [(x0, -1.0f32), (x1, 1.0)] {
                self.quad_uv(
                    [Vec3::new(xe, eave_y, z0), Vec3::new(xe, eave_y, z1), Vec3::new(xm, ridge_y, z1), Vec3::new(xm, ridge_y, z0)],
                    [Vec2::new(0.0, slope), Vec2::new(l, slope), Vec2::new(l, 0.0), Vec2::new(0.0, 0.0)],
                    Vec3::new(s, half / (ridge_y - eave_y).max(0.01), 0.0),
                );
            }
            for (ze, s) in [(z0, -1.0f32), (z1, 1.0)] {
                self.tri(Vec3::new(x0, eave_y, ze), Vec3::new(x1, eave_y, ze), Vec3::new(xm, ridge_y, ze), Vec3::Z * s);
            }
        }
    }

    /// Только скаты двускатной крыши (без треугольных торцов).
    pub fn gable_roof_slopes(&mut self, min: Vec2, max: Vec2, eave_y: f32, ridge_y: f32, ridge_x: bool) {
        let mut tmp = MeshBuilder::default();
        tmp.gable_roof(min, max, eave_y, ridge_y, ridge_x);
        // Последние два треугольника (6 индексов, 6 вершин) — торцы; отрезаем их.
        let tri_verts = 6;
        tmp.pos.truncate(tmp.pos.len() - tri_verts);
        tmp.nrm.truncate(tmp.nrm.len() - tri_verts);
        tmp.uv.truncate(tmp.uv.len() - tri_verts);
        tmp.idx.truncate(tmp.idx.len() - 6);
        self.append(tmp);
    }

    /// Та же геометрия, но лицом в другую сторону (изнанка крыши, потолок).
    pub fn flipped(mut self) -> MeshBuilder {
        for n in &mut self.nrm {
            *n = [-n[0], -n[1], -n[2]];
        }
        for t in self.idx.chunks_mut(3) {
            t.swap(1, 2);
        }
        self
    }

    /// Односкатная крыша: верхний край над линией `high`, нижний — над `low` (обе вдоль одной оси).
    pub fn lean_roof(&mut self, high: [Vec3; 2], low: [Vec3; 2]) {
        let along = (high[1] - high[0]).length();
        let slope = (low[0] - high[0]).length();
        let facing = {
            let d = low[0] - high[0];
            Vec3::new(d.x, 0.0, d.z).normalize_or_zero() + Vec3::Y
        };
        self.quad_uv(
            [high[0], high[1], low[1], low[0]],
            [Vec2::new(0.0, 0.0), Vec2::new(along, 0.0), Vec2::new(along, slope), Vec2::new(0.0, slope)],
            facing,
        );
    }

    /// Коньковый ряд калиптеров: полутруба над отрезком a→b (радиус `r`, чуть приплюснута).
    /// UV — под фото черепицы: u в узкой полосе вокруг оси калиптера (0.5 м развёртки),
    /// v — вдоль конька, поэтому видны стыки и нахлёсты калиптеров через каждые полметра.
    pub fn ridge_pipe(&mut self, a: Vec3, b: Vec3, r: f32, segs: usize) {
        let len = (b - a).length();
        let dir = (b - a).normalize_or_zero();
        if len < 1e-4 || segs == 0 {
            return;
        }
        let side = dir.cross(Vec3::Y).normalize_or(Vec3::X);
        let ring = |ang: f32| (side * ang.cos() * r + Vec3::Y * ang.sin() * r * 0.75, (side * ang.cos() + Vec3::Y * ang.sin()).normalize());
        let mut ids = Vec::with_capacity((segs + 1) * 2);
        for i in 0..=segs {
            let ang = std::f32::consts::PI * i as f32 / segs as f32;
            let (o, n) = ring(ang);
            let u = 0.5 + ang.cos() * 0.1;
            ids.push((self.vert(a + o, n, Vec2::new(u, 0.0)), self.vert(b + o, n, Vec2::new(u, len))));
        }
        for i in 0..segs {
            let (a0, b0) = ids[i];
            let (a1, b1) = ids[i + 1];
            // Лицом наружу: от a к b вдоль `dir`, по дуге от `side` вверх.
            self.idx.extend_from_slice(&[a0, b0, b1, a0, b1, a1]);
        }
        // Торцы забиты раствором — полукруглые заглушки той же черепицы.
        for (p, out) in [(a, -dir), (b, dir)] {
            let c = self.vert(p, out, Vec2::new(0.5, 0.25));
            let rim: Vec<u32> = (0..=segs)
                .map(|i| {
                    let ang = std::f32::consts::PI * i as f32 / segs as f32;
                    self.vert(p + ring(ang).0, out, Vec2::new(0.5 + ang.cos() * 0.1, 0.25 + ang.sin() * 0.05))
                })
                .collect();
            for w in rim.windows(2) {
                if out.dot(dir) > 0.0 {
                    self.idx.extend_from_slice(&[c, w[1], w[0]]);
                } else {
                    self.idx.extend_from_slice(&[c, w[0], w[1]]);
                }
            }
        }
    }

    /// Вершина с явной нормалью (для гладких тел вращения и рельефа).
    pub fn vert(&mut self, p: Vec3, n: Vec3, uv: Vec2) -> u32 {
        self.pos.push(p.to_array());
        self.nrm.push(n.to_array());
        self.uv.push(uv.to_array());
        self.pos.len() as u32 - 1
    }

    pub fn index_tri(&mut self, a: u32, b: u32, c: u32) {
        self.idx.extend_from_slice(&[a, b, c]);
    }

    /// Границы вершин (None — пусто).
    pub fn bounds(&self) -> Option<(Vec3, Vec3)> {
        let mut it = self.pos.iter().map(|p| Vec3::from(*p));
        let first = it.next()?;
        Some(it.fold((first, first), |(lo, hi), p| (lo.min(p), hi.max(p))))
    }

    /// Сдвинуть все вершины.
    pub fn shifted(mut self, d: Vec3) -> MeshBuilder {
        for p in &mut self.pos {
            *p = (Vec3::from(*p) + d).into();
        }
        self
    }

    /// Повёрнутая вокруг точки `pivot` копия (нормали тоже поворачиваются).
    pub fn rotated(mut self, pivot: Vec3, rot: Quat) -> MeshBuilder {
        for p in &mut self.pos {
            *p = (pivot + rot * (Vec3::from(*p) - pivot)).into();
        }
        for n in &mut self.nrm {
            *n = (rot * Vec3::from(*n)).into();
        }
        self
    }

    /// Вершины `other` без своих меток получают текущий вариант этого меша; после добавления
    /// текущий вариант остаётся прежним.
    pub fn append(&mut self, other: MeshBuilder) {
        let base = self.pos.len() as u32;
        let keep = self.current_mark();
        for (at, v) in &other.marks {
            if *at == 0 {
                self.mark(*v);
            } else {
                self.marks.push((base + at, *v));
            }
        }
        if !other.occ.is_empty() {
            self.occ.resize(base as usize, 0.0);
            self.occ.extend(other.occ);
        }
        self.pos.extend(other.pos);
        self.nrm.extend(other.nrm);
        self.uv.extend(other.uv);
        self.idx.extend(other.idx.into_iter().map(|i| i + base));
        self.mark(keep);
    }

    /// Часть геометрии, где `keep(p) >= 0` (например, `h - p.y` — всё ниже высоты `h`).
    /// Треугольники, пересекающие границу, режутся по ней (с интерполяцией нормалей и UV).
    pub fn clipped(&self, keep: impl Fn(Vec3) -> f32) -> MeshBuilder {
        let mut out = MeshBuilder::default();
        for t in self.idx.chunks_exact(3) {
            out.mark(self.variant_at(t[0]));
            let v: [(Vec3, Vec3, Vec2, f32, f32); 3] = [0, 1, 2].map(|k| {
                let i = t[k] as usize;
                let p = Vec3::from(self.pos[i]);
                (p, Vec3::from(self.nrm[i]), Vec2::from(self.uv[i]), keep(p), self.occ_at(i))
            });
            let shaded = !self.occ.is_empty();
            if v.iter().all(|x| x.3 >= 0.0) {
                let base = out.pos.len() as u32;
                for x in v {
                    out.vert(x.0, x.1, x.2);
                    if shaded {
                        out.occ.resize(out.pos.len() - 1, 0.0);
                        out.occ.push(x.4);
                    }
                }
                out.idx.extend_from_slice(&[base, base + 1, base + 2]);
                continue;
            }
            if v.iter().all(|x| x.3 < 0.0) {
                continue;
            }
            // Сазерленд — Ходжмен для одного треугольника.
            let mut poly: Vec<(Vec3, Vec3, Vec2, f32)> = Vec::with_capacity(4);
            for k in 0..3 {
                let a = v[k];
                let b = v[(k + 1) % 3];
                if a.3 >= 0.0 {
                    poly.push((a.0, a.1, a.2, a.4));
                }
                if (a.3 >= 0.0) != (b.3 >= 0.0) {
                    let s = a.3 / (a.3 - b.3);
                    poly.push((a.0.lerp(b.0, s), a.1.lerp(b.1, s).normalize_or_zero(), a.2.lerp(b.2, s), a.4 + (b.4 - a.4) * s));
                }
            }
            if poly.len() < 3 {
                continue;
            }
            let base = out.pos.len() as u32;
            for (p, n, uv, o) in &poly {
                out.vert(*p, *n, *uv);
                if shaded {
                    out.occ.resize(out.pos.len() - 1, 0.0);
                    out.occ.push(*o);
                }
            }
            for k in 1..poly.len() as u32 - 1 {
                out.idx.extend_from_slice(&[base, base + k, base + k + 1]);
            }
        }
        out
    }

    /// Поворачивает всю геометрию вокруг вертикали на `turn` четвертей оборота
    /// (см. `level::quarter`).
    pub fn turn(&mut self, turn: u8) {
        if turn % 4 == 0 {
            return;
        }
        for p in self.pos.iter_mut().chain(self.nrm.iter_mut()) {
            *p = crate::level::quarter(Vec3::from(*p), turn).to_array();
        }
    }

    /// Сдвигает всю геометрию.
    pub fn translate(&mut self, d: Vec3) {
        for p in &mut self.pos {
            *p = (Vec3::from(*p) + d).to_array();
        }
    }

    /// Тело вращения вокруг вертикали через `base`: профиль (радиус, высота) снизу вверх.
    /// Нормали сглажены, кроме резких изломов профиля (> 40°). Полный круг.
    pub fn lathe(&mut self, base: Vec3, profile: &[(f32, f32)], sides: usize) {
        self.lathe_arc(base, profile, 0.0, std::f32::consts::TAU, sides, false);
    }

    /// Часть тела вращения от угла `a0` до `a1` (угол 0 — +X, растёт к +Z).
    /// `inward` — лицевая сторона внутрь (апсида, чаша, свод изнутри).
    pub fn lathe_arc(&mut self, base: Vec3, profile: &[(f32, f32)], a0: f32, a1: f32, segs: usize, inward: bool) {
        if profile.len() < 2 || segs == 0 {
            return;
        }
        // Нормаль каждого отрезка профиля в плоскости (радиус, y).
        let seg_n: Vec<Vec2> = profile
            .windows(2)
            .map(|w| {
                let t = Vec2::new(w[1].0 - w[0].0, w[1].1 - w[0].1);
                Vec2::new(t.y, -t.x).normalize_or(Vec2::X)
            })
            .collect();
        let crease = 40f32.to_radians().cos();
        // Развёртка без разрывов между кольцами: u — угол, умноженный на самый большой радиус
        // профиля (у основания купола это длина дуги, к макушке столбцы черепицы сходятся, как
        // у настоящего купола), v — длина профиля от его верхнего конца (растёт вниз, как у скатов
        // крыш). Раньше u бралось по радиусу каждого кольца, а v — по высоте его начала: на
        // каждом стыке колец черепица купола съезжала рядом и столбцом. Радиус вершины в u
        // тоже не годится: трапеции колец, разрезанные на треугольники, закручивали столбцы.
        let seg_len = |w: &[(f32, f32)]| Vec2::new(w[1].0 - w[0].0, w[1].1 - w[0].1).length();
        let total: f32 = profile.windows(2).map(seg_len).sum();
        let r_ref = profile.iter().fold(0.05f32, |m, p| m.max(p.0.abs()));
        let mut walked = 0.0;
        for (k, w) in profile.windows(2).enumerate() {
            let n_here = seg_n[k];
            let end_normal = |other: Option<&Vec2>| match other {
                Some(o) if o.dot(n_here) > crease => (n_here + *o).normalize(),
                _ => n_here,
            };
            let na = end_normal(if k > 0 { seg_n.get(k - 1) } else { None });
            let nb = end_normal(seg_n.get(k + 1));
            let ((ra, ya), (rb, yb)) = (w[0], w[1]);
            let (va, vb) = (total - walked, total - walked - seg_len(w));
            walked += seg_len(w);
            let mut ring = Vec::with_capacity((segs + 1) * 2);
            for i in 0..=segs {
                let a = a0 + (a1 - a0) * i as f32 / segs as f32;
                let dir = Vec3::new(a.cos(), 0.0, a.sin());
                let sign = if inward { -1.0 } else { 1.0 };
                let nva = (dir * na.x + Vec3::Y * na.y) * sign;
                let nvb = (dir * nb.x + Vec3::Y * nb.y) * sign;
                ring.push(self.vert(base + dir * ra + Vec3::Y * ya, nva, Vec2::new(a * r_ref, va)));
                ring.push(self.vert(base + dir * rb + Vec3::Y * yb, nvb, Vec2::new(a * r_ref, vb)));
            }
            for i in 0..segs {
                let (a, b, c, d) = (ring[i * 2], ring[i * 2 + 2], ring[i * 2 + 3], ring[i * 2 + 1]);
                // При обходе по углу вверх лицевая сторона смотрит наружу для порядка a, d, c / a, c, b.
                if inward {
                    self.idx.extend_from_slice(&[a, b, c, a, c, d]);
                } else {
                    self.idx.extend_from_slice(&[a, c, b, a, d, c]);
                }
            }
        }
    }

    /// Плоский диск (крышка, вода в цистерне).
    pub fn disc(&mut self, c: Vec3, r: f32, sides: usize, up: bool) {
        let n = if up { Vec3::Y } else { Vec3::NEG_Y };
        let center = self.vert(c, n, Vec2::new(c.x, c.z));
        let ring: Vec<u32> = (0..=sides)
            .map(|i| {
                let a = i as f32 / sides as f32 * std::f32::consts::TAU;
                let p = c + Vec3::new(a.cos() * r, 0.0, a.sin() * r);
                self.vert(p, n, Vec2::new(p.x, p.z))
            })
            .collect();
        for i in 0..sides {
            if up {
                self.idx.extend_from_slice(&[center, ring[i + 1], ring[i]]);
            } else {
                self.idx.extend_from_slice(&[center, ring[i], ring[i + 1]]);
            }
        }
    }

    /// Коробка, повёрнутая вокруг вертикали на `yaw` (радианы, от +X к +Z).
    pub fn obox(&mut self, center: Vec3, half: Vec3, yaw: f32) {
        let (s, c) = yaw.sin_cos();
        let ax = Vec3::new(c, 0.0, s) * half.x;
        let az = Vec3::new(-s, 0.0, c) * half.z;
        let ay = Vec3::Y * half.y;
        for (n, u, v) in [(ax, az, ay), (-ax, ay, az), (az, ay, ax), (-az, ax, ay), (ay, ax, az), (-ay, az, ax)] {
            let f = center + n;
            self.quad([f - u - v, f + u - v, f + u + v, f - u + v], n);
        }
    }

    /// Цилиндрический (полукруглый) свод над прямоугольником: ось вдоль X (`along_x`) или Z.
    /// Рисуется внутренняя сторона (интрадос) и наружная (экстрадос) толщиной `thick`.
    pub fn barrel_vault(&mut self, min: Vec2, max: Vec2, spring: f32, along_x: bool, thick: f32) {
        const N: usize = 16;
        let (span, len) = if along_x { (max.y - min.y, max.x - min.x) } else { (max.x - min.x, max.y - min.y) };
        let r = span / 2.0;
        let c = (min + max) / 2.0;
        let p = |k: usize, t: f32, rr: f32| {
            let a = std::f32::consts::PI * k as f32 / N as f32;
            let off = -a.cos() * rr;
            let y = spring + a.sin() * rr;
            if along_x { Vec3::new(min.x + len * t, y, c.y + off) } else { Vec3::new(c.x + off, y, min.y + len * t) }
        };
        let axis_c = |t: f32| if along_x { Vec3::new(min.x + len * t, spring, c.y) } else { Vec3::new(c.x, spring, min.y + len * t) };
        for k in 0..N {
            let inner = [p(k, 0.0, r), p(k + 1, 0.0, r), p(k + 1, 1.0, r), p(k, 1.0, r)];
            let mid = (inner[0] + inner[2]) / 2.0;
            self.quad(inner, axis_c(0.5) - mid);
            let outer = [p(k, 0.0, r + thick), p(k + 1, 0.0, r + thick), p(k + 1, 1.0, r + thick), p(k, 1.0, r + thick)];
            let mid = (outer[0] + outer[2]) / 2.0;
            self.quad(outer, mid - axis_c(0.5));
        }
    }

    /// Купол-полусфера (или её часть по углу `a0..a1` — конха апсиды), изнутри и снаружи.
    pub fn dome(&mut self, c: Vec3, r: f32, a0: f32, a1: f32, segs: usize, thick: f32) {
        const RINGS: usize = 8;
        let prof = |rr: f32| -> Vec<(f32, f32)> {
            (0..=RINGS)
                .map(|k| {
                    let t = k as f32 / RINGS as f32 * std::f32::consts::FRAC_PI_2;
                    (t.cos() * rr, t.sin() * rr)
                })
                .collect()
        };
        self.lathe_arc(c, &prof(r), a0, a1, segs, true);
        self.lathe_arc(c, &prof(r + thick), a0, a1, segs, false);
    }

    /// Делит меш на части по предметам: связные куски (вершины, совпадающие по положению с
    /// точностью до полумиллиметра, считаются общими — у коробки шесть граней со своими вершинами,
    /// но это один предмет; сетка та же, что у `graphics::push_along_normals`, так что углы,
    /// которые она сшивает, остаются в одной части). `part(min, max)` по рамке куска решает,
    /// в какую часть он пойдёт.
    /// Нормали, UV, вариант текстуры и контактная тень вершин сохраняются; порядок
    /// треугольников внутри части — прежний.
    pub fn split_parts<K: Eq + std::hash::Hash + Copy>(&self, part: impl Fn(Vec3, Vec3) -> K) -> Vec<(K, MeshBuilder)> {
        self.split_by(|things| things.iter().map(|(a, b, _)| part(*a, *b)).collect())
    }

    /// Как [`Self::split_parts`], но части раздаёт `parts`, видя все предметы сразу (рамка и число
    /// треугольников, в порядке первых треугольников).
    pub fn split_by<K: Eq + std::hash::Hash + Copy>(&self, parts: impl FnOnce(&[super::clusters::Thing]) -> Vec<K>) -> Vec<(K, MeshBuilder)> {
        let n = self.pos.len();
        let key = |p: [f32; 3]| ((p[0] * 2000.0).round() as i64, (p[1] * 2000.0).round() as i64, (p[2] * 2000.0).round() as i64);
        // Сварка по положению: у каждой вершины — номер «точки».
        let mut point_of: std::collections::HashMap<(i64, i64, i64), u32> = std::collections::HashMap::with_capacity(n);
        let weld: Vec<u32> = self
            .pos
            .iter()
            .map(|p| {
                let next = point_of.len() as u32;
                *point_of.entry(key(*p)).or_insert(next)
            })
            .collect();
        let mut parent: Vec<u32> = (0..point_of.len() as u32).collect();
        fn find(p: &mut [u32], mut x: u32) -> u32 {
            while p[x as usize] != x {
                p[x as usize] = p[p[x as usize] as usize];
                x = p[x as usize];
            }
            x
        }
        for t in self.idx.chunks_exact(3) {
            let a = find(&mut parent, weld[t[0] as usize]);
            for &v in &t[1..] {
                let b = find(&mut parent, weld[v as usize]);
                if a != b {
                    parent[b as usize] = a;
                }
            }
        }
        // Номер куска по его корню; рамка и число треугольников каждого.
        let mut thing_of = vec![u32::MAX; point_of.len()];
        let mut things: Vec<super::clusters::Thing> = Vec::new();
        for t in self.idx.chunks_exact(3) {
            let k = &mut thing_of[find(&mut parent, weld[t[0] as usize]) as usize];
            if *k == u32::MAX {
                *k = things.len() as u32;
                things.push((Vec3::MAX, Vec3::MIN, 0));
            }
            let e = &mut things[*k as usize];
            for &v in t {
                let p = Vec3::from(self.pos[v as usize]);
                e.0 = e.0.min(p);
                e.1 = e.1.max(p);
            }
            e.2 += 1;
        }
        let part_of = parts(&things);
        // Раскладка треугольников по частям с переиндексацией вершин.
        let mut out: Vec<(K, MeshBuilder)> = Vec::new();
        let mut slot: std::collections::HashMap<K, usize> = std::collections::HashMap::new();
        let mut remap: Vec<(u32, u32)> = vec![(u32::MAX, 0); n];
        for t in self.idx.chunks_exact(3) {
            let r = find(&mut parent, weld[t[0] as usize]);
            let k = part_of[thing_of[r as usize] as usize];
            let s = *slot.entry(k).or_insert_with(|| {
                out.push((k, MeshBuilder::default()));
                out.len() - 1
            });
            let mb = &mut out[s].1;
            let mut ids = [0u32; 3];
            for (j, &v) in t.iter().enumerate() {
                let (owner, id) = remap[v as usize];
                ids[j] = if owner == s as u32 {
                    id
                } else {
                    mb.mark(self.variant_at(v));
                    let id = mb.pos.len() as u32;
                    mb.pos.push(self.pos[v as usize]);
                    mb.nrm.push(self.nrm[v as usize]);
                    mb.uv.push(self.uv[v as usize]);
                    let o = self.occ_at(v as usize);
                    if o > 0.0 {
                        mb.occ.resize(id as usize, 0.0);
                        mb.occ.push(o);
                    }
                    remap[v as usize] = (s as u32, id);
                    id
                };
            }
            mb.idx.extend_from_slice(&ids);
        }
        out
    }

    /// Отдельные предметы меша, см. [`crate::islands`].
    pub(crate) fn islands(&self) -> crate::islands::Islands {
        crate::islands::Islands::new(&self.pos, &self.idx)
    }

    /// Вершины треугольников подряд.
    pub(crate) fn indices(&self) -> &[u32] {
        &self.idx
    }

    /// Упрощённая копия треугольников `idx` для дали (meshoptimizer: схлопывание рёбер по
    /// квадрикам). Поверхность отходит от прежней не дальше чем на `tolerance` м; развёртка (UV) —
    /// тоже (узоры по UV не плывут), нормали и контактная тень — не больше чем на `normal_dev`
    /// (длина разности единичных векторов) и [`LOD_OCC_DEV`]: свет на предметах тот же. Остающиеся
    /// вершины — исходные, со своими нормалями, UV и вариантом текстуры. Через шов (в одной точке
    /// разные нормали или UV) рёбра схлопываются, только если и это укладывается в допуски: у тел
    /// вращения каждое кольцо — свои вершины, и без этого посуда почти не упрощалась бы. Границы
    /// вариантов текстуры не трогаются вовсе.
    ///
    /// `error` — допуск ступени от полной геометрии: по нему сверяется ширина каждого из `islands`
    /// (без них не сверяется), см. [`crate::islands`].
    ///
    /// `keep_border` — не двигать края поверхностей (рёбра с одним треугольником): за краем
    /// продолжение может лежать в соседнем меше со своей ступенью (земля, полы, стены разных
    /// материалов), и между ними открылась бы щель.
    pub(crate) fn simplified(&self, islands: Option<&crate::islands::Islands>, idx: &[u32], error: f32, tolerance: f32, normal_dev: f32, keep_border: bool) -> Vec<u32> {
        let once = |idx: &[u32], tolerance: f32| {
            // Лишние вершины meshoptimizer принял бы за двойников соседних.
            let (part, of) = self.picked(idx);
            part.simplified_once(tolerance, normal_dev, keep_border).into_iter().map(|v| of[v as usize]).collect()
        };
        match islands {
            Some(islands) => islands.simplify(&self.pos, idx, error, tolerance, once),
            None => once(idx, tolerance),
        }
    }

    fn simplified_once(&self, error: f32, normal_dev: f32, keep_border: bool) -> Vec<u32> {
        use meshopt::{SimplifyOptions as O, SimplifyVertex as V};
        let n = self.pos.len();
        let Some((lo, hi)) = self.bounds().filter(|_| error > 0.0) else {
            return self.idx.clone();
        };
        // meshoptimizer меряет ошибку в долях размера меша, а атрибуты — как есть (умноженные
        // на вес). Вес = error / (допуск × размер): отклонение атрибута на допуск стоит столько
        // же, сколько сдвиг поверхности на `error`. У UV допуск — сам `error`.
        let extent = (hi - lo).max_element().max(1e-6);
        let w_n = error / (normal_dev * extent);
        let w_o = error / (LOD_OCC_DEV * extent);
        let w_uv = 1.0 / extent;
        const ATTRS: usize = 6;
        let mut attrs = Vec::with_capacity(n * ATTRS);
        for i in 0..n {
            let (nrm, uv) = (self.nrm[i], self.uv[i]);
            attrs.extend_from_slice(&[nrm[0], nrm[1], nrm[2], self.occ_at(i), uv[0], uv[1]]);
        }
        // Границы вариантов текстуры (в одной точке вершины разных вариантов) не трогаем.
        let mut locks = vec![V::None; n];
        if !self.marks.is_empty() {
            let key = |p: [f32; 3]| p.map(f32::to_bits);
            let mut first: std::collections::HashMap<[u32; 3], (u8, bool)> = std::collections::HashMap::with_capacity(n);
            for v in 0..n {
                let var = self.variant_at(v as u32);
                let e = first.entry(key(self.pos[v])).or_insert((var, false));
                e.1 |= e.0 != var;
            }
            for v in 0..n {
                if first[&key(self.pos[v])].1 {
                    locks[v] = V::Protect;
                }
            }
        }
        let mut opts = O::ErrorAbsolute | O::Prune | O::Permissive;
        if keep_border {
            opts |= O::LockBorder;
        }
        meshopt::simplify_with_attributes_and_locks_decoder(
            &self.idx,
            &self.pos,
            &attrs,
            &[w_n, w_n, w_n, w_o, w_uv, w_uv],
            ATTRS * std::mem::size_of::<f32>(),
            &locks,
            0,
            error,
            opts,
            None,
        )
    }

    /// Меш из треугольников `idx` (номера вершин этого) и какая его вершина какой была. Вершины —
    /// в прежнем порядке, так что варианты текстур остаются отрезками.
    pub(crate) fn picked(&self, idx: &[u32]) -> (MeshBuilder, Vec<u32>) {
        let n = self.pos.len();
        let mut keep = vec![false; n];
        for &v in idx {
            keep[v as usize] = true;
        }
        let mut out = MeshBuilder::default();
        let mut remap = vec![u32::MAX; n];
        let of: Vec<u32> = (0..n as u32).filter(|&v| keep[v as usize]).collect();
        for (id, v) in of.iter().map(|&v| v as usize).enumerate() {
            out.mark(self.variant_at(v as u32));
            out.pos.push(self.pos[v]);
            out.nrm.push(self.nrm[v]);
            out.uv.push(self.uv[v]);
            let o = self.occ_at(v);
            if o > 0.0 {
                out.occ.resize(id, 0.0);
                out.occ.push(o);
            }
            remap[v] = id as u32;
        }
        out.idx = idx.iter().map(|&v| remap[v as usize]).collect();
        (out, of)
    }

    /// Число треугольников.
    pub fn tri_count(&self) -> usize {
        self.idx.len() / 3
    }

    pub fn build(self) -> Mesh {
        // Вариант текстуры — во втором наборе UV (только если в меше есть не нулевой:
        // у остальных мешей лишнего набора нет).
        // Контактная тень — там же, в y.
        let shaded = self.occ.iter().any(|o| *o > 0.0);
        let variants: Option<Vec<[f32; 2]>> = (shaded || self.marks.iter().any(|m| m.1 != 0)).then(|| {
            let mut out = vec![[0.0, 0.0]; self.pos.len()];
            for (k, (at, v)) in self.marks.iter().enumerate() {
                let end = self.marks.get(k + 1).map_or(self.pos.len(), |m| m.0 as usize);
                out[*at as usize..end].fill([*v as f32, 0.0]);
            }
            for (o, s) in out.iter_mut().zip(&self.occ) {
                o[1] = *s;
            }
            out
        });
        let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default())
            .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, self.pos)
            .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, self.nrm)
            .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, self.uv)
            .with_inserted_indices(Indices::U32(self.idx));
        if let Some(v) = variants {
            mesh.insert_attribute(Mesh::ATTRIBUTE_UV_1, v);
        }
        mesh
    }
}

/// UV треугольника в метрах, как у [`MeshBuilder::quad`]: u — вдоль ребра a→b, v — расстояние
/// от вершины c к этому ребру (0 у вершины). У ската шпиля и фронтона c — верх, поэтому v растёт
/// вниз по скату, как у развёртки крыш: черепица на шпиле не растянута и не перевёрнута.
fn tri_uv(a: Vec3, b: Vec3, c: Vec3) -> [[f32; 2]; 3] {
    let ab = b - a;
    let len = ab.length();
    if len < 1e-6 {
        return [[0.0, 0.0], [0.0, 0.0], [0.0, 0.0]];
    }
    let t = ab / len;
    let ac = c - a;
    let along = ac.dot(t);
    let h = (ac - t * along).length();
    [[0.0, h], [len, h], [along, 0.0]]
}

/// Профиль стрельчатой арки: высота над пятой арки в точке `s` (от центра пролёта).
/// `span` — ширина пролёта, `rise` — подъём (≥ span/2; span/2 — полукруглая арка).
pub fn arch_height(s: f32, span: f32, rise: f32) -> f32 {
    let half = span / 2.0;
    let rise = rise.max(half);
    let r = (rise * rise + half * half) / span;
    let d = s.abs() + r - half;
    (r * r - d * d).max(0.0).sqrt()
}

/// Локальная система координат стены: `s` — вдоль стены, `d` — поперёк (толщина), `y` — вверх.
#[derive(Clone, Copy, Debug)]
pub struct WallFrame {
    /// true: стена тянется вдоль X (толщина по Z), false: вдоль Z (толщина по X).
    pub along_x: bool,
}

impl WallFrame {
    pub fn p(&self, s: f32, y: f32, d: f32) -> Vec3 {
        if self.along_x { Vec3::new(s, y, d) } else { Vec3::new(d, y, s) }
    }
    pub fn d_axis(&self) -> Vec3 {
        if self.along_x { Vec3::Z } else { Vec3::X }
    }
    pub fn s_axis(&self) -> Vec3 {
        if self.along_x { Vec3::X } else { Vec3::Z }
    }
    /// Мировой AABB из локальных диапазонов.
    pub fn bounds(&self, s: (f32, f32), y: (f32, f32), d: (f32, f32)) -> (Vec3, Vec3) {
        let a = self.p(s.0, y.0, d.0);
        let b = self.p(s.1, y.1, d.1);
        (a.min(b), a.max(b))
    }
}

/// Заполнение стены над стрельчатой аркой (между дугой и прямоугольником до `top`),
/// плюс выступающий профиль-архивольт по дуге с обеих сторон стены.
pub fn arch_infill(mb: &mut MeshBuilder, trim: &mut MeshBuilder, f: WallFrame, sc: f32, span: f32, spring: f32, rise: f32, top: f32, d0: f32, d1: f32) {
    const N: usize = 16;
    let pts: Vec<(f32, f32)> = (0..=N)
        .map(|i| {
            let s = -span / 2.0 + span * i as f32 / N as f32;
            (s, spring + arch_height(s, span, rise))
        })
        .collect();
    let dm = (d0 + d1) / 2.0;
    for w in pts.windows(2) {
        let ((sa, ya), (sb, yb)) = (w[0], w[1]);
        for (d, sign) in [(d0, -1.0f32), (d1, 1.0)] {
            mb.quad([f.p(sc + sa, ya, d), f.p(sc + sb, yb, d), f.p(sc + sb, top, d), f.p(sc + sa, top, d)], f.d_axis() * sign);
        }
        // Внутренняя поверхность арки (смотрит вниз, к центру проёма).
        let hint = f.p(sc, spring, dm) - f.p(sc + (sa + sb) / 2.0, (ya + yb) / 2.0, dm);
        mb.quad([f.p(sc + sa, ya, d0), f.p(sc + sb, yb, d0), f.p(sc + sb, yb, d1), f.p(sc + sa, ya, d1)], hint);
    }
    // Архивольт.
    for d in [d0 - 0.06, d1 + 0.06] {
        let path: Vec<Vec3> = pts.iter().map(|&(s, y)| f.p(sc + s, y + 0.1, d)).collect();
        trim.beam_path(&path, 0.14, 0.12, f.d_axis());
    }
}

/// Контур окна-ланцета (прямоугольник со стрельчатым верхом) для стекла, с UV 0..1.
pub fn lancet_outline(f: WallFrame, sc: f32, d: f32, width: f32, sill: f32, spring: f32, rise: f32) -> (Vec<Vec3>, Vec<Vec2>) {
    const N: usize = 12;
    let apex = spring + arch_height(0.0, width, rise);
    let h = apex - sill;
    let mut pts = vec![(-width / 2.0, sill), (width / 2.0, sill)];
    for i in 0..=N {
        let s = width / 2.0 - width * i as f32 / N as f32;
        pts.push((s, spring + arch_height(s, width, rise)));
    }
    let world = pts.iter().map(|&(s, y)| f.p(sc + s, y, d)).collect();
    let uvs = pts.iter().map(|&(s, y)| Vec2::new(s / width + 0.5, 1.0 - (y - sill) / h)).collect();
    (world, uvs)
}

/// Крестовый стрельчатый свод над прямоугольной ячейкой, с нервюрами и замковым камнем.
/// Поверхность — верхняя огибающая двух пересекающихся стрельчатых цилиндров.
pub fn rib_vault(web: &mut MeshBuilder, ribs: &mut MeshBuilder, min: Vec2, max: Vec2, spring: f32, rise: f32) {
    const N: usize = 14;
    let (sx, sz) = (max.x - min.x, max.y - min.y);
    let c = (min + max) / 2.0;
    let height = |x: f32, z: f32| spring + arch_height(x - c.x, sx, rise).max(arch_height(z - c.y, sz, rise));
    let p = |i: usize, j: usize| {
        let x = min.x + sx * i as f32 / N as f32;
        let z = min.y + sz * j as f32 / N as f32;
        Vec3::new(x, height(x, z), z)
    };
    for i in 0..N {
        for j in 0..N {
            web.quad([p(i, j), p(i + 1, j), p(i + 1, j + 1), p(i, j + 1)], Vec3::NEG_Y);
        }
    }
    // Диагональные нервюры.
    const M: usize = 20;
    for (a, b) in [(min, max), (Vec2::new(min.x, max.y), Vec2::new(max.x, min.y))] {
        let path: Vec<Vec3> = (0..=M)
            .map(|k| {
                let t = k as f32 / M as f32;
                let q = a.lerp(b, t);
                Vec3::new(q.x, height(q.x, q.y) - 0.12, q.y)
            })
            .collect();
        ribs.beam_path(&path, 0.16, 0.16, Vec3::Y);
    }
    // Поперечные и стенные арки по краям ячейки.
    for z in [min.y, max.y] {
        let path: Vec<Vec3> = (0..=M).map(|k| {
            let x = min.x + sx * k as f32 / M as f32;
            Vec3::new(x, height(x, z) - 0.12, z)
        }).collect();
        ribs.beam_path(&path, 0.2, 0.18, Vec3::Z);
    }
    for x in [min.x, max.x] {
        let path: Vec<Vec3> = (0..=M).map(|k| {
            let z = min.y + sz * k as f32 / M as f32;
            Vec3::new(x, height(x, z) - 0.12, z)
        }).collect();
        ribs.beam_path(&path, 0.2, 0.18, Vec3::X);
    }
    // Замковый камень.
    let top = spring + rise;
    ribs.prism(Vec3::new(c.x, top - 0.45, c.y), 0.38, 0.4, 8);
}

/// Аркбутан: наклонный брус от вершины опоры (`pier`) к стене (`wall`),
/// под ним — четверть арки, которая начинается ниже на опоре и подходит к стене.
pub fn flying_buttress(mb: &mut MeshBuilder, pier: Vec3, wall: Vec3, half_w: f32) {
    const N: usize = 12;
    let top: Vec<Vec3> = (0..=N).map(|i| pier.lerp(wall, i as f32 / N as f32)).collect();
    mb.beam_path(&top, half_w, 0.25, Vec3::Y);
    let low_y = pier.y - 3.0;
    let end_y = wall.y - 0.5;
    let arc: Vec<Vec3> = (0..=N)
        .map(|i| {
            let t = i as f32 / N as f32;
            let mut p = pier.lerp(wall, t);
            p.y = low_y + (end_y - low_y) * (1.0 - (1.0 - t) * (1.0 - t)).sqrt();
            p
        })
        .collect();
    mb.beam_path(&arc, half_w, 0.22, Vec3::Y);
    // Стойки между аркой и брусом.
    for i in (2..N).step_by(3) {
        mb.beam(arc[i], top[i], half_w * 0.6, 0.08, (wall - pier).normalize());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// UV треугольника — в метрах: черепица на шпиле не тянется, вершина сверху (v = 0).
    /// Деление по предметам: каждый треугольник попадает ровно в одну часть, предмет (коробка из
    /// шести граней со своими вершинами) не рвётся, а позиции, нормали, UV, варианты и контактная
    /// тень вершин остаются прежними.
    #[test]
    fn split_parts_keeps_every_triangle_and_its_data() {
        let mut m = MeshBuilder::default();
        m.cuboid(Vec3::ZERO, Vec3::splat(0.5));
        m.mark(3);
        m.cuboid(Vec3::new(10.0, 0.0, 0.0), Vec3::new(10.3, 2.0, 0.3));
        let from = m.pos.len() as u32;
        m.prism(Vec3::new(20.0, 0.0, 20.0), 0.2, 0.4, 8);
        m.occlude_from(from, |p| p.y);
        m.mark(0);
        // Стена 6 м — «крупное».
        m.cuboid(Vec3::new(-3.0, 0.0, 5.0), Vec3::new(3.0, 3.0, 5.4));
        let parts = m.split_parts(|a, b| if (b - a).max_element() >= 4.0 { None } else { Some(((a.x + b.x) / 2.0 / 16.0).floor() as i32) });
        let key = |t: ([Vec3; 3], [Vec3; 3], [Vec2; 3], u8)| format!("{t:?}");
        let mut before: Vec<String> = m.triangles_full().map(key).collect();
        let mut after: Vec<String> = parts.iter().flat_map(|(_, p)| p.triangles_full().map(key).collect::<Vec<_>>()).collect();
        before.sort();
        after.sort();
        assert_eq!(before, after);
        // Стена — отдельно; три мелких предмета — по своим клеткам x: 0, 0 и 1.
        let tris = |k: Option<i32>| parts.iter().filter(|(p, _)| *p == k).map(|(_, b)| b.triangles().count()).sum::<usize>();
        assert_eq!(tris(None), 12);
        assert_eq!(tris(Some(0)), 24);
        assert_eq!(tris(Some(1)), m.triangles().count() - 36);
        // Контактная тень призмы и вариант второй коробки доехали до своих частей.
        let shaded: f32 = parts.iter().map(|(_, b)| b.occ.iter().sum::<f32>()).sum();
        assert!((shaded - m.occ.iter().sum::<f32>()).abs() < 1e-4);
        let marked = parts.iter().map(|(_, b)| b.variant_counts()[3]).sum::<usize>();
        assert_eq!(marked, m.variant_counts()[3]);
    }

    /// Упрощённая копия: гладкий кувшин (48 сторон, 24 кольца) теряет большую часть
    /// треугольников, но каждая его исходная вершина остаётся в пределах допуска от новой
    /// поверхности; оставшиеся вершины — исходные (с теми же нормалью, UV и вариантом); коробка
    /// другого варианта цела; кубик мельче допуска пропадает; верёвка вдвое тоньше допуска
    /// остаётся и на экране почти не тоньше, а нитка в двадцать раз тоньше пропадает.
    #[test]
    fn simplified_stays_within_error() {
        let mut m = MeshBuilder::default();
        let profile: Vec<(f32, f32)> = (0..=24)
            .map(|i| {
                let t = i as f32 / 24.0;
                (0.12 + 0.08 * (t * std::f32::consts::PI).sin(), t * 0.5)
            })
            .collect();
        m.lathe(Vec3::ZERO, &profile, 48);
        let jug = m.triangles().count();
        m.mark(3);
        m.cuboid(Vec3::new(1.0, 0.0, 0.0), Vec3::new(1.3, 0.2, 0.3));
        m.mark(0);
        m.cuboid(Vec3::new(2.0, 0.0, 0.0), Vec3::splat(0.005) + Vec3::new(2.0, 0.0, 0.0));
        let error = 0.02;
        for (x, r) in [(3.0, 0.005), (4.0, 0.0005)] {
            // Звенья — как у бельевой верёвки, 40 см: каждое — отдельный предмет.
            m.beam_path(&(0..=10).map(|i| Vec3::new(x, 0.0, i as f32 * 0.4)).collect::<Vec<_>>(), r, r, Vec3::Y);
        }
        let (s, _) = m.picked(&m.simplified(Some(&m.islands()), m.indices(), error, error, LOD_NORMAL_DEV, false));
        let s_jug: Vec<[Vec3; 3]> = s.triangles().filter(|t| t.iter().all(|p| p.x < 0.5)).collect();
        assert!(s_jug.len() * 4 < jug, "кувшин: {} → {}", jug, s_jug.len());
        // Каждая исходная вершина кувшина — не дальше допуска; оценка квадрик занижает его, но не вдвое.
        let dist = |p: Vec3, t: &[Vec3; 3]| {
            let (a, b, c) = (t[0], t[1], t[2]);
            let n = (b - a).cross(c - a).normalize_or_zero();
            let q = p - n * (p - a).dot(n);
            let inside = [(a, b), (b, c), (c, a)].iter().all(|(u, v)| (*v - *u).cross(q - *u).dot(n) >= -1e-6);
            if inside {
                return (p - q).length();
            }
            let seg = |u: Vec3, v: Vec3| {
                let d = v - u;
                let k = ((p - u).dot(d) / d.length_squared().max(1e-12)).clamp(0.0, 1.0);
                (p - (u + d * k)).length()
            };
            seg(a, b).min(seg(b, c)).min(seg(c, a))
        };
        let worst = m.pos[..].iter().map(|p| Vec3::from(*p)).filter(|p| p.x < 0.5).map(|p| s_jug.iter().map(|t| dist(p, t)).fold(f32::MAX, f32::min)).fold(0.0, f32::max);
        assert!(worst <= error * 2.0, "наибольшее отклонение {worst} м");
        // Оставшиеся вершины — исходные, со своими атрибутами и вариантом.
        let orig: std::collections::HashSet<String> = (0..m.pos.len()).map(|i| format!("{:?}", (m.pos[i], m.nrm[i], m.uv[i], m.variant_at(i as u32)))).collect();
        assert!((0..s.pos.len()).all(|i| orig.contains(&format!("{:?}", (s.pos[i], s.nrm[i], s.uv[i], s.variant_at(i as u32))))));
        // Коробка варианта 3 — все 12 треугольников, кубика 5 мм нет.
        assert_eq!(s.triangles_with_variant().filter(|(_, v)| *v == 3).count(), 12);
        let area = |m: &MeshBuilder, x: f32| m.triangles().filter(|t| (t[0].x - x).abs() < 0.3).map(|t| (t[1] - t[0]).cross(t[2] - t[0]).length() * 0.5).sum::<f32>();
        assert_eq!(area(&s, 2.0), 0.0);
        let (rope, was) = (area(&s, 3.0), area(&m, 3.0));
        // Площадь вокруг верёвки вчетверо больше её вида сбоку: на экране она теряет меньше 0,4
        // допуска ширины (`islands::WIDTH_LOSS`), то есть пятой доли пикселя.
        let lost = (was - rope) / (4.0 * 4.0);
        assert!(lost.abs() < 0.4 * error && rope > 0.5 * was && was > 0.1, "верёвка: {was} → {rope} м²");
        assert!(area(&m, 4.0) > 0.01 && area(&s, 4.0) == 0.0);
    }

    /// Вариант текстуры едет во втором наборе UV: у каждой вершины тот, что был помечен перед
    /// её добавлением; добавленный меш без меток берёт текущий вариант, а со своими — хранит их.
    #[test]
    fn marks_become_second_uv_set() {
        let quad = |m: &mut MeshBuilder| m.quad([Vec3::ZERO, Vec3::X, Vec3::new(1.0, 1.0, 0.0), Vec3::Y], Vec3::Z);
        let mut m = MeshBuilder::default();
        quad(&mut m);
        m.mark(4);
        quad(&mut m);
        let mut plain = MeshBuilder::default();
        quad(&mut plain);
        m.append(plain);
        let mut own = MeshBuilder::default();
        own.mark(7);
        quad(&mut own);
        own.mark(0);
        quad(&mut own);
        m.append(own);
        quad(&mut m);
        // После обрезки у четырёхугольника 6 вершин (два отдельных треугольника), до неё — 4.
        let clipped = m.clipped(|_| 1.0).build();
        for (mesh, per_quad) in [(m.build(), 4), (clipped, 6)] {
            let Some(bevy::mesh::VertexAttributeValues::Float32x2(uv)) = mesh.attribute(Mesh::ATTRIBUTE_UV_1) else { panic!("нет второго набора UV") };
            let got: Vec<u8> = uv.chunks(per_quad).map(|q| q[0][0] as u8).collect();
            assert_eq!(got, [0, 4, 4, 7, 0, 4]);
            assert!(uv.chunks(per_quad).all(|q| q.iter().all(|v| v == &q[0])));
        }
        // Без меток второго набора нет: у остальных мешей лишних данных не появляется.
        let mut none = MeshBuilder::default();
        quad(&mut none);
        assert!(none.build().attribute(Mesh::ATTRIBUTE_UV_1).is_none());
        // Контактная тень едет во втором наборе UV (y) и переживает append и clipped.
        let mut shade = MeshBuilder::default();
        shade.quad([Vec3::ZERO, Vec3::X, Vec3::new(1.0, 0.0, 1.0), Vec3::Z], Vec3::Y);
        shade.occlude_from(0, |p| p.x);
        let mut all = MeshBuilder::default();
        all.quad([Vec3::ZERO, Vec3::X, Vec3::new(1.0, 0.0, 1.0), Vec3::Z], Vec3::Y);
        all.append(shade.clipped(|p| 0.5 - p.x));
        let mesh = all.build();
        let Some(bevy::mesh::VertexAttributeValues::Float32x2(uv)) = mesh.attribute(Mesh::ATTRIBUTE_UV_1) else { panic!("нет тени") };
        assert!(uv[..4].iter().all(|v| v[1] == 0.0));
        assert!(uv[4..].iter().all(|v| v[1] <= 0.5 + 1e-5) && uv[4..].iter().any(|v| (v[1] - 0.5).abs() < 1e-5));
    }

    #[test]
    fn tri_uv_is_metric_and_apex_is_up() {
        let mut mb = MeshBuilder::default();
        mb.tri(Vec3::new(0.0, 0.0, 0.0), Vec3::new(4.0, 0.0, 0.0), Vec3::new(1.0, 3.0, 0.0), Vec3::Z);
        let uv: Vec<Vec2> = mb.uv.iter().map(|u| Vec2::from(*u)).collect();
        assert!(uv[0].distance(Vec2::new(0.0, 3.0)) < 1e-5);
        assert!(uv[1].distance(Vec2::new(4.0, 3.0)) < 1e-5);
        assert!(uv[2].distance(Vec2::new(1.0, 0.0)) < 1e-5);
        // Длины рёбер в UV совпадают с длинами в мире.
        for (i, j) in [(0, 1), (1, 2), (2, 0)] {
            let world = Vec3::from(mb.pos[i]).distance(Vec3::from(mb.pos[j]));
            assert!((uv[i].distance(uv[j]) - world).abs() < 1e-4);
        }
    }

    /// У купола одна и та же вершина на стыке колец получает одни и те же UV (без шва),
    /// а v растёт вниз от макушки, как на скатах крыш.
    #[test]
    fn dome_uv_has_no_seams_between_rings() {
        let mut mb = MeshBuilder::default();
        mb.dome(Vec3::ZERO, 3.0, 0.0, std::f32::consts::TAU, 16, 0.0);
        let mut seen: Vec<(Vec3, Vec3, Vec2)> = Vec::new();
        for i in 0..mb.pos.len() {
            let (p, n, uv) = (Vec3::from(mb.pos[i]), Vec3::from(mb.nrm[i]), Vec2::from(mb.uv[i]));
            // Шов по кругу (угол 0 = 2π) и вырожденная макушка — законные разрывы u.
            if p.xz().length() < 1e-3 {
                assert!(uv.y.abs() < 1e-4, "на макушке v = 0, а не {}", uv.y);
                continue;
            }
            for (q, m, w) in &seen {
                if q.distance(p) < 1e-4 && m.dot(n) > 0.0 && (w.x - uv.x).abs() < 1.0 {
                    assert!(w.distance(uv) < 1e-4, "шов развёртки в {p}: {w} и {uv}");
                }
            }
            seen.push((p, n, uv));
        }
        let base = mb.uv.iter().map(|u| u[1]).fold(0.0f32, f32::max);
        assert!((base - 3.0 * std::f32::consts::FRAC_PI_2).abs() < 0.05, "у основания v — длина дуги профиля: {base}");
    }
}

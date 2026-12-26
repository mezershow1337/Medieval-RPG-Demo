//! Что видно из точек замера, без видеокарты: сколько мешей и треугольников уровня и дальней
//! земли в поле зрения, сколько из них на деле видны хоть одним пикселем и сколько проходит
//! отсев закрытого — такой, как у Bevy, и свой (`bevy_shaders`), и не пропадает ли в нём видимое.
//!
//! `cargo test --release view_census -- --ignored --nocapture`; точки — `MRPG_PROBE_VIEWS`
//! (`место,dx,dy,dz,tx,ty,tz;…`, как в `MRPG_TOUR`), дальность — `MRPG_PROBE_FAR`.

use super::*;

const W: usize = 1920;
const H: usize = 1080;

/// Меш для проверки: треугольники и рамка в мировых координатах.
struct Item {
    name: String,
    tris: Vec<[Vec3; 3]>,
    lo: Vec3,
    hi: Vec3,
    /// Дальняя земля (рисуется и за дальностью прорисовки).
    far: bool,
    /// Глубина дальней земли у каждой точки своя (far_depth.wesl), а не разложена от вершин.
    exact: bool,
    /// Материал уровня и какие атрибуты есть у вершин (от них — вариант шейдера).
    surface: Option<(Mat, String)>,
}

fn item(name: String, mesh: &Mesh, origin: Vec3, far: bool) -> Option<Item> {
    let Some(bevy::mesh::VertexAttributeValues::Float32x3(pos)) = mesh.attribute(Mesh::ATTRIBUTE_POSITION) else { return None };
    let pos: Vec<Vec3> = pos.iter().map(|p| Vec3::from(*p) + origin).collect();
    let idx: Vec<usize> = mesh.indices()?.iter().collect();
    let (lo, hi) = pos.iter().fold((Vec3::MAX, Vec3::MIN), |(a, b), p| (a.min(*p), b.max(*p)));
    Some(Item { name, tris: idx.chunks_exact(3).map(|t| [pos[t[0]], pos[t[1]], pos[t[2]]]).collect(), lo, hi, far, exact: false, surface: None })
}

/// Участок дальней земли — с той рамкой, что получает видеокарта.
fn far_item(c: crate::far_terrain::ViewChunk) -> Option<Item> {
    let (mesh, drawn) = (c.build)();
    let i = item(c.name, &mesh, c.at, true)?;
    let (lo, hi) = (Vec3::from(drawn.min()) + c.at, Vec3::from(drawn.max()) + c.at);
    assert!(i.lo.cmpge(lo - 0.01).all() && i.hi.cmple(hi + 0.01).all(), "{}: рисуется за рамкой: {} … {} вместо {lo} … {hi}", i.name, i.lo, i.hi);
    Some(Item { lo, hi, exact: c.by_screen, ..i })
}

/// Камера замера: обзор 80° по вертикали, 16:9.
struct Eye {
    at: Vec3,
    view: bevy::math::Affine3A,
    ty: f32,
    tx: f32,
    /// Дальность прорисовки и купол неба, м.
    far: f32,
    dome: f32,
}

const NEAR: f32 = 0.1;

impl Eye {
    /// Камера у места `place`: сдвиг камеры и точки, куда она смотрит (`v` — шесть чисел, как в
    /// `MRPG_TOUR`).
    fn new(place: &str, v: &[f32], far: f32) -> Self {
        let at = place_pos(place).unwrap();
        let tf = Transform::from_translation(at + Vec3::new(v[0], v[1], v[2])).looking_at(at + Vec3::new(v[3], v[4], v[5]), Vec3::Y);
        let ty = 40f32.to_radians().tan();
        Eye { at: tf.translation, view: tf.compute_affine().inverse(), ty, tx: ty * W as f32 / H as f32, far, dome: far * 0.9 }
    }

    /// Точка в осях камеры: x — вправо, y — вверх, z — вперёд.
    fn to_view(&self, p: Vec3) -> Vec3 {
        let v = self.view.transform_point3(p);
        Vec3::new(v.x, v.y, -v.z)
    }

    fn sees(&self, i: &Item) -> bool {
        let c = self.to_view((i.lo + i.hi) * 0.5);
        let m = self.view.matrix3;
        let h = (i.hi - i.lo) * 0.5;
        let ext = |n: Vec3| {
            let w = Vec3::new(m.x_axis.dot(n.into()), m.y_axis.dot(n.into()), m.z_axis.dot(n.into())).abs();
            w.dot(h)
        };
        // Боковые плоскости в осях камеры (вперёд — −z матрицы вида).
        let v = Vec3::new(c.x, c.y, -c.z);
        let planes = [Vec3::new(1.0, 0.0, -self.tx), Vec3::new(-1.0, 0.0, -self.tx), Vec3::new(0.0, 1.0, -self.ty), Vec3::new(0.0, -1.0, -self.ty), Vec3::NEG_Z];
        planes.iter().all(|n| v.dot(*n) + ext(*n) > 0.0) && (i.far || c.z - ext(Vec3::Z) < self.far)
    }

    /// Экранная рамка (доли кадра) и ближняя глубина (1/z) рамки меша; `None` — задевает камеру.
    fn rect(&self, i: &Item) -> Option<(Vec2, Vec2, f32)> {
        let (mut a, mut b, mut z) = (Vec2::MAX, Vec2::MIN, f32::MAX);
        for k in 0..8 {
            let p = Vec3::new(if k & 1 == 0 { i.lo.x } else { i.hi.x }, if k & 2 == 0 { i.lo.y } else { i.hi.y }, if k & 4 == 0 { i.lo.z } else { i.hi.z });
            let v = self.to_view(p);
            if v.z < NEAR {
                return None;
            }
            let uv = Vec2::new(0.5 + 0.5 * v.x / (v.z * self.tx), 0.5 - 0.5 * v.y / (v.z * self.ty));
            a = a.min(uv);
            b = b.max(uv);
            z = z.min(v.z);
        }
        Some((a, b, 1.0 / z))
    }
}

/// Расстояние, на котором рисуется дальняя земля (`far_clip` в far_land.wesl).
fn squeezed(d: f32, dome: f32) -> f32 {
    let (from, to) = crate::graphics::FAR_LAYER;
    let s0 = dome * from;
    if d <= s0 {
        return d;
    }
    s0 + dome * (to - from) * (d / s0).ln() / (52800.0 / s0).max(2.0).ln()
}

struct Frame {
    /// Глубина 1/z (больше — ближе), чей пиксель и какого треугольника.
    depth: Vec<f32>,
    owner: Vec<u32>,
    tri: Vec<u32>,
    drawn: u32,
    /// Точки, которых нет: по месту в мире.
    hides: Option<Box<dyn Fn(Vec3) -> bool>>,
    /// Сдвиг центров точек, как у TAA.
    jitter: Vec2,
    /// Нормали нарисованных треугольников (по номеру в `tri`).
    normals: Vec<Vec3>,
}

impl Frame {
    fn new() -> Self {
        Frame { depth: vec![0.0; W * H], owner: vec![u32::MAX; W * H], tri: vec![0; W * H], drawn: 0, hides: None, jitter: Vec2::ZERO, normals: vec![Vec3::ZERO] }
    }

    /// `exact` — глубина дальней земли считается у каждой точки, а не раскладывается от вершин.
    fn triangle(&mut self, eye: &Eye, t: &[Vec3; 3], id: u32, far: bool, exact: bool) {
        // Глубина дальней земли поджата к куполу неба, как в far_land.wesl (`far_clip`).
        let v = t.map(|p| {
            let v = eye.to_view(p);
            if far && !exact { v * (squeezed(v.length(), eye.dome) / v.length()) } else { v }
        });
        // Отрезаем то, что ближе ближней плоскости.
        let mut poly: Vec<Vec3> = Vec::with_capacity(4);
        for k in 0..3 {
            let (p, q) = (v[k], v[(k + 1) % 3]);
            if p.z >= NEAR {
                poly.push(p);
            }
            if (p.z >= NEAR) != (q.z >= NEAR) {
                poly.push(p + (q - p) * ((NEAR - p.z) / (q.z - p.z)));
            }
        }
        if poly.len() < 3 {
            return;
        }
        let s: Vec<Vec3> = poly.iter().map(|p| Vec3::new((0.5 + 0.5 * p.x / (p.z * eye.tx)) * W as f32, (0.5 - 0.5 * p.y / (p.z * eye.ty)) * H as f32, 1.0 / p.z)).collect();
        let limit = if far { 0.0 } else { 1.0 / eye.dome };
        self.drawn += 1;
        self.normals.push((t[1] - t[0]).cross(t[2] - t[0]).normalize_or_zero());
        for k in 1..s.len() - 1 {
            let (a, b, c) = (s[0], s[k], s[k + 1]);
            let area = (b.x - a.x) * (c.y - a.y) - (c.x - a.x) * (b.y - a.y);
            // Лицевые — против часовой стрелки (на экране с осью вниз площадь отрицательная).
            if area >= 0.0 {
                continue;
            }
            let (x0, x1) = (a.x.min(b.x).min(c.x), a.x.max(b.x).max(c.x));
            let (y0, y1) = (a.y.min(b.y).min(c.y), a.y.max(b.y).max(c.y));
            let mid = self.jitter + 0.5;
            let (x0, x1) = ((x0 - mid.x).ceil().max(0.0) as usize, (x1 - mid.x).floor().min(W as f32 - 1.0));
            let (y0, y1) = ((y0 - mid.y).ceil().max(0.0) as usize, (y1 - mid.y).floor().min(H as f32 - 1.0));
            if x1 < x0 as f32 || y1 < y0 as f32 {
                continue;
            }
            for y in y0..=y1 as usize {
                for x in x0..=x1 as usize {
                    let p = Vec2::new(x as f32, y as f32) + mid;
                    let e = |u: Vec3, w: Vec3| ((w.x - u.x) * (p.y - u.y) - (p.x - u.x) * (w.y - u.y)) / area;
                    let (wc, wa, wb) = (e(a, b), e(b, c), e(c, a));
                    if wa < 0.0 || wb < 0.0 || wc < 0.0 {
                        continue;
                    }
                    let mut z = wa * a.z + wb * b.z + wc * c.z;
                    let ray = Vec3::new((p.x / W as f32 * 2.0 - 1.0) * eye.tx, (1.0 - p.y / H as f32 * 2.0) * eye.ty, 1.0);
                    if self.hides.as_ref().is_some_and(|f| f(eye.view.inverse().transform_point3(Vec3::new(ray.x, ray.y, -1.0) / z))) {
                        continue;
                    }
                    if far && exact {
                        // На сколько расстояние до точки длиннее её глубины.
                        z = ray.length() / squeezed(ray.length() / z, eye.dome);
                    }
                    let at = y * W + x;
                    if z > self.depth[at] && z > limit {
                        self.depth[at] = z;
                        self.owner[at] = id;
                        self.tri[at] = self.drawn;
                    }
                }
            }
        }
    }

    /// Сколько точек красит видеокарта на одну видимую: она красит четвёрками 2 × 2, по четвёрке
    /// на каждый треугольник, который в ней виден. `of` — чьи точки считать.
    fn shading(&self, of: impl Fn(u32) -> bool) -> f32 {
        let (mut quads, mut pixels) = (0usize, 0usize);
        for y in (0..H).step_by(2) {
            for x in (0..W).step_by(2) {
                let at = [y * W + x, y * W + x + 1, (y + 1) * W + x, (y + 1) * W + x + 1];
                let mut t: Vec<u32> = at.iter().filter(|a| self.owner[**a] != u32::MAX && of(self.owner[**a])).map(|a| self.tri[*a]).collect();
                pixels += t.len();
                t.sort_unstable();
                t.dedup();
                quads += t.len();
            }
        }
        (quads * 4) as f32 / pixels.max(1) as f32
    }

    /// Как точки города ложатся в волны видеокарты (64 точки — 16 четвёрок подряд, у каждого из
    /// четырёх растеризаторов свои клетки 32 × 32): `of` — (вариант шейдера, место в очереди
    /// отрисовки, строка таблицы, слои фото с повтором сверху) у меша. Волна считает точку целиком
    /// столько раз, сколько в ней разных строк (`SURF_WAVE`), а фото — по разу на каждую проекцию,
    /// что нужна хоть одной её точке. Возвращает (волн, кругов, проекций сейчас, проекций, если у
    /// каждой точки свои подряд).
    fn waves(&self, of: impl Fn(u32) -> Option<(u32, u32, u32, bool)>) -> [usize; 4] {
        let mut quads: Vec<(u32, u32, u32, u32, u32, u8, u8)> = Vec::new();
        for y in (0..H).step_by(2) {
            for x in (0..W).step_by(2) {
                let mut seen = [0u32; 4];
                for (k, at) in [y * W + x, y * W + x + 1, (y + 1) * W + x, (y + 1) * W + x + 1].into_iter().enumerate() {
                    let t = self.tri[at];
                    if self.owner[at] == u32::MAX || seen[..k].contains(&t) {
                        continue;
                    }
                    seen[k] = t;
                    let Some((variant, order, row, two)) = of(self.owner[at]) else { continue };
                    // Проекции с заметным весом, как в `photo_triplanar`: стены по x и по z, верх.
                    let n = self.normals[t as usize].abs();
                    let w = n * n * n * n;
                    let w = w / (w.x + w.y + w.z);
                    let mut mask = 0u8;
                    for (bit, v) in [(1, w.x), (2, w.z), (if two { 12 } else { 4 }, w.y)] {
                        if v > 1.0 / 256.0 {
                            mask |= bit;
                        }
                    }
                    let se = ((x / 32) + (y / 32) * 2) as u32 & 3;
                    quads.push((variant * 4 + se, order, t, (y * W + x) as u32, row, mask, mask.count_ones() as u8));
                }
            }
        }
        quads.sort_unstable();
        let mut out = [0; 4];
        for group in quads.chunk_by(|a, b| a.0 == b.0) {
            for wave in group.chunks(16) {
                out[0] += 1;
                let mut rows: Vec<u32> = wave.iter().map(|q| q.4).collect();
                rows.sort_unstable();
                rows.dedup();
                out[1] += rows.len();
                for r in rows {
                    let own = || wave.iter().filter(|q| q.4 == r);
                    out[2] += own().fold(0, |m, q| m | q.5).count_ones() as usize;
                    out[3] += own().map(|q| q.6).max().unwrap() as usize;
                }
            }
        }
        out
    }

    /// Пирамида глубины, как у Bevy: стороны нижнего мипа — степени двойки, в каждой клетке — самая
    /// дальняя глубина.
    fn pyramid(&self) -> Vec<(usize, usize, Vec<f32>)> {
        let (w, h) = (1024usize, 512usize);
        let mut m = vec![f32::MAX; w * h];
        for y in 0..H {
            for x in 0..W {
                let d = self.depth[y * W + x];
                for my in y * h / H..=((y + 1) * h).div_ceil(H).min(h) - 1 {
                    for mx in x * w / W..=((x + 1) * w).div_ceil(W).min(w) - 1 {
                        m[my * w + mx] = m[my * w + mx].min(d);
                    }
                }
            }
        }
        let mut out = vec![(w, h, m)];
        while let Some((w, h, m)) = out.last().filter(|(w, h, _)| *w > 1 || *h > 1) {
            let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
            let mut n = vec![f32::MAX; nw * nh];
            for y in 0..*h {
                for x in 0..*w {
                    let k = (y * nh / h) * nw + x * nw / w;
                    n[k] = n[k].min(m[y * w + x]);
                }
            }
            out.push((nw, nh, n));
        }
        out
    }
}

/// Самая дальняя глубина под рамкой так, как её берёт Bevy: четыре клетки одного мипа.
fn farthest_bevy(pyr: &[(usize, usize, Vec<f32>)], a: Vec2, b: Vec2) -> f32 {
    let size = (b - a) * Vec2::new(pyr[0].0 as f32, pyr[0].1 as f32);
    let level = size.max_element().log2().ceil().max(0.0) as usize;
    let Some((w, h, m)) = pyr.get(level) else { return 0.0 };
    let at = |x: usize, y: usize| if x < *w && y < *h { m[y * w + x] } else { 0.0 };
    let (x, y) = ((a.x * *w as f32).max(0.0) as usize, (a.y * *h as f32).max(0.0) as usize);
    at(x, y).min(at(x + 1, y)).min(at(x, y + 1)).min(at(x + 1, y + 1))
}

/// Мип и клетки под рамкой (её частью в кадре): самый мелкий мип, где клеток не больше `n`.
fn cells(pyr: &[(usize, usize, Vec<f32>)], a: Vec2, b: Vec2, n: usize) -> (usize, [usize; 2], [usize; 2]) {
    let (a, b) = (a.clamp(Vec2::ZERO, Vec2::ONE), b.clamp(Vec2::ZERO, Vec2::ONE));
    let cell = |v: f32, n: usize| ((v * n as f32) as usize).min(n - 1);
    (0..pyr.len())
        .map(|l| (l, [cell(a.x, pyr[l].0), cell(a.y, pyr[l].1)], [cell(b.x, pyr[l].0), cell(b.y, pyr[l].1)]))
        .find(|(_, p, q)| (q[0] - p[0] + 1) * (q[1] - p[1] + 1) <= n)
        .unwrap()
}

/// Глубина (1/z) граней рамки линейна по экрану: при X, при Y (от −1 до 1) и в середине кадра.
/// Первые — грани, повёрнутые к камере, вторые — те, где луч из рамки выходит.
fn faces(eye: &Eye, i: &Item) -> [Vec<Vec3>; 2] {
    let rows = eye.view.matrix3.transpose();
    // Строки вида: вправо, вверх, назад.
    let (right, up, ahead) = (Vec3::from(rows.x_axis), Vec3::from(rows.y_axis), -Vec3::from(rows.z_axis));
    let mid = (i.lo + i.hi) * 0.5 - eye.at;
    let half = (i.hi - i.lo) * 0.5 + 0.01 + 2.0e-4 * mid.length();
    let side = |s: f32| {
        (0..3)
            .filter(|&k| mid[k].abs() > half[k])
            .map(|k| Vec3::new(right[k] * eye.tx, up[k] * eye.ty, ahead[k]) / (mid[k] + s * mid[k].signum() * half[k]))
            .collect()
    };
    [side(-1.0), side(1.0)]
}

/// Закрыт ли меш уровня: в каждой клетке рамка дальше нарисованного или её там нет
/// (`mrpg_hidden` в bevy_shaders.rs).
fn hidden(pyr: &[(usize, usize, Vec<f32>)], eye: &Eye, i: &Item, (a, b, z): (Vec2, Vec2, f32), n: usize) -> bool {
    let [front, leave] = faces(eye, i);
    let (l, p, q) = cells(pyr, a, b, n);
    let (w, h, m) = &pyr[l];
    (p[1]..=q[1]).all(|y| {
        (p[0]..=q[0]).all(|x| {
            let at = Vec2::new((x as f32 + 0.5) / *w as f32 * 2.0 - 1.0, 1.0 - (y as f32 + 0.5) / *h as f32 * 2.0);
            let mid = |v: &Vec3| v.x * at.x + v.y * at.y + v.z;
            let edge = |v: &Vec3| v.x.abs() / *w as f32 + v.y.abs() / *h as f32;
            let near = front.iter().map(|v| mid(v) + edge(v)).fold(z, f32::min);
            let gone = leave.iter().map(|v| mid(v) - edge(v)).fold(m[y * w + x], f32::max);
            near < gone
        })
    })
}

/// Закрыт ли участок дальней земли: сравниваются расстояния (она ложится у купола неба) — тоже
/// `mrpg_hidden`.
fn far_hidden(pyr: &[(usize, usize, Vec<f32>)], eye: &Eye, i: &Item, (a, b, _): (Vec2, Vec2, f32), n: usize) -> bool {
    let near = ((eye.at - (i.lo + i.hi) * 0.5).abs() - (i.hi - i.lo) * 0.5).max(Vec3::ZERO).length();
    let d = squeezed(near * 0.95 - 1.0, eye.dome);
    let (l, p, q) = cells(pyr, a, b, n);
    let (w, h, m) = &pyr[l];
    (p[1]..=q[1]).all(|y| {
        (p[0]..=q[0]).all(|x| {
            // Самый косой луч клетки.
            let edge = |c: usize, n: usize| (c as f32 / n as f32 * 2.0 - 1.0).abs().max(((c + 1) as f32 / n as f32 * 2.0 - 1.0).abs());
            let k = (1.0 + (edge(x, *w) * eye.tx).powi(2) + (edge(y, *h) * eye.ty).powi(2)).sqrt();
            k < d * m[y * w + x]
        })
    })
}

fn culled(pyr: &[(usize, usize, Vec<f32>)], eye: &Eye, i: &Item) -> bool {
    let n = crate::bevy_shaders::CULL_CELLS;
    eye.rect(i).is_some_and(|r| if i.far { far_hidden(pyr, eye, i, r, n) } else { hidden(pyr, eye, i, r, n) })
}

/// Все меши уровня, как их строит `spawn_level`.
fn level_parts() -> Vec<DecorMesh> {
    build_decor_meshes(level_pieces(), DetailSplit::from_env())
}

/// Геометрия уровня по кускам «материал × участок».
fn level_pieces() -> Vec<((Mat, Chunk), MeshBuilder)> {
    keep_meshes();
    let layout = shared_full();
    let mut decor = layout.decor.clone();
    for block in &layout.blocks {
        let size = block.aabb.max - block.aabb.min;
        let chunk = if size.x > CHUNK * 2.0 || size.z > CHUNK * 2.0 { (i16::MAX, i16::MAX) } else { chunk_of((block.aabb.min + block.aabb.max) / 2.0) };
        let m = decor.entry((block.mat, chunk)).or_default();
        m.mark(block.variant);
        m.cuboid(block.aabb.min, block.aabb.max);
    }
    decor.values_mut().for_each(|m| m.mark(0));
    if let Some(ground) = &layout.ground {
        terrain::terrain_meshes(ground, &mut decor);
    }
    let mut decor: Vec<((Mat, Chunk), MeshBuilder)> = decor.into_iter().collect();
    decor.sort_by_key(|(k, _)| *k);
    decor
}

#[test]
#[ignore]
fn view_census() {
    let spec = std::env::var("MRPG_PROBE_VIEWS").unwrap_or_else(|_| {
        "agora,-8,1.7,6,10,1.5,-6;port_market,0,1.7,-14,0,1.5,10;garrison,-8,1.7,8,8,1.5,-8;agora,90,70,90,0,0,0;phocas_village,-8,1.7,8,8,1.5,-8;goth_village,-10,1.7,10,10,1.5,-10".into()
    });
    let far: f32 = std::env::var("MRPG_PROBE_FAR").ok().and_then(|v| v.parse().ok()).unwrap_or(600.0);
    let t0 = std::time::Instant::now();
    let parts = level_parts();
    println!("меши уровня: {:.1} с", t0.elapsed().as_secs_f32());
    let px = 2.0 * 40f32.to_radians().tan() / H as f32;
    println!("всего мешей уровня {}", parts.len());
    for view in spec.split(';') {
        let t: Vec<&str> = view.split(',').collect();
        let v: Vec<f32> = t[1..].iter().map(|x| x.trim().parse().unwrap()).collect();
        let eye = Eye::new(t[0], &v, far);
        let mut items: Vec<Item> = par_map(parts.iter().collect(), |p| {
            let d = ((eye.at - p.origin).abs() - p.half).max(Vec3::ZERO).length();
            let mesh = match p.lods.iter().take_while(|(e, _)| d >= e / (0.5 * px)).last() {
                Some((_, m)) => m.as_ref()?,
                None => &p.mesh,
            };
            let mut i = item(format!("{:?}", p.mat), mesh, p.origin, false)?;
            i.surface = Some((p.mat, format!("{:?}", mesh.attributes().map(|(a, _)| a.name).collect::<Vec<_>>())));
            eye.sees(&i).then_some(i)
        })
        .into_iter()
        .flatten()
        .collect();
        let chunks = crate::far_terrain::view_chunks(eye.at, eye.dome, true, true);
        let n_chunks = chunks.len();
        items.extend(par_map(chunks, |c| far_item(c).filter(|i| eye.sees(i))).into_iter().flatten());
        let mut frame = Frame::new();
        for (id, i) in items.iter().enumerate() {
            for t in &i.tris {
                if i.far && t.iter().all(|p| crate::far_terrain::sunk(*p, eye.at, eye.dome)) {
                    continue;
                }
                frame.triangle(&eye, t, id as u32, i.far, i.exact);
            }
        }
        let mut pixels = vec![0u32; items.len()];
        frame.owner.iter().filter(|o| **o != u32::MAX).for_each(|o| pixels[*o as usize] += 1);
        let pyr = frame.pyramid();
        println!("== {view}: участков дальней земли {n_chunks}");
        for far in [false, true] {
            let sum = |f: &dyn Fn(usize, &Item) -> bool| {
                let (mut n, mut t) = (0, 0);
                for (k, i) in items.iter().enumerate().filter(|(_, i)| i.far == far) {
                    if f(k, i) {
                        n += 1;
                        t += i.tris.len();
                    }
                }
                format!("{n} / {}", t / 1000)
            };
            println!(
                "  {}: в поле зрения {}, видны {}, проходят отсев Bevy {}, свой {}  (мешей / тыс. треугольников), точек {}, красится на каждую {:.2}",
                if far { "дальняя земля" } else { "уровень" },
                sum(&|_, _| true),
                sum(&|k, _| pixels[k] > 0),
                sum(&|_, i| far || eye.rect(i).is_none_or(|(a, b, z)| z >= farthest_bevy(&pyr, a, b))),
                sum(&|_, i| !culled(&pyr, &eye, i)),
                items.iter().zip(&pixels).filter(|(i, _)| i.far == far).map(|(_, p)| *p as usize).sum::<usize>(),
                frame.shading(|o| items[o as usize].far == far),
            );
        }
        // Порядок отрисовки: как пришёл из уровня, вперемешку (после поворотов камеры Bevy ставит
        // меши на свободные места) и по строкам таблицы.
        let mut variants: Vec<String> = Vec::new();
        let of: Vec<Option<(u32, u32, bool)>> = items
            .iter()
            .map(|i| {
                let (mat, layout) = i.surface.as_ref()?;
                let m = crate::graphics::surface_material(*mat);
                let key = format!("{:?} {layout}", crate::graphics::SurfaceKey::from(&m.extension));
                let v = variants.iter().position(|k| *k == key).unwrap_or_else(|| {
                    variants.push(key);
                    variants.len() - 1
                });
                let top = crate::graphics::photo_layers(*mat).map_or(0, |p| p.0);
                Some((v as u32, *mat as u32, ![0, 1, 4, 5, 10, 11, 13, 14, 41, 42].contains(&top)))
            })
            .collect();
        let mix = |k: u32| k.wrapping_mul(2654435761) >> 7;
        for (name, order) in [("как в уровне", 0), ("вперемешку", 1), ("по материалам", 2)] {
            let w = frame.waves(|o| {
                let (v, row, two) = of[o as usize]?;
                Some((v, match order { 0 => o, 1 => mix(o), _ => (row << 16) | (o & 0xffff) }, row, two))
            });
            println!("  волны, порядок {name}: {} волн, кругов на волну {:.2}, проекций на круг {:.2}, подряд {:.2}", w[0], w[1] as f32 / w[0] as f32, w[2] as f32 / w[1] as f32, w[3] as f32 / w[1] as f32);
        }
        let mut mats: std::collections::BTreeMap<&str, (usize, usize)> = Default::default();
        for i in items.iter().filter(|i| !i.far && !culled(&pyr, &eye, i)) {
            let m = mats.entry(&i.name).or_default();
            *m = (m.0 + 1, m.1 + i.tris.len());
        }
        let mut mats: Vec<_> = mats.into_iter().collect();
        mats.sort_by_key(|(_, (_, t))| std::cmp::Reverse(*t));
        println!("  рисуются: {}", mats.iter().take(14).map(|(m, (n, t))| format!("{m} {n} / {}", t / 1000)).collect::<Vec<_>>().join(", "));
        // Кто красит лишнее: точки, видимые от материала, и сколько раз красится каждая (мелкие
        // треугольники красятся четвёрками), и как материал упрощён на показанных ступенях.
        let mut full: std::collections::BTreeMap<String, [usize; 3]> = Default::default();
        for p in &parts {
            let d = ((eye.at - p.origin).abs() - p.half).max(Vec3::ZERO).length();
            let step = p.lods.iter().take_while(|(e, _)| d >= e / (0.5 * px)).count();
            let shown = if step == 0 { Some(&p.mesh) } else { p.lods[step - 1].1.as_ref() };
            let Some(i) = shown.and_then(|m| item(String::new(), m, p.origin, false)).filter(|i| eye.sees(i) && !culled(&pyr, &eye, i)) else { continue };
            let f = full.entry(format!("{:?}", p.mat)).or_default();
            f[0] += p.mesh.indices().map_or(0, |i| i.len() / 3);
            f[1] += i.tris.len();
            f[2] += if step == 0 && d > 26.0 { i.tris.len() } else { 0 };
        }
        for (m, (n, t)) in mats.iter().take(8) {
            let mine = |o: u32| !items[o as usize].far && items[o as usize].name == *m;
            let points = items.iter().zip(&pixels).filter(|(i, _)| !i.far && i.name == *m).map(|(_, p)| *p as usize).sum::<usize>();
            let f = full.get(*m).copied().unwrap_or_default();
            println!("    {m}: мешей {n}, тыс. треугольников {} (в полной геометрии {}, без ступеней дальше 26 м {}), точек {points}, красится на каждую {:.2}", t / 1000, f[0] / 1000, f[2] / 1000, frame.shading(mine));
        }
        for (k, i) in items.iter().enumerate().filter(|(k, _)| pixels[*k] > 0) {
            assert!(!culled(&pyr, &eye, i), "{} отсеян, а виден {} пикселями", i.name, pixels[k]);
        }
    }
}

/// Обход всех мест карты (`places()`), чтобы мерить скорость везде: у каждого места — точка на
/// высоте глаз, откуда оно видно, и за ним, если можно, весь город (так в кадре больше всего).
/// Печатает список для `MRPG_TOUR`.
#[test]
#[ignore]
fn world_tour() {
    let level = colliders(shared());
    let agora = place_pos("agora").unwrap();
    for p in places::places() {
        let at = p.pos + Vec3::Y * 1.5;
        let to_city = (agora - p.pos).with_y(0.0).normalize_or_zero();
        let mut dirs: Vec<Vec3> = (0..16).map(|k| k as f32 / 16.0 * std::f32::consts::TAU).map(|a| Vec3::new(a.cos(), 0.0, a.sin())).collect();
        dirs.sort_by(|a, b| b.dot(to_city).total_cmp(&a.dot(to_city)));
        let eye = [16.0, 12.0, 9.0, 6.0, 4.0, 2.5].iter().find_map(|d| {
            dirs.iter().find_map(|dir| {
                let q = p.pos - *dir * *d;
                let ground = level.ground_height(q.x, q.z);
                // Место на втором этаже или в подвале: смотрим с его же пола.
                let y = if (ground - p.pos.y).abs() < 3.0 { ground } else { p.pos.y };
                let eye = Vec3::new(q.x, y + 1.7, q.z);
                (!level.point_solid(eye) && !level.samples_hit_solid(eye, at, 80)).then_some(eye)
            })
        });
        let Some(e) = eye else {
            println!("# {}: нет свободной точки рядом", p.id);
            continue;
        };
        println!("{}@14:{:.1},{:.1},{:.1},{:.1},{:.1},{:.1}", p.id, e.x, e.y, e.z, at.x, at.y, at.z);
    }
}

/// Упрощённая дальняя земля стоит на экране там же, где полная сетка: в горах нет ни дыр, ни
/// выросших скал. Сдвиг на точку экрана не в счёт: на гребне и на земле под острым углом за ней уже
/// совсем другая даль, а полоска склона толщиной в точку из-за него пропадает или появляется.
#[test]
fn simplified_far_land_has_no_holes() {
    for (place, v) in [("port_market", [0.0, 1.7, -14.0, 0.0, 1.5, 10.0]), ("agora", [90.0, 70.0, 90.0, 0.0, 0.0, 0.0]), ("phocas_village", [-8.0, 1.7, 8.0, 8.0, 1.5, -8.0])] {
        let eye = Eye::new(place, &v, 600.0);
        // Глубина — настоящая: в поджатом слое дальние горы почти сливаются.
        let real = Eye { dome: f32::MAX, ..Eye::new(place, &v, 600.0) };
        let (at, dome) = (eye.at, eye.dome);
        let draw = |simple: bool| {
            let items: Vec<Item> = par_map(crate::far_terrain::view_chunks(at, dome, simple, true), |c| far_item(c).filter(|i| eye.sees(i))).into_iter().flatten().collect();
            // Землю под старой картой ближе купола неба шейдер отбрасывает по точкам.
            let mut frame = Frame { hides: Some(Box::new(move |p| crate::far_terrain::sunk(p, at, dome - 3.0))), ..Frame::new() };
            for (id, i) in items.iter().enumerate() {
                i.tris.iter().for_each(|t| frame.triangle(&real, t, id as u32, false, false));
            }
            (frame, items)
        };
        let (full, simple) = (draw(false), draw(true));
        // Пятна 3 × 3 точки в `a`, рядом с которыми в `b` ничего на той же дальности нет.
        let lost = |(a, items): &(Frame, Vec<Item>), (b, _): &(Frame, Vec<Item>)| {
            let alone: Vec<bool> = (0..W * H)
                .map(|at| {
                    let (x, y, d) = (at % W, at / W, a.depth[at]);
                    let same = |k: usize| {
                        let e = b.depth[(y + k / 5).saturating_sub(2).min(H - 1) * W + (x + k % 5).saturating_sub(2).min(W - 1)];
                        (d - e).abs() <= 0.2 * d.max(e)
                    };
                    !(0..25).any(same)
                })
                .collect();
            let mut lost: std::collections::BTreeMap<String, usize> = Default::default();
            for y in 1..H - 1 {
                for x in 1..W - 1 {
                    if (0..9).all(|k| alone[(y + k / 3 - 1) * W + x + k % 3 - 1]) {
                        let owner = a.owner[y * W + x] as usize;
                        *lost.entry(items.get(owner).map_or("небо".into(), |i| i.name.clone())).or_default() += 1;
                    }
                }
            }
            lost
        };
        let (gone, extra) = (lost(&full, &simple), lost(&simple, &full));
        assert!(gone.is_empty() && extra.is_empty(), "{place}: пропало {gone:?}, лишнее {extra:?}");
    }
}

/// Насколько упрощённые копии клеток отходят от полной геометрии: доли допуска ступени в обе
/// стороны — «пропало» (точки исходной поверхности до копии) и «лишнее» (точки копии до
/// исходной), по материалам, и сколько в них треугольников. `MRPG_AUDIT_MAT=Terrain` — только этот
/// материал, `MRPG_AUDIT_STEP=1` — все клетки, а не каждая девятая.
#[test]
#[ignore]
fn lod_audit() {
    let step: usize = std::env::var("MRPG_AUDIT_STEP").ok().and_then(|v| v.parse().ok()).unwrap_or(9);
    let only = std::env::var("MRPG_AUDIT_MAT").ok();
    let t0 = std::time::Instant::now();
    let parts: Vec<DecorMesh> = level_parts().into_iter().filter(|p| only.as_ref().is_none_or(|m| *m == format!("{:?}", p.mat))).collect();
    println!("меши уровня: {:.1} с", t0.elapsed().as_secs_f32());
    let count = |m: &Mesh| m.indices().map_or(0, |i| i.len() / 3);
    let mut sums: std::collections::BTreeMap<String, Vec<usize>> = Default::default();
    for p in &parts {
        let full = count(&p.mesh);
        let s = sums.entry(format!("{:?}", p.mat)).or_insert_with(|| vec![0; lod_errors().len() + 2]);
        s[0] += 1;
        // Ступени, которой у клетки нет, соответствует прежняя.
        let mut last = full;
        s[1] += full;
        for (k, e) in lod_errors().iter().enumerate() {
            if let Some((_, m)) = p.lods.iter().find(|l| l.0 == *e) {
                last = m.as_ref().map_or(0, count);
            }
            s[2 + k] += last;
        }
    }
    println!("материал: клеток; тыс. треугольников — полных и по ступеням {:?} м", lod_errors());
    let mut total = vec![0; lod_errors().len() + 2];
    for (k, s) in sums {
        total.iter_mut().zip(&s).for_each(|(t, s)| *t += s);
        println!("{k:22} {:5}  {}", s[0], s[1..].iter().map(|t| format!("{:.1}", *t as f32 / 1000.0)).collect::<Vec<_>>().join(" "));
    }
    println!("всего {total:?}");
    let cells: Vec<DecorMesh> = parts.into_iter().filter(|p| !p.lods.is_empty()).step_by(step).collect();
    let tris = |mesh: &Mesh| item(String::new(), mesh, Vec3::ZERO, false).map_or(Vec::new(), |i| i.tris);
    let rows = par_map(cells, |p| {
        let full = tris(&p.mesh);
        let steps: Vec<(f32, f32, f32, Vec3, Vec3)> = p
            .lods
            .iter()
            .filter_map(|(e, m)| {
                let copy = tris(m.as_ref()?);
                let (lost, at) = farthest(&full, &copy, 160);
                let (extra, at2) = farthest(&copy, &full, 160);
                Some((*e, lost / e, extra / e, at + p.origin, at2 + p.origin))
            })
            .collect();
        (p.mat, steps)
    });
    let mut by_mat: std::collections::BTreeMap<String, Vec<(f32, f32, f32, Vec3, Vec3)>> = Default::default();
    for (mat, steps) in rows {
        for s in steps {
            by_mat.entry(format!("{mat:?} {:.2}", s.0)).or_default().push(s);
        }
    }
    println!("материал и допуск, м: копий; пропало / лишнее — половина, 95 %, худшее (в долях допуска), место худшего");
    for (k, mut v) in by_mat {
        let q = |v: &[(f32, f32, f32, Vec3, Vec3)], f: fn(&(f32, f32, f32, Vec3, Vec3)) -> f32| {
            let mut x: Vec<f32> = v.iter().map(f).collect();
            x.sort_by(f32::total_cmp);
            format!("{:.2} {:.2} {:.2}", x[x.len() / 2], x[(x.len() * 95 / 100).min(x.len() - 1)], x[x.len() - 1])
        };
        let (a, b) = (q(&v, |s| s.1), q(&v, |s| s.2));
        v.sort_by(|a, b| a.1.max(a.2).total_cmp(&b.1.max(b.2)));
        let w = v.last().unwrap();
        println!("{k:22} {:4}  {a}  /  {b}   {:.0}", v.len(), if w.1 > w.2 { w.3 } else { w.4 });
    }
}

/// Что мешает упростить клетки: тысячи треугольников при допусках 8 и 20 см — как сейчас, без
/// запрета двигать края, со свободными нормалями, без того и другого и ещё без сверки ширины
/// предметов. `cargo test --release lod_limits -- --ignored --nocapture`.
#[test]
#[ignore]
fn lod_limits() {
    let how = DetailSplit { cluster: false, ..DetailSplit::from_env() };
    let mut cells: std::collections::BTreeMap<CellKey, MeshBuilder> = Default::default();
    for (_, parts) in par_map(level_pieces(), |((mat, chunk), mb)| split_piece(mat, chunk, mb, how)) {
        for (key, mb) in parts {
            let m = cells.entry(key).or_default();
            m.mark(0);
            m.append(mb);
        }
    }
    let rows = par_map(cells.into_iter().collect(), |((mat, shell, _, _), mb): (CellKey, MeshBuilder)| {
        let islands = (!matches!(mat, Mat::HerbGreen | Mat::HerbSilver | Mat::Terrain)).then(|| mb.islands());
        let dev = if matches!(mat, Mat::Earth | Mat::Terrain) { GROUND_NORMAL_DEV } else { geom::LOD_NORMAL_DEV };
        let mut out = vec![mb.tri_count()];
        for e in [0.08, 0.2] {
            for (dev, border, wide) in [(dev, shell, true), (dev, false, true), (1.0, shell, true), (1.0, false, true), (1.0, false, false)] {
                out.push(mb.simplified(islands.as_ref().filter(|_| wide), mb.indices(), e, e, dev, border).len() / 3);
            }
        }
        (format!("{mat:?}{}", if shell { " крупное" } else { "" }), out)
    });
    let mut sums: std::collections::BTreeMap<String, Vec<usize>> = Default::default();
    for (k, v) in rows {
        let s = sums.entry(k).or_insert_with(|| vec![0; v.len()]);
        s.iter_mut().zip(v).for_each(|(s, v)| *s += v);
    }
    let mut sums: Vec<_> = sums.into_iter().collect();
    sums.sort_by_key(|(_, v)| std::cmp::Reverse(v[6]));
    println!("полных; 0,08 и 0,2 м: сейчас, края свободны, нормали свободны, всё свободно, без сверки ширины");
    for (k, v) in sums.iter().take(24) {
        println!("{k:22} {}", v.iter().map(|t| format!("{:.0}", *t as f32 / 1000.0)).collect::<Vec<_>>().join(" "));
    }
}

/// Самая далёкая от `to` точка поверхности `from`: `n` точек, поровну по площади.
fn farthest(from: &[[Vec3; 3]], to: &[[Vec3; 3]], n: usize) -> (f32, Vec3) {
    let area = |t: &[Vec3; 3]| (t[1] - t[0]).cross(t[2] - t[0]).length() * 0.5;
    let total: f32 = from.iter().map(area).sum();
    let (mut worst, mut sum, mut next) = ((0.0, Vec3::ZERO), 0.0, 0.5);
    for t in from {
        sum += area(t);
        while next / n as f32 * total < sum && next < n as f32 {
            let (mut u, mut v) = ((next * 0.754_877_7).fract(), (next * 0.569_840_3).fract());
            if u + v > 1.0 {
                (u, v) = (1.0 - u, 1.0 - v);
            }
            let p = t[0] + (t[1] - t[0]) * u + (t[2] - t[0]) * v;
            let d = to.iter().map(|q| point_triangle(p, q)).fold(f32::MAX, f32::min);
            if d > worst.0 {
                worst = (d, p);
            }
            next += 1.0;
        }
    }
    worst
}

/// От точки до треугольника.
fn point_triangle(p: Vec3, &[a, b, c]: &[Vec3; 3]) -> f32 {
    let n = (b - a).cross(c - a).normalize_or_zero();
    let q = p - n * (p - a).dot(n);
    if n != Vec3::ZERO && [(a, b), (b, c), (c, a)].iter().all(|&(u, v)| (v - u).cross(q - u).dot(n) >= 0.0) {
        return p.distance(q);
    }
    let edge = |u: Vec3, v: Vec3| p.distance(u + (v - u) * ((p - u).dot(v - u) / (v - u).length_squared().max(1e-12)).clamp(0.0, 1.0));
    edge(a, b).min(edge(b, c)).min(edge(c, a))
}

/// Сколько стоила бы тень города в дальних каскадах отдельной лёгкой сеткой.
#[test]
#[ignore]
fn shadow_tiles_census() {
    use crate::shadow_reach::SunReach;
    use bevy::camera::{CameraProjection, PerspectiveProjection};
    use bevy::camera::primitives::Aabb;
    use bevy::math::{Affine3A, Vec3A};
    let parts = level_parts();
    println!("мешей {}", parts.len());
    let positions = |m: &Mesh| -> (Vec<Vec3>, Vec<u32>) {
        let Some(bevy::mesh::VertexAttributeValues::Float32x3(p)) = m.attribute(Mesh::ATTRIBUTE_POSITION) else { return Default::default() };
        (p.iter().map(|p| Vec3::from(*p)).collect(), m.indices().map(|i| i.iter().map(|i| i as u32).collect()).unwrap_or_default())
    };
    let casts = |m: Mat| !matches!(m, Mat::Water | Mat::Terrain | Mat::Leaves | Mat::Conifer | Mat::HerbGreen | Mat::HerbSilver | Mat::Glass);
    let cell: f32 = std::env::var("MRPG_TILE").ok().and_then(|v| v.parse().ok()).unwrap_or(32.0);
    let mut tiles: std::collections::BTreeMap<(i32, i32), Vec<&DecorMesh>> = Default::default();
    for p in parts.iter().filter(|p| casts(p.mat) && p.cell) {
        tiles.entry(((p.origin.x / cell).floor() as i32, (p.origin.z / cell).floor() as i32)).or_default().push(p);
    }
    let steps: Vec<f32> = std::env::var("MRPG_TILE_STEPS").unwrap_or("0.04,0.12".into()).split(',').map(|e| e.parse().unwrap()).collect();
    println!("плиток {}", tiles.len());
    let mut made: Vec<Vec<(Vec3, Vec3, usize)>> = Vec::new();
    for &e in &steps {
        let t0 = std::time::Instant::now();
        let list: Vec<Vec<&DecorMesh>> = tiles.values().cloned().collect();
        let out: Vec<(Vec3, Vec3, usize, usize, usize, usize)> = par_map(list, |parts: Vec<&DecorMesh>| {
            let (mut pos, mut idx): (Vec<[f32; 3]>, Vec<u32>) = Default::default();
            let mut at: HashMap<[u32; 3], u32> = HashMap::new();
            let mut full = 0;
            for p in &parts {
                full += p.mesh.indices().map_or(0, |i| i.len() / 3);
                let src = match p.lods.iter().take_while(|(l, _)| *l <= 0.5 * e).last() { Some((_, m)) => m.as_ref(), None => Some(&p.mesh) };
                let Some(src) = src else { continue };
                let (sp, si) = positions(src);
                let map: Vec<u32> = sp.iter().map(|q| { let q = (*q + p.origin).to_array(); *at.entry(q.map(|x| ((x * 1000.0).round() as i32) as u32)).or_insert_with(|| { pos.push(q); pos.len() as u32 - 1 }) }).collect();
                idx.extend(si.chunks_exact(3).map(|t| [map[t[0] as usize], map[t[1] as usize], map[t[2] as usize]]).filter(|t| t[0] != t[1] && t[1] != t[2] && t[0] != t[2]).flatten());
            }
            let used = parts.iter().any(|p| p.lods.iter().any(|(l, _)| *l <= 0.5 * e));
            let left = if used { e - 0.02 } else { e };
            let options = meshopt::SimplifyOptions::ErrorAbsolute | meshopt::SimplifyOptions::Prune;
            let out = meshopt::simplify_decoder(&idx, &pos, 0, left, options, None);
            let (mut lo, mut hi) = (Vec3::INFINITY, Vec3::NEG_INFINITY);
            out.iter().for_each(|&v| { let q = Vec3::from(pos[v as usize]); lo = lo.min(q); hi = hi.max(q); });
            (lo, hi, out.len() / 3, full, idx.len() / 3, pos.len())
        });
        println!("допуск {e} м: треугольников {} из {} (взято {}), {:.1} с на всех ядрах", out.iter().map(|o| o.2).sum::<usize>(), out.iter().map(|o| o.3).sum::<usize>(), out.iter().map(|o| o.4).sum::<usize>(), t0.elapsed().as_secs_f32());
        made.push(out.into_iter().filter(|o| o.2 > 0).map(|o| (o.0, o.1, o.2)).collect());
    }
    let sun = crate::world_clock::sun_dir(14.0 * 3600.0);
    println!("солнце {sun:.2}");
    let to = Vec3A::from(-sun.normalize());
    let bounds = [(6.0, 0.01), (17.9, 0.03), (53.5, 0.089), (160.0, 0.265)];
    for view in ["agora,-16,12,16,0,0,0", "agora,-8,1.7,6,10,1.5,-6", "agora,90,70,90,0,0,0", "port_market,0,1.7,-14,0,1.5,10", "garrison,-8,1.7,8,8,1.5,-8"] {
        let t: Vec<&str> = view.split(',').collect();
        let v: Vec<f32> = t[1..].iter().map(|x| x.trim().parse().unwrap()).collect();
        let p = super::place_pos(t[0]).unwrap();
        let tf = Transform::from_translation(p + Vec3::new(v[0], v[1], v[2])).looking_at(p + Vec3::new(v[3], v[4], v[5]), Vec3::Y);
        let camera = GlobalTransform::from(tf);
        let projection = PerspectiveProjection { fov: 80f32.to_radians(), aspect_ratio: 16.0 / 9.0, near: 0.1, far: 600.0, ..default() };
        let frustum = projection.compute_frustum(&camera);
        let px = 2.0 * 40f32.to_radians().tan() / 1080.0;
        let mut near = 0.0;
        let mut line = format!("{view}:");
        for (i, (far, texel)) in bounds.into_iter().enumerate() {
            let reach = SunReach::new(&frustum, &camera, (near, far), to, 0.3 + 8.0 * texel);
            near = far * 0.8;
            let (mut n, mut tri, mut rest, mut rest_n) = (0, 0, 0, 0);
            for p in &parts {
                if matches!(p.mat, Mat::Water) { continue; }
                let aabb = Aabb { center: Vec3A::ZERO, half_extents: p.half.into() };
                if reach.misses(&aabb, &Affine3A::from_translation(p.origin)) { continue; }
                let d = ((tf.translation - p.origin).abs() - p.half).max(Vec3::ZERO).length();
                let m = match p.lods.iter().take_while(|(e, _)| d >= e / (0.5 * px)).last() { Some((_, m)) => m.as_ref(), None => Some(&p.mesh) };
                let Some(m) = m else { continue };
                let k = m.indices().map_or(0, |i| i.len() / 3);
                if casts(p.mat) && p.cell { n += 1; tri += k; } else { rest_n += 1; rest += k; }
            }
            line += &format!("  к{i} сейчас {n}/{} (прочее {rest_n}/{})", tri / 1000, rest / 1000);
            for (e, tiles) in steps.iter().zip(&made) {
                if 2.0 * e > texel * 1.2 { continue; }
                let (mut n, mut tri) = (0, 0);
                for (lo, hi, k) in tiles {
                    let aabb = Aabb::from_min_max(*lo, *hi);
                    if reach.misses(&aabb, &Affine3A::IDENTITY) { continue; }
                    n += 1; tri += k;
                }
                line += &format!(" → {e}: {n}/{}", tri / 1000);
            }
        }
        println!("{line}");
    }
}

/// Сколько в тенях солнца мешей города, закрытых крышами (`cover`), и сколько треугольников без них
/// остаётся у каждого каскада. `cargo test --release hidden_census -- --ignored --nocapture`.
#[test]
#[ignore]
fn hidden_census() {
    use crate::shadow_reach::SunReach;
    use bevy::camera::primitives::Aabb;
    use bevy::camera::{CameraProjection, PerspectiveProjection};
    use bevy::math::{Affine3A, Vec3A};
    let t0 = std::time::Instant::now();
    let parts = level_parts();
    println!("мешей {}, {:.1} с", parts.len(), t0.elapsed().as_secs_f32());
    let cover = super::cover::Cover::new(&parts);
    println!("закрывают тыс. треугольников {}, рамок {}, {:.1} с", cover.size().0 / 1000, cover.size().1, t0.elapsed().as_secs_f32());
    let count = |m: &Mesh| m.indices().map_or(0, |i| i.len() / 3);
    let px = 2.0 * 40f32.to_radians().tan() / 1080.0;
    let shown = |p: &DecorMesh, eye: Vec3| -> usize {
        let d = ((eye - p.origin).abs() - p.half).max(Vec3::ZERO).length();
        match p.lods.iter().take_while(|(e, _)| d >= e / (0.5 * px)).last() {
            Some((_, m)) => m.as_ref().map_or(0, count),
            None => count(&p.mesh),
        }
    };
    let spec = std::env::var("MRPG_PROBE_VIEWS").unwrap_or_else(|_| "agora,-16,12,16,0,0,0;agora,-8,1.7,6,10,1.5,-6;agora,90,70,90,0,0,0;port_market,0,1.7,-14,0,1.5,10;garrison,-8,1.7,8,8,1.5,-8".into());
    let views: Vec<(&str, Vec<f32>)> = spec.split(';').map(|v| v.split_once(',').map(|(p, n)| (p, n.split(',').map(|x| x.trim().parse().unwrap()).collect())).unwrap()).collect();
    for h in [9.0, 14.0] {
        let sun = crate::world_clock::sun_dir(h * 3600.0);
        let t = std::time::Instant::now();
        let hidden = cover.hidden(sun);
        println!("солнце в {h} ч: закрыто мешей {} ({:.2} с на одном ядре)", hidden.iter().filter(|h| **h).count(), t.elapsed().as_secs_f32());
        for (place, v) in &views {
            let p = place_pos(place).unwrap();
            let tf = Transform::from_translation(p + Vec3::new(v[0], v[1], v[2])).looking_at(p + Vec3::new(v[3], v[4], v[5]), Vec3::Y);
            let camera = GlobalTransform::from(tf);
            let projection = PerspectiveProjection { fov: 80f32.to_radians(), aspect_ratio: 16.0 / 9.0, near: 0.1, far: 600.0, ..default() };
            let frustum = projection.compute_frustum(&camera);
            let (mut near, mut line) = (0.0, format!("  {place} {v:?}:"));
            let light = Transform::default().looking_to(-sun, Vec3::Y).rotation.inverse();
            for (i, (far, texel)) in [(6.0f32, 0.01f32), (17.9, 0.03), (53.5, 0.089), (160.0, 0.265)].into_iter().enumerate() {
                let reach = SunReach::new(&frustum, &camera, (near, far), Vec3A::from(-sun), 0.3 + 8.0 * texel);
                // Коробка каскада: круг, в который вписан его кусок кадра (как у Bevy).
                let h = 40f32.to_radians().tan();
                let corner = |d: f32, x: f32, y: f32| tf.transform_point(Vec3::new(x * d * h * 16.0 / 9.0, y * d * h, -d));
                let ends: Vec<Vec3> = [near, far].iter().flat_map(|d| [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)].map(|(x, y)| light * corner(*d, x, y))).collect();
                let (lo, hi) = ends.iter().fold((Vec3::MAX, Vec3::MIN), |(a, b), p| (a.min(*p), b.max(*p)));
                let (mid, half) = ((lo + hi).truncate() * 0.5, ends[0].distance(ends[6]).max(ends[4].distance(ends[6])) * 0.5);
                near = far * 0.8;
                let mut sum = [0usize; 2];
                // Не закрытые — по ступеням: исходный меш, 2 см, 8 см и грубее.
                let mut steps = [0usize; 4];
                let mut finer = 0;
                for (k, p) in parts.iter().enumerate().filter(|(_, p)| p.cell && !matches!(p.mat, Mat::Water | Mat::Terrain)) {
                    let aabb = Aabb { center: Vec3A::ZERO, half_extents: p.half.into() };
                    let (c, m) = (light * p.origin, Mat3::from_quat(light));
                    let r = m.x_axis.abs() * p.half.x + m.y_axis.abs() * p.half.y + m.z_axis.abs() * p.half.z;
                    if (c.truncate() - mid).abs().cmpgt(r.truncate() + half).any() || c.z + r.z < lo.z {
                        continue;
                    }
                    if !reach.misses(&aabb, &Affine3A::from_translation(p.origin)) {
                        let c = shown(p, tf.translation);
                        sum[0] += c;
                        if !hidden[k] {
                            sum[1] += c;
                            let d = ((tf.translation - p.origin).abs() - p.half).max(Vec3::ZERO).length();
                            steps[[25.7, 103.0, 257.0].iter().filter(|e| d >= **e).count()] += c;
                            // Каскаду хватает копии с погрешностью в четверть его точки.
                            finer += p.lods.iter().take_while(|(e, _)| *e <= 0.25 * texel).last().map_or(count(&p.mesh), |l| l.1.as_ref().map_or(0, count)).min(c);
                        }
                    }
                }
                line += &format!("  к{i} {} → {} {:?}, по точке каскада {}", sum[0] / 1000, sum[1] / 1000, steps.map(|s| s / 1000), finer / 1000);
            }
            println!("{line} тыс. треугольников");
        }
    }
}

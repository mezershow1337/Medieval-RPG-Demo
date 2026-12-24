//! Что видно из точек замера, без видеокарты: сколько мешей и треугольников уровня и дальней
//! земли в поле зрения, сколько из них на деле видны хоть одним пикселем и сколько проходит
//! отсев закрытого — такой, как у Bevy, и свой (`bevy_shaders`), и не пропадает ли в нём видимое.
//!
//! `cargo test --release view_census -- --ignored --nocapture`; точки — `MRPG_PROBE_VIEWS`
//! (`место,dx,dy,dz,tx,ty,tz;…`, как в `MRPG_TOUR`), дальность — `MRPG_PROBE_FAR`.

use super::*;

const W: usize = 1280;
const H: usize = 720;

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
}

fn item(name: String, mesh: &Mesh, origin: Vec3, far: bool) -> Option<Item> {
    let Some(bevy::mesh::VertexAttributeValues::Float32x3(pos)) = mesh.attribute(Mesh::ATTRIBUTE_POSITION) else { return None };
    let pos: Vec<Vec3> = pos.iter().map(|p| Vec3::from(*p) + origin).collect();
    let idx: Vec<usize> = mesh.indices()?.iter().collect();
    let (lo, hi) = pos.iter().fold((Vec3::MAX, Vec3::MIN), |(a, b), p| (a.min(*p), b.max(*p)));
    Some(Item { name, tris: idx.chunks_exact(3).map(|t| [pos[t[0]], pos[t[1]], pos[t[2]]]).collect(), lo, hi, far, exact: false })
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
}

impl Frame {
    fn new() -> Self {
        Frame { depth: vec![0.0; W * H], owner: vec![u32::MAX; W * H], tri: vec![0; W * H], drawn: 0, hides: None, jitter: Vec2::ZERO }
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

/// Закрыт ли меш уровня: вся рамка дальше нарисованного (`mrpg_hidden` в bevy_shaders.rs).
fn hidden(pyr: &[(usize, usize, Vec<f32>)], (a, b, z): (Vec2, Vec2, f32), n: usize) -> bool {
    let (l, p, q) = cells(pyr, a, b, n);
    let (w, _, m) = &pyr[l];
    (p[1]..=q[1]).all(|y| (p[0]..=q[0]).all(|x| z < m[y * w + x]))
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
    eye.rect(i).is_some_and(|r| if i.far { far_hidden(pyr, eye, i, r, n) } else { hidden(pyr, r, n) })
}

/// Все меши уровня, как их строит `spawn_level`.
fn level_parts() -> Vec<DecorMesh> {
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
    build_decor_meshes(decor, DetailSplit { cell: Some(16.0), shell: true, no_cpu_culling: false, lod: true })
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
            let i = item(format!("{:?}", p.mat), mesh, p.origin, false)?;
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
        let mut mats: std::collections::BTreeMap<&str, (usize, usize)> = Default::default();
        for i in items.iter().filter(|i| !i.far && !culled(&pyr, &eye, i)) {
            let m = mats.entry(&i.name).or_default();
            *m = (m.0 + 1, m.1 + i.tris.len());
        }
        let mut mats: Vec<_> = mats.into_iter().collect();
        mats.sort_by_key(|(_, (_, t))| std::cmp::Reverse(*t));
        println!("  рисуются: {}", mats.iter().take(14).map(|(m, (n, t))| format!("{m} {n} / {}", t / 1000)).collect::<Vec<_>>().join(", "));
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
    let mut sums: std::collections::BTreeMap<String, [usize; 6]> = Default::default();
    for p in &parts {
        let full = count(&p.mesh);
        let s = sums.entry(format!("{:?}", p.mat)).or_default();
        s[0] += 1;
        // Ступени, которой у клетки нет, соответствует прежняя.
        let mut last = full;
        s[1] += full;
        for (k, e) in LOD_ERRORS.iter().enumerate() {
            if let Some((_, m)) = p.lods.iter().find(|l| l.0 == *e) {
                last = m.as_ref().map_or(0, count);
            }
            s[2 + k] += last;
        }
    }
    println!("материал: клеток; тыс. треугольников — полных и по ступеням {LOD_ERRORS:?} м");
    for (k, [n, t @ ..]) in sums {
        println!("{k:22} {n:5}  {}", t.map(|t| format!("{:.1}", t as f32 / 1000.0)).join(" "));
    }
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

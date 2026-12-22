//! Шум для шейдера поверхностей: готовая картинка вместо счёта на видеокарте.
//!
//! Пятна выцветания, мох, потёки, осыпь, лишайник, рвань на краю дорог — всё это `fbm` в
//! surface.wesl: четыре октавы шума по решётке случайных чисел. Точка земли брала его до сорока
//! раз, а одно значение — около трёхсот команд видеокарты: на RX 580 счёт шума занимал большую
//! часть основного прохода. Здесь те же числа посчитаны заранее, и шейдер берёт их одним
//! чтением текстуры.
//!
//! Формула — та же, что в шейдере ([`fbm`]), и вокруг начала координат (±60 клеток шума)
//! картинка хранит ровно её: крупные пятна города остаются на своих местах. Дальше картинка
//! повторяется, а у края плитки рисунок плавно переходит в противоположный край ([`tiled`]),
//! поэтому шва нет. Плитка — 128 клеток: пятна в десять метров повторяются через километр с
//! лишним, мелкий шум с клеткой в треть метра — через сорок метров.
//!
//! У картинки есть мипы: вдали, где рисунок шума мельче точки экрана, шейдер берёт его
//! среднее, а раньше там рябило.

use bevy::asset::RenderAssetUsages;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};

/// Клеток шума на плитку (`NOISE_CELLS` в surface.wesl).
pub const CELLS: usize = 128;
/// Текселей на клетку (`NOISE_TEXELS` в surface.wesl): у самой мелкой октавы — почти четыре.
pub const TEXELS: usize = 32;
const SIZE: usize = CELLS * TEXELS;
/// Полоса у края плитки (в клетках), где рисунок переходит в противоположный край.
const BAND: usize = 4;
/// Среднее шума: октавы 0,5 + 0,25 + 0,125 + 0,0625 от случайных чисел 0..1.
const MEAN: f32 = 0.46875;
const OCTAVES: usize = 4;

fn fract(x: f32) -> f32 {
    x - x.floor()
}

/// Случайное число узла решётки — `hash21` из surface.wesl.
fn hash21(x: f32, y: f32) -> f32 {
    let (a, b) = (fract(x * 123.34), fract(y * 456.21));
    let d = a * (a + 45.32) + b * (b + 45.32);
    fract((a + d) * (b + d))
}

/// Координата в решётке октавы: номер клетки и место внутри неё (сглаженное, как в `vnoise`).
fn cell(q: f32) -> (i32, f32) {
    let i = q.floor();
    let f = q - i;
    (i as i32, f * f * (3.0 - 2.0 * f))
}

/// Те же координаты для всех октав: `q = q * 2.03 + (1.7, 9.2)` на каждой следующей.
fn octaves(p: f32, shift: f32) -> [(i32, f32); OCTAVES] {
    let mut q = p;
    std::array::from_fn(|_| {
        let c = cell(q);
        q = q * 2.03 + shift;
        c
    })
}

/// `fbm` из surface.wesl в одной точке. Картинка считается строками ([`Rows`]), это — для проверок.
#[cfg(test)]
fn fbm(x: f32, y: f32) -> f32 {
    let (cx, cy) = (octaves(x, 1.7), octaves(y, 9.2));
    let (mut v, mut a) = (0.0, 0.5);
    for ((ix, u), (iy, w)) in cx.into_iter().zip(cy) {
        let h = |dx: i32, dy: i32| hash21((ix + dx) as f32, (iy + dy) as f32);
        let top = h(0, 0) + (h(1, 0) - h(0, 0)) * u;
        let bottom = h(0, 1) + (h(1, 1) - h(0, 1)) * u;
        v += a * (top + (bottom - top) * w);
        a *= 0.5;
    }
    v
}

/// Столбцы плитки с полосой по краям: x = −64 − [`BAND`] … 64 + [`BAND`] клеток.
const WIDE: usize = SIZE + 2 * BAND * TEXELS;

/// Середина текселя `i` от края с полосой, в клетках.
fn center(i: usize) -> f32 {
    (i as f32 + 0.5) / TEXELS as f32 - (CELLS / 2 + BAND) as f32
}

/// Счёт шума строками: клетки по x у всех строк одни и те же, а случайные числа узлов меняются
/// только с номером клетки по y.
struct Rows {
    columns: Vec<[(i32, f32); OCTAVES]>,
}

/// Случайные числа узлов на двух соседних линиях решётки каждой октавы.
#[derive(Default)]
struct Lattice {
    y: [Option<i32>; OCTAVES],
    lines: [[Vec<f32>; 2]; OCTAVES],
}

impl Rows {
    fn new() -> Self {
        Rows { columns: (0..WIDE).map(|i| octaves(center(i), 1.7)).collect() }
    }

    /// Строка шума на высоте `y` (в клетках) по всем столбцам с полосой.
    fn row(&self, y: f32, lattice: &mut Lattice, out: &mut [f32]) {
        out.fill(0.0);
        let (first, last) = (self.columns[0], self.columns[WIDE - 1]);
        let mut a = 0.5;
        for (o, (iy, w)) in octaves(y, 9.2).into_iter().enumerate() {
            let x0 = first[o].0;
            if lattice.y[o] != Some(iy) {
                lattice.y[o] = Some(iy);
                for (dy, line) in lattice.lines[o].iter_mut().enumerate() {
                    line.clear();
                    line.extend((x0..=last[o].0 + 1).map(|ix| hash21(ix as f32, (iy + dy as i32) as f32)));
                }
            }
            let [top, bottom] = &lattice.lines[o];
            for (v, column) in out.iter_mut().zip(&self.columns) {
                let (ix, u) = column[o];
                let k = (ix - x0) as usize;
                let t = top[k] + (top[k + 1] - top[k]) * u;
                let b = bottom[k] + (bottom[k + 1] - bottom[k]) * u;
                *v += a * (t + (b - t) * w);
            }
            a *= 0.5;
        }
    }
}

/// Доли рисунка плитки и противоположного края на расстоянии `d` клеток от шва. Сумма
/// квадратов — единица: у смеси двух независимых шумов тот же размах, что у каждого.
fn seam(d: f32) -> (f32, f32) {
    let t = (d / BAND as f32).clamp(0.0, 1.0);
    let a = std::f32::consts::FRAC_PI_4 * (1.0 + t * t * (3.0 - 2.0 * t));
    (a.sin(), a.cos())
}

/// Смесь у шва; пределы — как у самого шума (по ним шейдер отсекает маски, `FBM_MAX`).
fn blend(own: f32, other: f32, (a, b): (f32, f32)) -> f32 {
    (MEAN + (own - MEAN) * a + (other - MEAN) * b).clamp(0.0, 2.0 * MEAN)
}

/// Номер текселя на противоположном краю и расстояние до шва — если тексель в полосе.
fn across(i: usize) -> Option<(usize, f32)> {
    let edge = |k: usize| (k as f32 + 0.5) / TEXELS as f32;
    let band = BAND * TEXELS;
    if i < band {
        Some((i + SIZE, edge(i)))
    } else if i >= SIZE - band {
        Some((i.wrapping_sub(SIZE), edge(SIZE - 1 - i)))
    } else {
        None
    }
}

/// Строки плитки `from..from + n` (0 — y = −64 клетки): та же формула, но края сходятся.
fn tiled(rows: &Rows, from: usize, out: &mut [f32]) {
    let band = BAND * TEXELS;
    let mut lattices = [Lattice::default(), Lattice::default()];
    let mut wide = [vec![0.0; WIDE], vec![0.0; WIDE]];
    // Номер строки или столбца плитки → номер с полосой (у противоположного края — за плиткой).
    let at = |i: usize| i.wrapping_add(band);
    for (j, line) in out.chunks_exact_mut(SIZE).enumerate() {
        let y = from + j;
        let other = across(y);
        rows.row(center(at(y)), &mut lattices[0], &mut wide[0]);
        if let Some((y2, d)) = other {
            rows.row(center(at(y2)), &mut lattices[1], &mut wide[1]);
            let k = seam(d);
            let [own, far] = &mut wide;
            for (v, w) in own.iter_mut().zip(far.iter()) {
                *v = blend(*v, *w, k);
            }
        }
        let own = &wide[0];
        for (i, v) in line.iter_mut().enumerate() {
            *v = match across(i) {
                Some((i2, d)) => blend(own[at(i)], own[at(i2)], seam(d)),
                None => own[at(i)],
            };
        }
    }
}

/// Следующий мип: среднее по 2×2.
fn halve(src: &[f32], size: usize, pool: &bevy::tasks::TaskPool) -> Vec<f32> {
    let half = size / 2;
    let mut out = vec![0.0; half * half];
    let rows = (half / 32).max(1);
    pool.scope(|s| {
        for (c, part) in out.chunks_mut(half * rows).enumerate() {
            s.spawn(async move {
                for (j, line) in part.chunks_exact_mut(half).enumerate() {
                    let y = (c * rows + j) * 2;
                    let (a, b) = (&src[y * size..][..size], &src[(y + 1) * size..][..size]);
                    for (i, v) in line.iter_mut().enumerate() {
                        *v = 0.25 * (a[2 * i] + a[2 * i + 1] + b[2 * i] + b[2 * i + 1]);
                    }
                }
            });
        }
    });
    out
}

/// Число 0..1 в формат половинной точности с округлением.
fn half_float(v: f32) -> u16 {
    // Мельче 2⁻¹⁴ — ноль; порядок меняется с 127 на 15, лишние 13 бит мантиссы округляются.
    let bits = v.to_bits();
    if bits < 113 << 23 { 0 } else { ((bits - (112 << 23) + 0x1000) >> 13) as u16 }
}

/// Плитка шума целиком; тексель (0, 0) — точка (0, 0).
fn tile(pool: &bevy::tasks::TaskPool) -> Vec<f32> {
    let rows = Rows::new();
    let mut data = vec![0.0; SIZE * SIZE];
    // Полосами по две клетки: соседние строки берут одни и те же узлы решётки.
    let chunk = 2 * TEXELS;
    pool.scope(|s| {
        for (c, part) in data.chunks_mut(SIZE * chunk).enumerate() {
            let rows = &rows;
            // Плитка считается от −64 клеток, а картинка начинается с нуля.
            s.spawn(async move { tiled(rows, (c * chunk + SIZE / 2) % SIZE, part) });
        }
    });
    for line in data.chunks_exact_mut(SIZE) {
        line.rotate_left(SIZE / 2);
    }
    data
}

/// Картинка шума со всеми мипами (R16Float).
pub fn noise_image() -> Image {
    let started = std::time::Instant::now();
    let pool = crate::tex_compress::pool();
    let mut level = tile(pool);
    let mut size = SIZE;
    let mut bytes = Vec::with_capacity(SIZE * SIZE * 2 * 4 / 3 + 8);
    let mut levels = 0;
    loop {
        bytes.extend(level.iter().flat_map(|v| half_float(*v).to_le_bytes()));
        levels += 1;
        if size == 1 {
            break;
        }
        level = halve(&level, size, pool);
        size /= 2;
    }
    let mut image = Image::new_uninit(Extent3d { width: SIZE as u32, height: SIZE as u32, depth_or_array_layers: 1 }, TextureDimension::D2, TextureFormat::R16Float, RenderAssetUsages::RENDER_WORLD);
    image.data = Some(bytes);
    image.texture_descriptor.mip_level_count = levels;
    image.texture_descriptor.label = Some("surface noise");
    info!("Шум поверхностей: {SIZE}×{SIZE} за {:.2} с", started.elapsed().as_secs_f32());
    image
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(data: &[f32], x: f32, y: f32) -> f32 {
        let at = |p: f32| {
            let t = p * TEXELS as f32 - 0.5;
            (t.floor() as i32, t - t.floor())
        };
        let ((ix, fx), (iy, fy)) = (at(x), at(y));
        let get = |i: i32, j: i32| data[j.rem_euclid(SIZE as i32) as usize * SIZE + i.rem_euclid(SIZE as i32) as usize];
        let top = get(ix, iy) + (get(ix + 1, iy) - get(ix, iy)) * fx;
        let bottom = get(ix, iy + 1) + (get(ix + 1, iy + 1) - get(ix, iy + 1)) * fx;
        top + (bottom - top) * fy
    }

    /// Вокруг начала координат картинка — та же формула, что в шейдере; у краёв плитки нет шва,
    /// а размах и среднее шума те же, что в середине.
    #[test]
    fn tile_is_the_shader_noise() {
        let pool = bevy::tasks::TaskPoolBuilder::new().num_threads(4).build();
        let data = tile(&pool);
        let inside = (CELLS / 2 - BAND) as f32 - 0.1;
        let (mut worst, mut sum) = (0.0f32, 0.0f64);
        let n = 20_000;
        for k in 0..n {
            let (x, y) = (hash21(k as f32, 1.0) * 2.0 - 1.0, hash21(k as f32, 2.0) * 2.0 - 1.0);
            let (x, y) = (x * inside, y * inside);
            let d = (sample(&data, x, y) - fbm(x, y)).abs();
            worst = worst.max(d);
            sum += d as f64;
        }
        assert!(worst < 0.03, "наибольшая разница с формулой {worst}");
        assert!(sum / (n as f64) < 0.002, "средняя разница с формулой {}", sum / n as f64);

        // Соседние тексели нигде (и через край плитки) не отличаются больше, чем в середине.
        let step = |range: std::ops::Range<usize>, across: bool| {
            let mut most = 0.0f32;
            for j in range {
                for i in 0..SIZE {
                    let (a, b) = if across { (i * SIZE + j, i * SIZE + (j + 1) % SIZE) } else { (j * SIZE + i, (j + 1) % SIZE * SIZE + i) };
                    most = most.max((data[a] - data[b]).abs());
                }
            }
            most
        };
        for across in [false, true] {
            let inner = step(0..SIZE / 4, across);
            let edge = step(SIZE / 2 - BAND * TEXELS..SIZE / 2 + BAND * TEXELS, across);
            assert!(edge < inner * 1.5, "у шва соседние тексели отличаются на {edge}, в середине на {inner}");
        }

        let stats = |rows: std::ops::Range<usize>| {
            let part = &data[rows.start * SIZE..rows.end * SIZE];
            let mean = part.iter().map(|v| *v as f64).sum::<f64>() / part.len() as f64;
            let var = part.iter().map(|v| (*v as f64 - mean).powi(2)).sum::<f64>() / part.len() as f64;
            (mean, var.sqrt())
        };
        let (m0, s0) = stats(0..SIZE / 4);
        let (m1, s1) = stats(SIZE / 2 - BAND * TEXELS..SIZE / 2 + BAND * TEXELS);
        assert!((m0 - MEAN as f64).abs() < 0.01 && (m1 - MEAN as f64).abs() < 0.01, "средние {m0} и {m1}");
        assert!((s1 / s0 - 1.0).abs() < 0.12, "размах {s0} в середине и {s1} у шва");
        assert!(data.iter().all(|v| (0.0..=2.0 * MEAN).contains(v)));
    }

    #[test]
    fn half_floats_round() {
        for (v, bits) in [(0.0, 0), (1.0, 0x3c00), (0.5, 0x3800), (0.25, 0x3400), (0.46875, 0x3780), (0.99999, 0x3c00), (1e-6, 0)] {
            assert_eq!(half_float(v), bits, "{v}");
        }
        for k in 1..=1000 {
            let v = k as f32 / 1000.0;
            let h = half_float(v) as u32;
            let back = f32::from_bits(((h & 0x7fff) << 13) + (112 << 23));
            assert!((back - v).abs() <= v / 2048.0, "{v} → {back}");
        }
    }

    /// Шейдер читает картинку теми же числами, какими она записана, а его запасная формула —
    /// та же, что здесь.
    #[test]
    fn shader_agrees() {
        let src = include_str!("shaders/surface.wesl");
        assert!(src.contains(&format!("const NOISE_CELLS: f32 = {CELLS}.0;")));
        assert!(src.contains(&format!("const NOISE_TEXELS: f32 = {TEXELS}.0;")));
        for line in ["var q = fract(p * vec2<f32>(123.34, 456.21));", "q += dot(q, q + 45.32);", "return fract(q.x * q.y);", "q = q * 2.03 + vec2<f32>(1.7, 9.2);", "let u = f * f * (3.0 - 2.0 * f);"] {
            assert!(src.contains(line), "{line}");
        }
    }
}

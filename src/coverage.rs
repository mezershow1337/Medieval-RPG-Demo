//! Закрывает ли упрощённая копия на экране то же, что исходная сетка.
//!
//! Упрощение (meshoptimizer) держит в допуске расстояние от копии до исходной поверхности. Для
//! узких лент (пряди волос и бород) и пальцев это не то, что видно на экране. Прядь уже допуска
//! схлопывается в линию и пропадает, хотя вместе пряди закрывают полголовы. И наоборот: пока пряди
//! закрывают вместе столько же, издали не видно, что край каждой сдвинулся на полпикселя.
//!
//! Поэтому такие копии сверяются так, как их видит камера: деталь с нескольких сторон рисуется
//! силуэтом с точкой экрана `px` метров, и в каждой точке сравнивается, какая её доля закрыта.

use bevy::prelude::*;

/// Выборок на сторону точки экрана: доля закрытого считается по 4 × 4 выборкам.
const SAMPLES: usize = 4;
/// Если деталь мельче, выборки гуще: не меньше стольких поперёк неё (но не больше [`MOST_SAMPLES`]
/// на сторону точки) — перстень издали занимает долю точки, и важна именно эта доля.
const ACROSS: f32 = 32.0;
const MOST_SAMPLES: usize = 64;
/// Больше стольких точек поперёк детали не бывает: у скалы в десять метров точка крупнее.
const MOST_POINTS: f32 = 256.0;
/// Откуда смотрим: поворот вокруг вертикали (градусы) и наклон взгляда (тангенс, минус — вниз). По
/// полукругу через 30° — силуэт с обратной стороны тот же — чуть снизу и чуть сверху, и ещё две
/// стороны круто сверху, как с крыши.
const LOOKS: [(f32, f32); 8] = [(0.0, 0.15), (30.0, -0.35), (60.0, 0.15), (90.0, -0.35), (120.0, 0.15), (150.0, -0.35), (45.0, -2.0), (135.0, -2.0)];

/// Куда смотрим со стороны `look`.
fn direction((turn, tilt): (f32, f32)) -> Vec3 {
    let turn = turn.to_radians();
    Vec3::new(turn.sin(), tilt, turn.cos()).normalize()
}

/// Исходная деталь, какой её видят с нескольких сторон ([`LOOKS`]).
pub struct Silhouettes {
    pos: Vec<Vec3>,
    /// Середина детали, м.
    center: Vec3,
    /// Точка экрана, м.
    px: f32,
    /// Выборок на сторону точки.
    samples: usize,
    /// Точек на сторону снимка: деталь входит целиком с любой стороны.
    size: usize,
    /// Сколько выборок закрыто в каждой точке, по сторонам.
    full: Vec<Vec<u16>>,
}

/// Насколько копия похожа на исходную деталь ([`Silhouettes::compare`]).
#[derive(Clone, Copy, Debug)]
pub struct Likeness {
    /// Во сколько раз копия закрывает больше исходной.
    pub cover: f32,
    /// Среднеквадратичная разница закрытой доли в точках, где видна хоть одна из них.
    pub spread: f32,
}

impl Silhouettes {
    /// Деталь из треугольников `idx` с вершинами `pos` на экране с точкой `px` м.
    pub fn new(pos: &[[f32; 3]], idx: &[u32], px: f32) -> Self {
        let pos: Vec<Vec3> = pos.iter().map(|p| Vec3::from(*p)).collect();
        let (lo, hi) = idx.iter().fold((Vec3::MAX, Vec3::MIN), |(lo, hi), &v| (lo.min(pos[v as usize]), hi.max(pos[v as usize])));
        let (lo, hi) = if idx.is_empty() { (Vec3::ZERO, Vec3::ZERO) } else { (lo, hi) };
        let px = px.max(lo.distance(hi) / MOST_POINTS);
        let long = lo.distance(hi) / px;
        let samples = ((ACROSS / long.max(1e-3)).ceil() as usize).clamp(SAMPLES, MOST_SAMPLES);
        // Точка запаса с каждого края.
        let mut out = Silhouettes { pos, center: (lo + hi) * 0.5, px, samples, size: long.ceil() as usize + 2, full: Vec::new() };
        out.full = LOOKS.iter().map(|look| out.draw(idx, direction(*look))).collect();
        out
    }

    /// Похожа ли на деталь её копия из треугольников `idx` (номера тех же вершин).
    pub fn compare(&self, idx: &[u32]) -> Likeness {
        let (mut full, mut copy, mut diff, mut seen) = (0u64, 0u64, 0u64, 0u64);
        // Деталь не видна ни в одной выборке: сравнивать нечего.
        if self.full.iter().flatten().all(|&a| a == 0) {
            return Likeness { cover: 1.0, spread: 0.0 };
        }
        for (was, look) in self.full.iter().zip(LOOKS) {
            for (&a, b) in was.iter().zip(self.draw(idx, direction(look))) {
                if a != 0 || b != 0 {
                    full += a as u64;
                    copy += b as u64;
                    diff += (a.abs_diff(b) as u64).pow(2);
                    seen += 1;
                }
            }
        }
        Likeness { cover: copy as f32 / full.max(1) as f32, spread: (diff as f32 / seen.max(1) as f32).sqrt() / (self.samples * self.samples) as f32 }
    }

    /// Снимок треугольников `idx` вдоль `dir`: сколько выборок закрыто в каждой точке.
    fn draw(&self, idx: &[u32], dir: Vec3) -> Vec<u16> {
        let right = dir.cross(Vec3::Y).normalize();
        let up = right.cross(dir);
        let wide = self.size * self.samples;
        // Из метров — в выборки: середина детали посередине снимка.
        let scale = self.samples as f32 / self.px;
        let at = |v: u32| {
            let p = self.pos[v as usize] - self.center;
            Vec2::new(p.dot(right), p.dot(up)) * scale + wide as f32 * 0.5
        };
        let mut hit = vec![false; wide * wide];
        for t in idx.chunks_exact(3) {
            let [a, b, c] = [at(t[0]), at(t[1]), at(t[2])];
            let twice = (b - a).perp_dot(c - a);
            if twice == 0.0 {
                continue;
            }
            // Выборки, чьи середины могут попасть в треугольник.
            let first = (a.min(b).min(c) - 0.5).ceil().max(Vec2::ZERO).as_uvec2();
            let last = (a.max(b).max(c) - 0.5).floor().min(Vec2::splat(wide as f32 - 1.0));
            if last.x < first.x as f32 || last.y < first.y as f32 {
                continue;
            }
            for y in first.y..=last.y as u32 {
                for x in first.x..=last.x as u32 {
                    let q = Vec2::new(x as f32, y as f32) + 0.5;
                    if [(a, b), (b, c), (c, a)].iter().all(|&(u, v)| (v - u).perp_dot(q - u) * twice >= 0.0) {
                        hit[y as usize * wide + x as usize] = true;
                    }
                }
            }
        }
        let mut out = vec![0; self.size * self.size];
        for (i, _) in hit.iter().enumerate().filter(|(_, h)| **h) {
            out[i / wide / self.samples * self.size + i % wide / self.samples] += 1;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Занавеска из `n` вертикальных лент шириной 1 см через 2 см, высотой 40 см, каждая — `rows`
    /// прямоугольников; `keep` — какие ленты оставить.
    fn curtain(n: usize, rows: usize, keep: impl Fn(usize) -> bool) -> (Vec<[f32; 3]>, Vec<u32>) {
        let (mut pos, mut idx) = (vec![], vec![]);
        for s in 0..n {
            let base = pos.len() as u32;
            for r in 0..=rows {
                for x in [0.0, 0.01] {
                    pos.push([s as f32 * 0.02 + x, r as f32 * 0.4 / rows as f32, 0.0]);
                }
            }
            if keep(s) {
                for r in 0..rows as u32 {
                    let a = base + r * 2;
                    idx.extend_from_slice(&[a, a + 1, a + 2, a + 2, a + 1, a + 3]);
                }
            }
        }
        (pos, idx)
    }

    /// Лента из двух треугольников вместо двадцати закрывает то же самое; без каждой второй ленты —
    /// половину, и это видно, даже когда лента уже точки экрана.
    #[test]
    fn same_ribbons_look_the_same_and_missing_ones_do_not() {
        let (pos, all) = curtain(20, 10, |_| true);
        let coarse: Vec<u32> = (0..20u32).flat_map(|s| [0, 1, 20, 20, 1, 21].map(|v| s * 22 + v)).collect();
        let half = curtain(20, 10, |s| s % 2 == 0).1;
        for px in [0.004, 0.016, 0.064] {
            let views = Silhouettes::new(&pos, &all, px);
            let same = views.compare(&coarse);
            assert!((same.cover - 1.0).abs() < 1e-3 && same.spread < 1e-3, "точка {px} м: {same:?}");
            let gone = views.compare(&half);
            assert!((gone.cover - 0.5).abs() < 0.12 && gone.spread > 0.15, "точка {px} м: {gone:?}");
        }
        assert_eq!(Silhouettes::new(&pos, &all, 0.016).compare(&[]).cover, 0.0);
    }

    /// Доля закрытого — настоящая: площадь снимка пластины 30 × 40 см с каждой стороны — как у её
    /// проекции, и когда точка экрана мельче пластины, и когда крупнее.
    #[test]
    fn plate_covers_its_projection() {
        let pos = vec![[0.0, 0.0, 0.0], [0.3, 0.0, 0.0], [0.0, 0.4, 0.0], [0.3, 0.4, 0.0]];
        for px in [0.01, 0.1, 2.0] {
            let views = Silhouettes::new(&pos, &[0, 1, 2, 2, 1, 3], px);
            for (shot, look) in views.full.iter().zip(LOOKS) {
                let seen = shot.iter().map(|v| *v as f32).sum::<f32>() * (px / views.samples as f32).powi(2);
                assert!((seen - 0.12 * direction(look).z.abs()).abs() < 0.012, "точка {px} м, {look:?}: {seen} м²");
            }
        }
    }
}

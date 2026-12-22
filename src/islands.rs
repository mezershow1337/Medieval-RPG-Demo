//! Отдельные предметы внутри меша (связные куски: верёвка, жердь, горшок, черепок) и их ширина
//! на экране при упрощении для дали.
//!
//! Упрощение (meshoptimizer) держит в допуске расстояние от копии до исходной поверхности. Для
//! тонкого предмета этого мало: верёвка в 3 см с допуском 2 см схлопывается в линию без площади и
//! пропадает, хотя на экране в ней ещё три четверти пикселя, а это заметная черта на фоне неба.
//! Поэтому у каждого предмета копии сверяется площадь: у выпуклого тела она вчетверо больше
//! среднего вида со стороны, то есть потерянная площадь и есть потерянная ширина. Предмет, что
//! потерял больше [`WIDTH_LOSS`] допуска, упрощается заново с допуском вдвое строже, и так до
//! исходной геометрии.

use bevy::prelude::*;
use std::collections::HashMap;

/// Сколько ширины предмет может потерять при допуске ступени, доли допуска. Ступень видна там,
/// где допуск меньше полпикселя, так что 0,4 допуска — не больше пятой доли пикселя.
const WIDTH_LOSS: f32 = 0.4;
/// Предмет длиной меньше стольких допусков (меньше пикселя) может пропасть и целиком.
const POINT: f32 = 2.0;
/// Площадь крупного предмета может уйти на столько (сглаженные неровности), доля.
const AREA_LOSS: f32 = 0.1;
/// Сколько раз допуск делится пополам, прежде чем предмет останется как был.
const TRIES: usize = 4;

/// Предметы меша: к какому относится вершина, площадь и размер каждого.
pub struct Islands {
    of: Vec<u32>,
    area: Vec<f32>,
    span: Vec<f32>,
}

impl Islands {
    /// Вершины, совпадающие по положению до полумиллиметра, — общие: у ящика шесть граней со
    /// своими вершинами, но это один предмет.
    pub fn new(pos: &[[f32; 3]], idx: &[u32]) -> Self {
        let key = |p: [f32; 3]| p.map(|v| (v * 2000.0).round() as i32);
        let mut point_of: HashMap<[i32; 3], u32> = HashMap::with_capacity(pos.len());
        let weld: Vec<u32> = pos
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
        for t in idx.chunks_exact(3) {
            let a = find(&mut parent, weld[t[0] as usize]);
            for &v in &t[1..] {
                let b = find(&mut parent, weld[v as usize]);
                parent[b as usize] = a;
            }
        }
        let mut number = vec![u32::MAX; parent.len()];
        let mut boxes: Vec<(Vec3, Vec3)> = Vec::new();
        let of: Vec<u32> = weld
            .iter()
            .zip(pos)
            .map(|(&w, p)| {
                let n = &mut number[find(&mut parent, w) as usize];
                if *n == u32::MAX {
                    *n = boxes.len() as u32;
                    boxes.push((Vec3::MAX, Vec3::MIN));
                }
                let b = &mut boxes[*n as usize];
                *b = (b.0.min(Vec3::from(*p)), b.1.max(Vec3::from(*p)));
                *n
            })
            .collect();
        let mut out = Islands { of, area: Vec::new(), span: boxes.iter().map(|(a, b)| a.distance(*b)).collect() };
        out.area = out.areas(pos, idx);
        out
    }

    /// Площадь каждого предмета в треугольниках `idx`, м².
    fn areas(&self, pos: &[[f32; 3]], idx: &[u32]) -> Vec<f32> {
        let mut out = vec![0.0; self.span.len()];
        for t in idx.chunks_exact(3) {
            let [a, b, c] = [t[0], t[1], t[2]].map(|v| Vec3::from(pos[v as usize]));
            out[self.of[t[0] as usize] as usize] += (b - a).cross(c - a).length() * 0.5;
        }
        out
    }

    /// На сколько может измениться площадь предмета `i` в копии с допуском `error` м.
    fn slack(&self, i: usize, error: f32) -> f32 {
        // Площадь = 4 × средний вид; вид длинного предмета = ширина × длина.
        (AREA_LOSS * self.area[i]).max(4.0 * WIDTH_LOSS * error * (self.span[i] + POINT * error))
    }

    /// Упрощает треугольники `idx` (номера вершин исходного меша) до ступени `error` м:
    /// `simplify(треугольники, допуск)` получает допуск `tolerance`, а для предметов, что потеряли
    /// ширину, — вдвое меньше и ещё вдвое.
    pub fn simplify(&self, pos: &[[f32; 3]], idx: &[u32], error: f32, mut tolerance: f32, simplify: impl Fn(&[u32], f32) -> Vec<u32>) -> Vec<u32> {
        let mut out = Vec::new();
        let mut left = idx.to_vec();
        for _ in 0..TRIES {
            let got = simplify(&left, tolerance);
            let fits: Vec<bool> = self.areas(pos, &got).iter().enumerate().map(|(i, a)| (a - self.area[i]).abs() <= self.slack(i, error)).collect();
            let fits = |t: &[u32]| fits[self.of[t[0] as usize] as usize];
            out.extend(got.chunks_exact(3).filter(|t| fits(t)).flatten());
            left = left.chunks_exact(3).filter(|t| !fits(t)).flatten().copied().collect();
            if left.is_empty() {
                return out;
            }
            tolerance *= 0.5;
        }
        out.extend(left);
        out
    }
}

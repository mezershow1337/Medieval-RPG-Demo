//! Кучки предметов: как разложить мелочь клетки по мешам, чтобы видеокарта рисовала меньше
//! спрятанного.
//!
//! Меш рисуется целиком, если видна хоть часть его рамки, а копию для дали выбирает по ближней её
//! точке. В клетку 16 × 16 м попадали утварь двух домов и лоток между ними: виден лоток — и
//! рисовалась вся посуда за стенами. Поэтому клетка делится дальше, пока это окупается: чем
//! больше рамка, тем чаще она на виду, и цена меша — площадь рамки, умноженная на число
//! треугольников, и ещё [`MESH_COST`] за сам меш. Так тяжёлая утварь ложится кучками по комнатам, а
//! лёгкие вещи остаются вместе.

use bevy::prelude::*;

/// Предмет: рамка и сколько в нём треугольников.
pub type Thing = (Vec3, Vec3, usize);

/// Во что обходится лишний меш, даже спрятанный (проверка на процессоре и видеокарте, память), —
/// в тех же м² × треугольники. Подобрано по `view_census`: мешей у города на треть больше, чем с
/// клетками 16 × 16 м, а рисуется на улицах втрое меньше треугольников; вдвое больше мешей дали бы
/// ещё десятую часть.
const MESH_COST: f32 = 80_000.0;

/// Площадь рамки, м² (плоские вещи не бывают невидимы ребром: стороны не тоньше 5 см).
fn area(a: Vec3, b: Vec3) -> f32 {
    let d = (b - a).max(Vec3::splat(0.05));
    d.x * d.y + d.y * d.z + d.z * d.x
}

/// Номер кучки каждого предмета (подряд с нуля).
pub fn clusters(things: &[Thing]) -> Vec<u32> {
    let mut of = vec![0; things.len()];
    let mut all: Vec<u32> = (0..things.len() as u32).collect();
    let mut next = 0;
    if !all.is_empty() {
        split(things, &mut all, &mut of, &mut next);
    }
    of
}

fn mesh_cost() -> f32 {
    #[cfg(test)]
    if let Ok(v) = std::env::var("MRPG_MESH_COST") {
        return v.parse().unwrap();
    }
    MESH_COST
}

fn split(things: &[Thing], list: &mut [u32], of: &mut [u32], next: &mut u32) {
    let extra = mesh_cost();
    // Рамки и треугольники первых `k` предметов списка и цена меша из них.
    let sums = |order: &mut dyn Iterator<Item = u32>| -> Vec<f32> {
        let (mut a, mut b, mut n) = (Vec3::MAX, Vec3::MIN, 0);
        order
            .map(|i| {
                let t = things[i as usize];
                (a, b, n) = (a.min(t.0), b.max(t.1), n + t.2);
                area(a, b) * n as f32 + extra
            })
            .collect()
    };
    let mut best = (f32::MAX, 0, 0);
    for axis in 0..3 {
        sort(things, list, axis);
        let head = sums(&mut list.iter().copied());
        let tail = sums(&mut list.iter().rev().copied());
        let whole = head[list.len() - 1];
        for k in 1..list.len() {
            let cost = head[k - 1] + tail[list.len() - k - 1];
            if cost < whole && cost < best.0 {
                best = (cost, axis, k);
            }
        }
    }
    let (_, axis, k) = best;
    if k == 0 {
        list.iter().for_each(|&i| of[i as usize] = *next);
        *next += 1;
        return;
    }
    sort(things, list, axis);
    let (a, b) = list.split_at_mut(k);
    split(things, a, of, next);
    split(things, b, of, next);
}

fn sort(things: &[Thing], list: &mut [u32], axis: usize) {
    let mid = |i: u32| things[i as usize].0[axis] + things[i as usize].1[axis];
    list.sort_unstable_by(|&i, &j| mid(i).total_cmp(&mid(j)).then(i.cmp(&j)));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Две комнаты с посудой — две кучки, хотя вещи перечислены вперемешку; лёгкая пара рядом не
    /// делится.
    #[test]
    fn rooms_become_clusters() {
        let pot = |x: f32, z: f32| (Vec3::new(x, 0.0, z), Vec3::new(x + 0.3, 0.4, z + 0.3), 600);
        let things: Vec<Thing> = (0..20).map(|i| pot(if i % 2 == 0 { 0.0 } else { 12.0 } + (i / 2 % 5) as f32 * 0.4, (i / 10) as f32 * 0.4)).collect();
        let of = clusters(&things);
        for (i, k) in of.iter().enumerate() {
            for (j, l) in of.iter().enumerate() {
                assert!(k != l || i % 2 == j % 2, "предметы {i} и {j} из разных комнат в одной кучке");
            }
        }
        let light = [(Vec3::ZERO, Vec3::ONE, 12), (Vec3::X * 1.5, Vec3::new(2.5, 1.0, 1.0), 12)];
        assert_eq!(clusters(&light), [0, 0]);
        assert!(clusters(&[]).is_empty());
    }

    /// Номера идут подряд, и каждый предмет получил свой.
    #[test]
    fn every_thing_gets_a_cluster() {
        let things: Vec<Thing> = (0..200).map(|i| (Vec3::new((i * 37 % 101) as f32, 0.0, (i * 53 % 89) as f32), 500)).map(|(p, n)| (p, p + 0.5, n)).collect();
        let of = clusters(&things);
        let mut seen = of.clone();
        seen.sort_unstable();
        seen.dedup();
        assert_eq!(seen, (0..seen.len() as u32).collect::<Vec<_>>());
        assert!(seen.len() > 10);
    }
}

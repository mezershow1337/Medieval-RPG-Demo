//! Ступени упрощения мелочи уровня для дали (см. `level::build_decor_meshes`). У клетки мелочи
//! есть полная геометрия и одна-две упрощённые копии с допуском `error` (на столько метров
//! поверхность, нормали и развёртка могут отойти от исходных). Какая ступень видна, решает
//! расстояние до середины клетки: ступень включается там, где её допуск у ближней точки клетки
//! меньше полпикселя при текущих угле обзора и высоте кадра. Так подмена не видна, а вдали
//! видеокарта не тратит время на треугольники мельче пикселя (у каждого такого треугольника
//! она красит четыре пикселя ради одного). Дальности пересчитываются, когда меняется угол
//! обзора, разрешение или масштаб рендера.
//!
//! `MRPG_LOD_FORCE=1` (или 2) — для проверки: всюду показывать эту ступень (огрехи упрощения
//! видны вблизи, если они есть).

use bevy::camera::visibility::VisibilityRange;
use bevy::prelude::*;

/// Ошибка ступени на экране — не больше стольких пикселей.
pub const MAX_PX: f32 = 0.5;

/// «Бесконечная» дальность последней ступени.
const FAR: f32 = 1.0e7;

/// Ступень клетки мелочи.
#[derive(Component, Clone, Copy, Debug, PartialEq)]
pub struct DetailLod {
    /// Номер ступени (0 — полная геометрия).
    pub level: u8,
    /// Сколько ступеней у клетки.
    pub levels: u8,
    /// Допуск этой ступени, м (у полной — 0).
    pub error: f32,
    /// Допуск следующей ступени (нет — эта последняя и видна до конца дальности).
    pub next: Option<f32>,
    /// Половина диагонали рамки клетки, м: ближняя точка клетки ближе середины на столько.
    pub radius: f32,
}

impl DetailLod {
    /// Дальность видимости ступени, если один пиксель кадра виден под углом `px` (рад).
    pub fn range(&self, px: f32) -> VisibilityRange {
        if let Some(f) = forced() {
            let show = self.level == f.min(self.levels - 1);
            return VisibilityRange::abrupt(0.0, if show { FAR } else { 0.0 });
        }
        let at = |e: f32| e / (MAX_PX * px) + self.radius;
        let start = if self.level == 0 { 0.0 } else { at(self.error) };
        let end = self.next.map_or(FAR, at);
        VisibilityRange::abrupt(start, end.max(start))
    }
}

/// Угол пикселя до первой камеры: 1080 строк, вертикальный обзор 80°.
pub fn default_px() -> f32 {
    2.0 * 40f32.to_radians().tan() / 1080.0
}

/// `MRPG_LOD_FORCE`: показать всюду одну ступень (для проверки).
fn forced() -> Option<u8> {
    static FORCED: std::sync::OnceLock<Option<u8>> = std::sync::OnceLock::new();
    *FORCED.get_or_init(|| std::env::var("MRPG_LOD_FORCE").ok().and_then(|v| v.trim().parse().ok()))
}

/// Угол одного пикселя у самой «зоркой» активной 3D-камеры (узкий обзор, высокий кадр).
fn pixel_angle(cameras: &Query<(&Camera, &Projection), With<Camera3d>>) -> Option<f32> {
    cameras
        .iter()
        .filter(|(c, _)| c.is_active)
        .filter_map(|(c, p)| {
            let Projection::Perspective(p) = p else { return None };
            let h = c.physical_viewport_size()?.y.max(1) as f32;
            Some(2.0 * (p.fov * 0.5).tan() / h)
        })
        .min_by(f32::total_cmp)
}

pub struct DetailLodPlugin;

impl Plugin for DetailLodPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(PostUpdate, apply_detail_lod.in_set(crate::settings::SettingsSet));
    }
}

/// Дальности ступеней по текущим камерам: пересчёт, когда угол пикселя изменился больше чем на
/// 1 % или появились новые клетки.
fn apply_detail_lod(
    cameras: Query<(&Camera, &Projection), With<Camera3d>>,
    mut last: Local<f32>,
    fresh: Query<(), Added<DetailLod>>,
    mut lods: Query<(&DetailLod, &mut VisibilityRange)>,
) {
    let Some(px) = pixel_angle(&cameras) else { return };
    if (px - *last).abs() <= *last * 0.01 && fresh.is_empty() {
        return;
    }
    *last = px;
    for (lod, mut range) in &mut lods {
        range.set_if_neq(lod.range(px));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn steps(errors: &[f32], radius: f32) -> Vec<DetailLod> {
        let levels = errors.len() as u8 + 1;
        (0..levels as usize)
            .map(|l| DetailLod { level: l as u8, levels, error: if l == 0 { 0.0 } else { errors[l - 1] }, next: errors.get(l).copied(), radius })
            .collect()
    }

    /// На любом расстоянии видна ровно одна ступень, и ступень с допуском `e` видна только
    /// там, где `e` у ближней точки клетки не больше полпикселя.
    #[test]
    fn exactly_one_step_and_error_below_half_pixel() {
        let px = default_px();
        let cell = steps(&[0.02, 0.08], 11.0);
        for d in (0..4000).map(|i| i as f32 * 0.25) {
            let shown: Vec<&DetailLod> = cell.iter().filter(|l| l.range(px).is_visible_at_all(d)).collect();
            assert_eq!(shown.len(), 1, "на {d} м видно ступеней: {}", shown.len());
            let l = shown[0];
            if l.error > 0.0 {
                let nearest = d - l.radius;
                assert!(l.error / nearest <= MAX_PX * px * 1.0001, "ступень {} на {d} м: {:.2} пикс.", l.level, l.error / nearest / px);
            }
        }
        // 1080 строк, обзор 80°: ступень 2 см — с ~37 м, 8 см — с ~114 м.
        assert!((cell[1].range(px).start_margin.start - 36.8).abs() < 0.5);
        assert!((cell[2].range(px).start_margin.start - 114.0).abs() < 1.0);
    }
}

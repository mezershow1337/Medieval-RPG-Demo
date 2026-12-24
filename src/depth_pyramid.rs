//! Отсев закрытых мешей (occlusion culling): без лишней пирамиды глубины.
//!
//! Bevy отсеивает закрытое в два прохода. Ранний проход рисует то, что не закрыто по глубине
//! прошлого кадра; по его глубине строится пирамида (мипы с самой дальней глубиной), и поздний
//! проход дорисовывает то, что по ней оказалось видно. А потом пирамида строится второй раз — по
//! окончательной глубине, для следующего кадра: у камеры и у каждой карты теней солнца. На RX 580
//! это около 1 мс кадра.
//!
//! Без второго построения следующий кадр берёт первую пирамиду — глубину раннего прохода. В ней
//! нет только того, что дорисовал поздний проход (обычно это несколько мешей, вышедших из-за
//! угла), то есть местами она дальше настоящей: отсев выходит чуть слабее, но видимое не
//! пропадает никогда. Картинка та же.
//!
//! `MRPG_LATE_PYRAMID=1` — строить, как у Bevy (для замеров «до/после»).

use bevy::core_pipeline::Core3d;
use bevy::core_pipeline::mip_generation::experimental::depth::late_downsample_depth;
use bevy::ecs::schedule::ScheduleCleanupPolicy;
use bevy::prelude::*;
use bevy::render::RenderApp;

pub struct DepthPyramidPlugin;

impl Plugin for DepthPyramidPlugin {
    fn build(&self, _app: &mut App) {}

    // В `finish`: системы Bevy к этому времени точно добавлены.
    fn finish(&self, app: &mut App) {
        if std::env::var("MRPG_LATE_PYRAMID").is_ok_and(|v| v.trim() == "1") {
            info!("Пирамида глубины: дважды за кадр, как у Bevy (MRPG_LATE_PYRAMID=1)");
            return;
        }
        let Some(render) = app.get_sub_app_mut(RenderApp) else { return };
        match render.remove_systems_in_set(Core3d, late_downsample_depth, ScheduleCleanupPolicy::RemoveSystemsOnly) {
            Ok(n) if n > 0 => info!("Пирамида глубины: один раз за кадр"),
            other => warn!("Пирамида глубины: позднее построение Bevy не убрать ({other:?})"),
        }
    }
}

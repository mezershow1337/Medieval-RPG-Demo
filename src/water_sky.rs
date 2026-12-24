//! Небо для отражений в воде — картой.
//!
//! Вода отражает небо в каждой своей точке, и раньше считала его там же по формуле купола: переливы,
//! заря, ореолы, пелена и перистые облака — около девятисот команд видеокарты, почти половина всей
//! работы воды. Заодно формула занимала столько регистров, что видеокарта бралась за меньшее число
//! точек сразу. А меняется небо медленно. Поэтому оно рисуется отдельно, той же формулой, в
//! картинку-«рыбий глаз» (`shaders/water_sky.wesl`), полосками: вся карта — за [`TURNS`] кадров.
//! Объёмные облака и горы вода кладёт поверх из их собственных карт, как и прежде.

use crate::sky::{SkyUniform, WaterMaterial};
use crate::sky_strips::{SkyMap, SkyStripPlugin, Strip};
use bevy::asset::embedded_asset;
use bevy::image::ImageSampler;
use bevy::prelude::*;
use bevy::render::render_resource::{AsBindGroup, TextureFormat};

/// Сторона карты, точек: 0,18° неба на точку. Узкая полоса зари у горизонта (0,7°) — в четыре
/// точки, а рябь размывает отражение сильнее, чем карта.
const SIZE: u32 = 1024;
/// За сколько кадров карта перерисовывается целиком. Перистые облака за это время сдвигаются на
/// десятую долю градуса, меньше точки карты.
const TURNS: u32 = 32;

/// Что читает шейдер карты.
#[derive(AsBindGroup, Debug, Clone)]
pub struct WaterSkyPaint {
    #[uniform(0)]
    pub sky: SkyUniform,
    /// x — доля плоских кучевых, y — сторона карты в точках.
    #[uniform(1)]
    pub paint: Vec4,
}

impl SkyMap for WaterSkyPaint {
    const SHADER: &'static str = "embedded://medieval_rpg/shaders/water_sky.wesl";
    const NAME: &'static str = "water_sky";
    // Ореол солнца ярче единицы.
    const FORMAT: TextureFormat = TextureFormat::Rgba16Float;
}

#[derive(Resource)]
struct WaterSky {
    image: Handle<Image>,
    /// Строка, с которой рисуется следующая полоска.
    row: u32,
    /// Солнце с долей дня и готовность карты облаков, с которыми нарисована карта; `None` — ещё не
    /// нарисована.
    painted: Option<(Vec4, f32)>,
}

pub struct WaterSkyPlugin;

impl Plugin for WaterSkyPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "shaders/water_sky.wesl");
        app.add_plugins(SkyStripPlugin::<WaterSkyPaint>::default()).add_systems(Startup, setup).add_systems(Update, drive);
    }
}

fn setup(mut commands: Commands, mut images: ResMut<Assets<Image>>) {
    let mut img = Image::new_target_texture(SIZE, SIZE, WaterSkyPaint::FORMAT, None);
    img.sampler = ImageSampler::linear();
    let image = images.add(img);
    commands.insert_resource(Strip::new(WaterSkyPaint { sky: SkyUniform::default(), paint: Vec4::ZERO }, image.clone()));
    commands.insert_resource(WaterSky { image, row: 0, painted: None });
}

/// Время перескочило (сон, вход в игру): солнце стоит заметно не там, где на карте. Само оно за круг
/// карты проходит меньше тысячной радиана.
fn jumped(from: Vec4, to: Vec4) -> bool {
    from.distance(to) > 0.02
}

fn drive(time: Res<Time>, map: Option<ResMut<WaterSky>>, strip: Option<ResMut<Strip<WaterSkyPaint>>>, mut waters: ResMut<Assets<WaterMaterial>>) {
    let (Some(mut map), Some(mut strip)) = (map, strip) else { return };
    // Воды на уровне нет — и карта не нужна.
    let Some(clouds) = waters.iter().next().map(|(_, w)| w.extension.dome.origin.w) else {
        strip.area = URect::default();
        return;
    };
    let bare: Vec<_> = waters.iter().filter(|(_, w)| w.extension.sky.as_ref() != Some(&map.image)).map(|(id, _)| id).collect();
    for id in bare {
        if let Some(mut w) = waters.get_mut(id) {
            w.extension.sky = Some(map.image.clone());
        }
    }
    let mut sky = crate::graphics::mood().sky_uniform();
    let day = sky.sun.w.clamp(0.0, 1.0) * (1.0 - sky.extra.x.clamp(0.0, 1.0));
    sky.zenith.w = if crate::cloud_map::still() { crate::cloud_map::STILL_AT } else { time.elapsed_secs_wrapped() };
    // Первый раз, после скачка времени и когда кучевые перешли к объёмной карте — вся разом.
    let whole = !strip.drawn() || map.painted.is_none_or(|(sun, had)| had != clouds || jumped(sun, sky.sun));
    let rows = if whole { SIZE } else { SIZE / TURNS };
    if whole {
        map.row = 0;
    }
    if strip.drawn() {
        map.painted = Some((sky.sun, clouds));
    }
    strip.map = WaterSkyPaint { sky, paint: Vec4::new(1.0 - day * clouds, SIZE as f32, 0.0, 0.0) };
    strip.area = URect::new(0, map.row, SIZE, map.row + rows);
    map.row = (map.row + rows) % SIZE;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_cover_the_map_evenly() {
        assert_eq!(SIZE % TURNS, 0);
    }

    #[test]
    fn only_a_time_jump_repaints_the_whole_map() {
        let at = |hour: f64| crate::world_clock::sun_dir(hour * 3600.0).extend(1.0);
        // Полсекунды игры — круг карты при 60 кадрах.
        assert!(!jumped(at(17.0), at(17.0 + 1.0 / 300.0)));
        assert!(jumped(at(17.0), at(18.0)));
    }
}

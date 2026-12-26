//! Графика: собственные шейдеры (процедурный камень, витражи, огонь, небо),
//! пост-обработка (HDR, блум, SSAO, TAA, объёмный туман с лучами солнца) и атмосфера.
//!
//! Что включено — решают настройки (`settings.rs`); F9 — быстро сбросить эффекты на низкие.

use crate::level::Mat;
use bevy::asset::{RenderAssetUsages, embedded_asset};
use bevy::core_pipeline::tonemapping::Tonemapping;
use bevy::light::{CascadeShadowConfigBuilder, FogVolume, NotShadowCaster, NotShadowReceiver, VolumetricLight};
use bevy::mesh::Indices;
use bevy::pbr::{DistanceFog, ExtendedMaterial, FogFalloff, MaterialExtension};
use bevy::prelude::*;
use bevy::render::render_resource::{AsBindGroup, PrimitiveTopology};
use bevy::camera::Hdr;
use bevy::light::EnvironmentMapLight;
use bevy::post_process::effect_stack::Vignette;
use bevy::render::view::{ColorGrading, ColorGradingGlobal, ColorGradingSection};
pub use crate::sky::{SkyMaterial, SkyUniform};
use bevy::shader::ShaderRef;
use std::sync::atomic::{AtomicBool, Ordering};

/// Направление на солнце в замке (закатное солнце с запада-юго-запада).
pub const SUN_DIR: Vec3 = Vec3::new(-0.78, 0.42, 0.40);

/// Освещение уровня. Небо, дымка и туман согласованы: туман Bevy вдали даёт ровно цвет
/// горизонта неба (`horizon` + `horizon_sun` в сторону солнца), поэтому стены и море
/// растворяются в небе без шва. В Херсонесе всё это меняется по часам мира и погоде
/// (см. [`mood_at`] и `daylight.rs`).
#[derive(Clone, Copy, Debug)]
pub struct Mood {
    /// Откуда светит главный свет (солнце, ночью — луна).
    pub sun: Vec3,
    pub sun_color: Color,
    pub lux: f32,
    /// Равномерная подсветка (в дополнение к свету неба из карты окружения).
    pub ambient: (Color, f32),
    /// Горизонт со стороны от солнца (линейный, в единицах экрана) — он же цвет дымки.
    pub horizon: Vec3,
    /// Добавка к горизонту в сторону солнца и показатель её резкости.
    pub horizon_sun: (Vec3, f32),
    pub zenith: Vec3,
    /// Облачность 0..1.
    pub clouds: f32,
    /// Пелена высококучевых облаков 0..1 (на закате и рассвете она горит розовым).
    pub deck: f32,
    /// Сумерки: коралловое небо над зарёй со стороны солнца (линейный, единицы экрана).
    pub glow: Vec3,
    /// Сумерки: сиреневое небо выше и в стороне от солнца (им же освещены тени облаков).
    pub tint: Vec3,
    /// Сила подсветки облаков снизу низким солнцем.
    pub cloud_glow: f32,
    pub visibility: f32,
    pub shadow_distance: f32,
    pub day: bool,
    /// Яркость неба как источника света (кд/м² на единицу цвета неба).
    pub sky_light: f32,
    /// Направление на само солнце (для неба; может быть под горизонтом).
    pub sun_sky: Vec3,
    /// «День» для неба 0..1 (1 — день, 0 — закат и сумерки).
    pub dayness: f32,
    /// Ночь 0..1.
    pub night: f32,
    /// Ненастье: серая пелена туч 0..1.
    pub overcast: f32,
    /// Луна: направление и освещённая часть диска.
    pub moon: Vec3,
    pub moon_light: f32,
    pub wind: Vec2,
    pub rain: f32,
    /// Мокрость мостовых и крыш (держится после дождя).
    pub wet: f32,
    /// Плотность объёмной дымки у земли (лучи от факелов и солнца, утренняя мгла).
    pub haze: f32,
    /// Экспозиция цветокоррекции (ступени).
    pub exposure: f32,
}

impl Mood {
    pub fn fog(&self) -> Color {
        Color::linear_rgb(self.horizon.x, self.horizon.y, self.horizon.z)
    }
    pub fn sky_uniform(&self) -> SkyUniform {
        SkyUniform {
            sun: self.sun_sky.normalize().extend(self.dayness),
            horizon: self.horizon.extend(self.clouds),
            horizon_sun: self.horizon_sun.0.extend(self.horizon_sun.1),
            zenith: self.zenith.extend(0.0),
            moon: self.moon.normalize_or_zero().extend(self.moon_light),
            extra: Vec4::new(self.night, self.overcast, self.wind.x, self.wind.y),
            glow: self.glow.extend(self.deck),
            tint: self.tint.extend(self.cloud_glow),
        }
    }
}

/// Застывшее время для снимков: `MRPG_TIME=day` — ясный полдень, `MRPG_TIME=golden` —
/// золотой час, `MRPG_TIME=<часы>` — любой момент (как `MRPG_HOUR`, `75.5` — 03:30 четвёртых
/// суток). Без переменной время идёт по часам мира.
pub fn frozen_time() -> Option<f64> {
    if let Some(t) = SHOT_TIME.lock().ok().and_then(|t| *t) {
        return Some(t);
    }
    static T: std::sync::OnceLock<Option<f64>> = std::sync::OnceLock::new();
    *T.get_or_init(|| match std::env::var("MRPG_TIME").ok()?.as_str() {
        "day" => Some(2.0 * crate::world_clock::DAY + 13.0 * 3600.0),
        "golden" => Some(2.0 * crate::world_clock::DAY + 18.75 * 3600.0),
        h => h.parse::<f64>().ok().map(|h| h.max(0.0) * 3600.0),
    })
}

/// Мокрость города для снимков: `MRPG_WET=0.8` — как после дождя (лужи), без переменной —
/// по погоде.
fn shot_wet() -> Option<f32> {
    static W: std::sync::OnceLock<Option<f32>> = std::sync::OnceLock::new();
    *W.get_or_init(|| std::env::var("MRPG_WET").ok()?.parse::<f32>().ok().map(|w| w.clamp(0.0, 1.0)))
}

/// Время для очередного снимка обхода (`MRPG_TOUR="имя@часы:…"`).
static SHOT_TIME: std::sync::Mutex<Option<f64>> = std::sync::Mutex::new(None);

pub fn set_shot_time(t: Option<f64>) {
    if let Ok(mut s) = SHOT_TIME.lock() {
        *s = t;
    }
}

/// Освещение в момент запуска (до первых часов от сервера).
pub fn mood() -> Mood {
    match crate::level::active() {
        crate::level::LevelKind::Castle => castle_mood(),
        crate::level::LevelKind::Chersonesus => mood_at(frozen_time().unwrap_or(crate::world_clock::WorldClock::default().game)),
    }
}

fn castle_mood() -> Mood {
    Mood {
        sun: SUN_DIR,
        sun_color: Color::srgb(1.0, 0.84, 0.66),
        lux: 11_000.0,
        ambient: (Color::srgb(0.62, 0.62, 0.8), 200.0),
        horizon: Vec3::new(0.44, 0.36, 0.46),
        horizon_sun: (Vec3::new(0.8, 0.22, 0.0), 6.0),
        zenith: Vec3::new(0.09, 0.11, 0.27),
        clouds: 0.5,
        deck: 0.3,
        glow: Vec3::new(1.0, 0.66, 0.46),
        tint: Vec3::new(0.34, 0.40, 0.66),
        cloud_glow: 1.5,
        visibility: 380.0,
        shadow_distance: 160.0,
        day: false,
        sky_light: 700.0,
        sun_sky: SUN_DIR,
        dayness: 0.0,
        night: 0.0,
        overcast: 0.0,
        moon: -SUN_DIR,
        moon_light: 0.0,
        wind: Vec2::ZERO,
        rain: 0.0,
        wet: 0.0,
        haze: 0.03,
        exposure: 0.2,
    }
}

/// Ключевое освещение для одной высоты солнца (между ключами — плавно).
#[derive(Clone, Copy)]
struct Key {
    sun_color: Vec3,
    lux: f32,
    ambient: (Vec3, f32),
    horizon: Vec3,
    horizon_sun: (Vec3, f32),
    zenith: Vec3,
    glow: Vec3,
    tint: Vec3,
    cloud_glow: f32,
    visibility: f32,
    sky_light: f32,
    haze: f32,
    exposure: f32,
}

impl Key {
    fn lerp(&self, o: &Key, t: f32) -> Key {
        let f = |a: f32, b: f32| a + (b - a) * t;
        let v = |a: Vec3, b: Vec3| a.lerp(b, t);
        Key {
            sun_color: v(self.sun_color, o.sun_color),
            lux: f(self.lux, o.lux),
            ambient: (v(self.ambient.0, o.ambient.0), f(self.ambient.1, o.ambient.1)),
            horizon: v(self.horizon, o.horizon),
            horizon_sun: (v(self.horizon_sun.0, o.horizon_sun.0), f(self.horizon_sun.1, o.horizon_sun.1)),
            zenith: v(self.zenith, o.zenith),
            glow: v(self.glow, o.glow),
            tint: v(self.tint, o.tint),
            cloud_glow: f(self.cloud_glow, o.cloud_glow),
            visibility: f(self.visibility, o.visibility),
            sky_light: f(self.sky_light, o.sky_light),
            haze: f(self.haze, o.haze),
            exposure: f(self.exposure, o.exposure),
        }
    }
}

/// Ясный день: голубое небо, белое солнце.
const DAY: Key = Key {
    sun_color: Vec3::new(1.0, 0.93, 0.8),
    lux: 15_000.0,
    // Рассеянного света днём много (как на референсе: тени тёмные, но не чёрные).
    ambient: (Vec3::new(0.55, 0.68, 0.95), 400.0),
    horizon: Vec3::new(0.62, 0.72, 0.86),
    horizon_sun: (Vec3::new(0.35, 0.28, 0.15), 8.0),
    zenith: Vec3::new(0.11, 0.25, 0.6),
    glow: Vec3::new(1.0, 0.66, 0.46),
    tint: Vec3::new(0.34, 0.40, 0.66),
    cloud_glow: 1.5,
    visibility: 2600.0,
    sky_light: 980.0,
    haze: 0.0003,
    exposure: 0.0,
};

/// Золотой час (солнце ≈7° над горизонтом): длинные тёплые тени, золотая дорожка на
/// воде, облака с золотыми краями; тени холодные от синего неба, вдали — тёплая дымка.
const GOLD: Key = Key {
    sun_color: Vec3::new(1.0, 0.8, 0.6),
    lux: 9_500.0,
    ambient: (Vec3::new(0.55, 0.58, 0.8), 110.0),
    horizon: Vec3::new(0.56, 0.48, 0.54),
    horizon_sun: (Vec3::new(1.5, 0.78, 0.24), 5.0),
    zenith: Vec3::new(0.11, 0.2, 0.46),
    glow: Vec3::new(1.0, 0.66, 0.46),
    tint: Vec3::new(0.34, 0.40, 0.66),
    cloud_glow: 1.5,
    visibility: 1600.0,
    sky_light: 950.0,
    haze: 0.0007,
    exposure: 0.2,
};

/// Закат (солнце только что скрылось, ≈1,5° под горизонтом; так же и рассвет): облака
/// снизу горят малиновым и ярко-розовым, у горизонта под солнцем — оранжево-жёлтая заря,
/// выше — сиренево-серое небо; земля уже в тени, её освещает розовое небо, в лужах и на
/// мокром камне — розовые отблески. Цвета подобраны по фотографиям настоящего заката.
const SET: Key = Key {
    sun_color: Vec3::new(1.0, 0.48, 0.27),
    lux: 3_000.0,
    ambient: (Vec3::new(0.62, 0.46, 0.7), 30.0),
    horizon: Vec3::new(0.24, 0.14, 0.19),
    horizon_sun: (Vec3::new(0.6, 0.05, 0.0), 6.0),
    zenith: Vec3::new(0.32, 0.28, 0.46),
    glow: Vec3::new(0.55, 0.1, 0.14),
    tint: Vec3::new(0.38, 0.32, 0.49),
    cloud_glow: 5.2,
    visibility: 1500.0,
    sky_light: 550.0,
    haze: 0.0013,
    exposure: 0.2,
};

/// Сумерки: розовое гаснет, у горизонта над морем — тёмно-алая полоса, над головой густая синева.
const DUSK: Key = Key {
    sun_color: Vec3::new(1.0, 0.4, 0.28),
    lux: 900.0,
    ambient: (Vec3::new(0.42, 0.42, 0.78), 35.0),
    horizon: Vec3::new(0.13, 0.08, 0.13),
    horizon_sun: (Vec3::new(0.55, 0.1, 0.03), 4.0),
    zenith: Vec3::new(0.05, 0.06, 0.16),
    glow: Vec3::new(0.24, 0.05, 0.07),
    tint: Vec3::new(0.10, 0.09, 0.19),
    cloud_glow: 1.6,
    visibility: 1300.0,
    sky_light: 900.0,
    haze: 0.0016,
    exposure: 0.25,
};

/// Ночь: тёмная синева, свет луны, звёзды; жёлтые пятна факелов и очагов.
const NIGHT: Key = Key {
    sun_color: Vec3::new(0.62, 0.72, 1.0),
    lux: 0.0,
    ambient: (Vec3::new(0.32, 0.40, 0.78), 11.0),
    horizon: Vec3::new(0.026, 0.034, 0.062),
    horizon_sun: (Vec3::new(0.012, 0.012, 0.02), 4.0),
    zenith: Vec3::new(0.005, 0.009, 0.03),
    glow: Vec3::new(0.02, 0.022, 0.04),
    tint: Vec3::new(0.012, 0.016, 0.035),
    cloud_glow: 0.0,
    visibility: 900.0,
    sky_light: 900.0,
    haze: 0.0018,
    exposure: 0.45,
};

fn smooth01(x: f32) -> f32 {
    let t = x.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Высота солнца (синус), при которой небо как на снимках заката: солнце ≈1,5° под горизонтом.
pub const SET_ELEVATION: f32 = -0.025;

/// Пелена высококучевых облаков 0..1: по погоде (меняется плавно, ключи через 6 часов), а к
/// закату и рассвету она гуще почти всегда — тогда она и горит розовым.
fn deck_at(game: f64, sun_e: f32) -> f32 {
    use crate::world_clock::unit;
    const STEP: f64 = 6.0 * 3600.0;
    let k = (game / STEP).floor().max(0.0);
    let t = smooth01(((game / STEP) - k) as f32);
    let at = |k: f64| 0.55 * unit(k as u64, 0xE1).powf(1.5);
    let weather = at(k) + (at(k + 1.0) - at(k)) * t;
    let twilight = 1.0 - smooth01((sun_e.abs() - 0.1) / 0.15);
    (weather + 0.45 * twilight).min(0.85)
}

/// Свет Херсонеса в момент `game` (секунды игровых часов): солнце и луна по небу,
/// закат, сумерки, ночь и погода (тучи, дождь, туман, ветер).
pub fn mood_at(game: f64) -> Mood {
    use crate::world_clock as wc;
    let sun = wc::sun_dir(game);
    let moon = wc::moon_dir(game);
    let moon_light = wc::moon_light(game);
    let w = wc::weather_at(game);
    let e = sun.y;
    let key = if e >= 0.45 {
        DAY
    } else if e >= 0.12 {
        GOLD.lerp(&DAY, smooth01((e - 0.12) / 0.33))
    } else if e >= SET_ELEVATION {
        SET.lerp(&GOLD, smooth01((e - SET_ELEVATION) / (0.12 - SET_ELEVATION)))
    } else if e >= -0.08 {
        DUSK.lerp(&SET, smooth01((e + 0.08) / (SET_ELEVATION + 0.08)))
    } else {
        NIGHT.lerp(&DUSK, smooth01((e + 0.22) / 0.14))
    };
    let dayness = smooth01((e - 0.12) / 0.33);
    let night = 1.0 - smooth01((e + 0.22) / 0.16);
    let overcast = smooth01((w.clouds - 0.55) / 0.45);
    let grey = |c: Vec3, k: f32| {
        let l = c.dot(Vec3::new(0.3, 0.6, 0.1));
        c.lerp(Vec3::new(l * 0.96, l * 0.99, l * 1.04), k)
    };
    let dim = 1.0 - 0.25 * w.rain;
    let horizon = grey(key.horizon, 0.75 * overcast) * dim;
    let zenith = grey(key.zenith, 0.8 * overcast).lerp(horizon * 0.9, 0.5 * overcast) * dim;
    let horizon_sun = (key.horizon_sun.0 * (1.0 - 0.85 * overcast), key.horizon_sun.1);
    // Главный свет: солнце (пока оно над горизонтом), ночью — луна.
    // Под сплошными тучами прямого солнца почти нет: тени расплываются, свет идёт от неба.
    let sun_lux = key.lux * smooth01((e + 0.02) / 0.08) * (1.0 - 0.97 * overcast) * (1.0 - 0.4 * w.rain);
    let moon_lux = (12.0 + 190.0 * moon_light) * smooth01((moon.y - 0.02) / 0.15) * night * (1.0 - 0.85 * overcast);
    let (light_dir, light_color, lux) = if sun_lux >= moon_lux {
        // Под низким солнцем свет не должен идти снизу.
        let d = Vec3::new(sun.x, sun.y.max(0.05), sun.z).normalize();
        (d, key.sun_color, sun_lux)
    } else {
        (moon, Vec3::new(0.62, 0.72, 1.0), moon_lux)
    };
    let fog = w.fog;
    let visibility = (key.visibility * (1.0 - 0.94 * fog) * (1.0 - 0.55 * w.rain)).max(55.0);
    let c = |v: Vec3| Color::linear_rgb(v.x, v.y, v.z);
    Mood {
        sun: light_dir,
        sun_color: c(light_color),
        lux,
        ambient: (c(key.ambient.0.lerp(Vec3::splat(0.7), 0.5 * overcast)), key.ambient.1 * (1.0 + 0.35 * overcast * dayness.max(0.3))),
        horizon,
        horizon_sun,
        zenith,
        clouds: 0.22 + 0.78 * w.clouds,
        deck: deck_at(game, e),
        glow: grey(key.glow, 0.8 * overcast) * dim,
        tint: grey(key.tint, 0.6 * overcast) * dim,
        cloud_glow: key.cloud_glow * (1.0 - 0.8 * overcast),
        visibility,
        shadow_distance: 240.0,
        day: e > 0.3,
        sky_light: key.sky_light * (1.0 - 0.3 * overcast),

        sun_sky: sun,
        dayness,
        night,
        overcast,
        moon,
        moon_light,
        wind: w.wind,
        rain: w.rain,
        wet: shot_wet().unwrap_or_else(|| wc::wetness(game)),
        haze: key.haze + 0.03 * fog * fog + 0.004 * w.rain,
        // Под тучами и в дождь мир темнее и глуше (глаз не успевает подстроиться полностью).
        exposure: key.exposure - 0.35 * overcast - 0.25 * w.rain,
    }
}

pub struct GraphicsPlugin;

impl Plugin for GraphicsPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "shaders/surface.wesl");
        embedded_asset!(app, "shaders/surface_vertex.wesl");
        embedded_asset!(app, "shaders/surface_prepass_vertex.wesl");
        embedded_asset!(app, "shaders/far_depth.wesl");
        embedded_asset!(app, "shaders/far_screen.wesl");
        embedded_asset!(app, "shaders/glass.wesl");
        embedded_asset!(app, "shaders/flame.wesl");
        embedded_asset!(app, "shaders/sky.wesl");
        embedded_asset!(app, "shaders/water.wesl");
        embedded_asset!(app, "shaders/smoke.wesl");
        // Общая функция неба — модуль, который импортируют небо, море и дым.
        bevy::shader::load_shader_library!(app, "shaders/sky_common.wesl");
        // Узлы дальней земли — один код для предпрохода и основного прохода.
        bevy::shader::load_shader_library!(app, "shaders/far_land.wesl");
        bevy::shader::load_shader_library!(app, "shaders/far_air.wesl");
        app.add_plugins((crate::cloud_map::CloudMapPlugin, crate::mountain_map::MountainMapPlugin, crate::water_sky::WaterSkyPlugin));
        app.add_plugins((
            // Поверхности рисуются материалами видов с общей таблицей (`surface_table`).
            crate::surface_table::SurfaceTablePlugin,
            MaterialPlugin::<GlassMaterial>::default(),
            MaterialPlugin::<FlameMaterial>::default(),
            MaterialPlugin::<SkyMaterial>::default(),
            MaterialPlugin::<crate::sky::WaterMaterial>::default(),
            MaterialPlugin::<crate::smoke::SmokeMaterial>::default(),
        ))
        .add_observer(setup_camera)
        .add_systems(Startup, setup_environment)
        .add_systems(Update, (billboard_flames, flicker_lights, cull_far_lights, follow_sky, attach_sky_light))
        .add_systems(Update, log_fps.run_if(|| fps_log_path().is_some()));
        // Окно в фоне (снимки и замеры, `settings::background_run`): без фокуса Bevy урезает кадры
        // до 60 в секунду — для замера FPS не надо.
        if crate::settings::background_run() {
            use bevy::winit::{UpdateMode, WinitSettings};
            app.insert_resource(WinitSettings { focused_mode: UpdateMode::Continuous, unfocused_mode: UpdateMode::Continuous });
            // И Windows не делает окно активным сама (см. background_window.rs).
            crate::background_window::add(app);
        }
    }

    fn finish(&self, app: &mut App) {
        // Сжимать ли текстуры в BC7 — по видеокарте (устройство отрисовки к этому времени готово).
        crate::tex_compress::detect(app.world());
        // Фотоматериалы нужны раньше, чем уровень создаст свои материалы.
        let mut images = app.world_mut().resource_mut::<Assets<Image>>();
        let tex = load_surface_textures(&mut images);
        if tex.is_none() {
            warn!("Фотоматериалы не загружены — остаются процедурные поверхности");
        }
        let _ = SURFACE_TEXTURES.set(tex);
        // Дороги рисует земля по карте дорог (запекается за доли секунды).
        let roads = crate::level::roads::road_images();
        let (atlas, index) = (images.add(roads.atlas), images.add(roads.index));
        let _ = ROAD_TEXTURES.set((atlas, index, roads.params));
        // Шум поверхностей — готовой картинкой. Читается сэмплером фото (повтор и мипы), поэтому
        // только вместе с ними; `MRPG_SURF_NOISE=0` — считать в шейдере, как раньше (для замеров).
        let in_shader = std::env::var("MRPG_SURF_NOISE").is_ok_and(|v| v.trim() == "0");
        if surface_textures().is_some() && !in_shader {
            let _ = SURFACE_NOISE.set(images.add(crate::surface_noise::noise_image()));
        }
    }
}


// ---------- Камень, дерево, черепица и т. д. ----------

pub type SurfaceMaterial = ExtendedMaterial<StandardMaterial, SurfaceExt>;

/// Параметры поверхности (см. shaders/surface.wesl): процедурный узор + фотоматериал.
#[derive(Asset, AsBindGroup, Reflect, Debug, Clone, Default)]
#[bind_group_data(SurfaceKey)]
pub struct SurfaceExt {
    /// Второй цвет: шов кладки, волокна дерева, тёмная плитка и т. п.
    #[uniform(100)]
    pub color_b: Vec4,
    /// x — узор, y — масштаб, z — разброс цвета, w — сила рельефа.
    #[uniform(100)]
    pub params: Vec4,
    /// x — мох, y — грязь у земли, z — свечение (угли), w — запас.
    #[uniform(100)]
    pub params2: Vec4,
    /// Фотоматериал: x — слой на горизонтальных гранях (−1 — без фото), y — 1/метров на тайл,
    /// z — слой на вертикальных гранях, w — 1/метров на тайл для него.
    #[uniform(100)]
    pub photo: Vec4,
    /// rgb — средний линейный цвет слоя x, w — насколько перекрашивать фото в цвет материала (0..1).
    #[uniform(100)]
    pub photo_mean: Vec4,
    /// rgb — средний линейный цвет слоя z, w — сила рельефа нормалей фото.
    #[uniform(100)]
    pub photo_mean_b: Vec4,
    /// Варианты той же поверхности для разных построек (см. [`variant_layers`]): два слоя
    /// взамен слоя x и два взамен слоя z. Какой брать, говорит вершина (второй набор UV).
    #[uniform(100)]
    pub variants: Vec4,
    /// 1/метров на тайл для каждого из четырёх вариантов.
    #[uniform(100)]
    pub variant_inv: Vec4,
    /// Дальняя земля (`far_terrain.rs`): x — 0 обычная поверхность, 1 — вблизи (с фото),
    /// 2 — вдали (без фото); y — радиус купола неба; z — сколько уровней с фото; w (у любой
    /// земли) — 1, если дно на глубине закрывает вода ([`set_thick_sea`]).
    #[uniform(100)]
    pub far: Vec4,
    /// Прямоугольник старой карты (xmin, xmax, zmin, zmax): там ближе купола землю рисует карта.
    #[uniform(100)]
    pub far_rect: Vec4,
    /// Цвет фото (массив слоёв, sRGB).
    #[texture(101, dimension = "2d_array")]
    #[sampler(102)]
    pub albedo: Option<Handle<Image>>,
    /// Нормаль (RG) и шероховатость (B).
    #[texture(103, dimension = "2d_array")]
    pub nrm: Option<Handle<Image>>,
    /// Карта дорог (см. `level::roads`): атлас плиток и где какая плитка лежит.
    #[texture(104)]
    #[sampler(105)]
    pub road_atlas: Option<Handle<Image>>,
    #[texture(106, sample_type = "u_int")]
    pub road_index: Option<Handle<Image>>,
    /// Карты дальней земли (`far_terrain.rs`): нормаль; лес, складки рельефа и горизонт.
    #[texture(109)]
    #[sampler(111)]
    pub far_normal: Option<Handle<Image>>,
    #[texture(110)]
    pub far_data: Option<Handle<Image>>,
    /// Какой участок дальней земли где показан (для [`FarDraw::Screen`]).
    #[texture(112)]
    pub far_cells: Option<Handle<Image>>,
    /// Кто красит дальнюю землю.
    pub far_draw: FarDraw,
    /// Параметры карты дорог (`level::roads::RoadImages::params`).
    #[uniform(100)]
    pub road_a: Vec4,
    #[uniform(100)]
    pub road_b: Vec4,
}

/// Кто красит дальнюю землю (`far_terrain.rs`).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default, Reflect)]
pub enum FarDraw {
    /// Сам участок, как любой меш.
    #[default]
    Mesh,
    /// Участок оставляет только глубину (в предпроходе), а красит его лист [`FarDraw::Screen`].
    Depth,
    /// Лист во весь экран: раз на точку экрана, по глубине и картам участков (`far_point` в
    /// surface.wesl).
    Screen,
}

/// Какая ветка surface.wesl нужна материалу: шейдер собирается отдельным вариантом на каждую
/// (определения SURF_*), и в вариант попадает только своя ветка. Единый шейдер на все виды
/// поверхностей выходил в 135 тыс. инструкций на все 256 регистров: у драйвера AMD (RX 580)
/// его сборка не заканчивалась и съедала память, пока игра не падала, а где собирался — шёл
/// с одной волной на блок видеокарты (медленно). Вид считается из тех же полей, по которым
/// ветвится шейдер, поэтому картинка та же; поменяли поля — вид пересчитается.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub struct SurfaceKey {
    pub kind: SurfaceKind,
    /// Дальняя земля (`far.x` > 0,5): её свет, дымка и обрезка под старой картой.
    pub far: bool,
    /// Кто её красит.
    pub far_draw: FarDraw,
}

/// Узоры по развёртке (`uv_kind` в surface.wesl).
const UV_KINDS: [i32; 10] = [5, 6, 7, 8, 9, 12, 20, 21, 22, 33];

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub enum SurfaceKind {
    /// Процедурный узор (без фото или мозаика).
    #[default]
    Procedural,
    /// Узоры по развёртке без фото: знамя, вода, угли.
    Uv,
    /// Узоры по развёртке с фото: черепица, солома, брёвна, завеса, икона. Запасного рисунка без
    /// фото в этом варианте нет: он не исполнялся, но занимал регистры, и видеокарта вела вдвое
    /// меньше точек разом.
    UvPhoto,
    /// Металл с фото: железо, бронза, свинец, золото. Отдельно: остальным известно заранее, что они
    /// не металл, и света им считать меньше.
    Metal,
    /// Фотоматериал: кладка, штукатурка, дерево, плиты, полотно, ковёр.
    Photo,
    /// Гончарная посуда: фотоматериал со следами круга по развёртке. Отдельно от остальных: из-за
    /// развёртки стенам не хватало двух регистров до четвёртой волны.
    Pottery,
    /// Рельеф с фото у города (трава, земля, скала, дороги, берег, дно).
    Terrain,
    /// Дальняя земля вблизи: рельеф с фото и горы.
    FarNear,
    /// Дальняя земля вдали: средние цвета слоёв и горы.
    FarPlain,
}

impl SurfaceKind {
    /// Такую поверхность шейдер считает неметаллом, не глядя в таблицу (`metallic` в surface.wesl):
    /// когда это известно заранее, расчёту света нужно на девять чисел меньше.
    pub(crate) fn never_metal(self) -> bool {
        !matches!(self, Self::Procedural | Self::Uv | Self::Metal)
    }
}

impl From<&SurfaceExt> for SurfaceKey {
    fn from(m: &SurfaceExt) -> Self {
        // Ровно те же условия, что в surface.wesl (`uv_kind`, `photo_kind`, `surface.far.x`).
        let kind = (m.params.x + 0.5) as i32;
        let uv = UV_KINDS.contains(&kind);
        let photo = m.photo.x >= 0.0 && kind != 17;
        let far = m.far.x;
        let kind = if uv {
            match (photo, kind) {
                (false, _) => SurfaceKind::Uv,
                (true, 7) => SurfaceKind::Metal,
                (true, _) => SurfaceKind::UvPhoto,
            }
        } else if !photo {
            SurfaceKind::Procedural
        } else if kind == 32 {
            SurfaceKind::Pottery
        } else if kind != 19 {
            SurfaceKind::Photo
        } else if far < 0.5 {
            SurfaceKind::Terrain
        } else if far < 1.5 {
            SurfaceKind::FarNear
        } else {
            SurfaceKind::FarPlain
        };
        SurfaceKey { kind, far: far > 0.5, far_draw: m.far_draw }
    }
}

impl SurfaceKey {
    /// Определения для варианта surface.wesl.
    pub(crate) fn shader_defs(self) -> Vec<bevy::shader::ShaderDefVal> {
        let kind = match self.kind {
            SurfaceKind::Procedural => "SURF_PROC",
            SurfaceKind::Uv | SurfaceKind::UvPhoto | SurfaceKind::Metal => "SURF_UV",
            SurfaceKind::Photo | SurfaceKind::Pottery => "SURF_PHOTO",
            SurfaceKind::Terrain => "SURF_TERRAIN",
            SurfaceKind::FarNear => "SURF_FAR1",
            SurfaceKind::FarPlain => "SURF_FAR2",
        };
        let mut defs = vec!["SURF_SPLIT".into(), kind.into()];
        if matches!(self.kind, SurfaceKind::UvPhoto | SurfaceKind::Metal) {
            defs.push("SURF_UV_PHOTO".into());
        }
        if self.kind == SurfaceKind::Metal {
            defs.push("SURF_METAL".into());
        }
        if self.kind == SurfaceKind::Pottery {
            defs.push("SURF_POT".into());
        }
        if self.far {
            defs.push("SURF_FARX".into());
        } else {
            // Светом Bevy освещена каждая точка такой поверхности, и тень солнца для свечения дымки
            // уже прочитана: вторая выборка в шейдере не нужна.
            defs.push("FOG_SHADOW_FROM_LIGHT".into());
        }
        if self.far_draw == FarDraw::Screen {
            defs.push("SURF_SCREEN".into());
        }
        // Для замеров: читать и проекции фото с нулевым весом, как раньше (см. `SKIP_ZERO`).
        static ALL_PROJ: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if *ALL_PROJ.get_or_init(|| std::env::var("MRPG_SURF_ALL").is_ok_and(|v| v.trim() == "1")) {
            defs.push("SURF_ALL_PROJ".into());
        }
        // Для замеров: `MRPG_SURF_PROBE=1` — поверхности без узора (ровный серый, свет тот же):
        // сколько основного прохода стоит сам узор.
        static PROBE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if *PROBE.get_or_init(|| std::env::var("MRPG_SURF_PROBE").is_ok_and(|v| v.trim() == "1")) {
            defs.push("SURF_PROBE".into());
        }
        defs
    }
}

impl MaterialExtension for SurfaceExt {
    fn vertex_shader() -> ShaderRef {
        "embedded://medieval_rpg/shaders/surface_vertex.wesl".into()
    }
    fn prepass_vertex_shader() -> ShaderRef {
        "embedded://medieval_rpg/shaders/surface_prepass_vertex.wesl".into()
    }
    fn fragment_shader() -> ShaderRef {
        "embedded://medieval_rpg/shaders/surface.wesl".into()
    }
    fn specialize(
        _pipeline: &bevy::pbr::MaterialExtensionPipeline,
        descriptor: &mut bevy::render::render_resource::RenderPipelineDescriptor,
        _layout: &bevy::mesh::MeshVertexBufferLayoutRef,
        key: bevy::pbr::MaterialExtensionKey<Self>,
    ) -> Result<(), bevy::render::render_resource::SpecializedMeshPipelineError> {
        // Только основной проход: в предпроходе и тенях фрагментный шейдер свой, Bevy.
        if let Some(fragment) = descriptor.fragment.as_mut()
            && !fragment.shader_defs.iter().any(|d| matches!(d, bevy::shader::ShaderDefVal::Bool(name, true) if name == "PREPASS_PIPELINE"))
        {
            fragment.shader_defs.extend(key.bind_group_data.shader_defs());
            // По имени вариант видно в отчёте драйвера (`MRPG_SHADER_INFO`, vendor/wgpu-core) и в отладчике.
            let told = |name: &str| name.starts_with("SURF_") || ["VERTEX_COLORS", "VERTEX_UVS_B", "VISIBILITY_RANGE_DITHER", "MAY_DISCARD"].contains(&name);
            let defs: Vec<&str> = fragment
                .shader_defs
                .iter()
                .filter_map(|d| match d {
                    bevy::shader::ShaderDefVal::Bool(name, true) if told(name) => Some(&**name),
                    _ => None,
                })
                .collect();
            descriptor.label = Some(format!("surface {}", defs.join(" ")).into());
        }
        Ok(())
    }
}

// Номера узоров в шейдере.
const P_ASHLAR: f32 = 0.0;
const P_FLAGSTONE: f32 = 1.0;
const P_WOOD: f32 = 2.0;
const P_COBBLE: f32 = 3.0;
const P_GRASS: f32 = 4.0;
const P_CLOTH: f32 = 5.0;
const P_SLATE: f32 = 6.0;
const P_METAL: f32 = 7.0;
const P_WATER: f32 = 8.0;
const P_COALS: f32 = 9.0;
const P_LEAVES: f32 = 10.0;
const P_RUBBLE: f32 = 11.0;
const P_TILE: f32 = 12.0;
const P_PLASTER: f32 = 13.0;
const P_BRICK: f32 = 14.0;
const P_MIXTUM: f32 = 15.0;
const P_MARBLE: f32 = 16.0;
const P_MOSAIC: f32 = 17.0;
const P_EARTH: f32 = 18.0;
const P_TERRAIN: f32 = 19.0;
const P_THATCH: f32 = 20.0;
const P_LOG: f32 = 21.0;
const P_VELUM: f32 = 22.0;
const P_PLAIN: f32 = 30.0;
/// Полотно навесов: фото льна + полосы сшитых кусков, выгоревший верх, пятна.
const P_CANVAS: f32 = 31.0;
/// Гончарная посуда: фото глины + кольца гончарного круга, облака обжига, тон сосуда.
const P_CERAMIC: f32 = 32.0;
/// Икона: картина из слоя фото по UV 0..1, без тайлинга и перекраски.
const P_ICON: f32 = 33.0;
/// Тканый ковёр: фото переплетения + узор килима (каймы, зигзаг, ромбы), см. surface.wesl.
const P_RUG: f32 = 34.0;

fn lin(c: Color) -> Vec4 {
    let l = c.to_linear();
    Vec4::new(l.red, l.green, l.blue, 1.0)
}

/// Материал для каждого типа поверхности уровня.
pub fn surface_material(mat: Mat) -> SurfaceMaterial {
    // (основной цвет, второй цвет, узор, масштаб, разброс, рельеф, шероховатость, металл, мох, грязь, свечение)
    let (a, b, pattern, scale, var, bump, rough, metal, moss, grime, glow) = match mat {
        Mat::Grass => (Color::srgb(0.15, 0.21, 0.125), Color::srgb(0.24, 0.26, 0.15), P_GRASS, 1.0, 0.5, 0.4, 0.95, 0.0, 0.0, 0.0, 0.0),
        Mat::Cobble => (Color::srgb(0.36, 0.34, 0.32), Color::srgb(0.12, 0.11, 0.10), P_COBBLE, 1.0, 0.35, 1.0, 0.85, 0.0, 0.35, 0.0, 0.0),
        Mat::Stone => (Color::srgb(0.52, 0.51, 0.49), Color::srgb(0.22, 0.21, 0.20), P_ASHLAR, 0.8, 0.25, 1.0, 0.88, 0.0, 0.5, 0.6, 0.0),
        Mat::DarkStone => (Color::srgb(0.38, 0.37, 0.38), Color::srgb(0.14, 0.13, 0.14), P_ASHLAR, 0.9, 0.25, 1.0, 0.85, 0.0, 0.4, 0.6, 0.0),
        Mat::Floor => (Color::srgb(0.42, 0.38, 0.34), Color::srgb(0.16, 0.14, 0.13), P_FLAGSTONE, 1.0, 0.3, 0.8, 0.55, 0.0, 0.0, 0.2, 0.0),
        Mat::Wood => (Color::srgb(0.27, 0.19, 0.12), Color::srgb(0.15, 0.10, 0.06), P_WOOD, 1.0, 0.35, 0.6, 0.75, 0.0, 0.0, 0.0, 0.0),
        Mat::GateOak => (Color::srgb(0.3, 0.24, 0.19), Color::srgb(0.15, 0.11, 0.08), P_WOOD, 1.0, 0.25, 0.6, 0.8, 0.0, 0.0, 0.25, 0.0),
        Mat::Banner => (Color::srgb(0.50, 0.04, 0.05), Color::srgb(0.85, 0.62, 0.20), P_CLOTH, 1.0, 0.2, 0.3, 0.9, 0.0, 0.0, 0.0, 0.0),
        Mat::Gold => (Color::srgb(0.90, 0.68, 0.30), Color::srgb(0.55, 0.38, 0.12), P_METAL, 1.0, 0.2, 0.3, 0.3, 1.0, 0.0, 0.0, 0.0),
        Mat::Trim => (Color::srgb(0.62, 0.58, 0.52), Color::srgb(0.30, 0.28, 0.25), P_ASHLAR, 1.6, 0.15, 0.5, 0.8, 0.0, 0.3, 0.4, 0.0),
        Mat::Roof => (Color::srgb(0.20, 0.22, 0.27), Color::srgb(0.08, 0.09, 0.11), P_SLATE, 1.0, 0.3, 1.0, 0.6, 0.0, 0.25, 0.0, 0.0),
        Mat::Iron => (Color::srgb(0.22, 0.21, 0.20), Color::srgb(0.35, 0.20, 0.12), P_METAL, 1.0, 0.3, 0.3, 0.45, 0.9, 0.0, 0.0, 0.0),
        Mat::Lead => (Color::srgb(0.36, 0.35, 0.34), Color::srgb(0.3, 0.29, 0.28), P_METAL, 1.0, 0.25, 0.3, 0.75, 0.1, 0.0, 0.0, 0.0),
        Mat::Coals => (Color::srgb(0.08, 0.05, 0.04), Color::srgb(1.0, 0.35, 0.08), P_COALS, 1.0, 0.5, 0.5, 0.9, 0.0, 0.0, 0.0, 6.0),
        Mat::Water => (Color::srgb(0.06, 0.13, 0.16), Color::srgb(0.10, 0.2, 0.22), P_WATER, 1.0, 0.0, 0.3, 0.05, 0.0, 0.0, 0.0, 0.0),
        Mat::Leaves => (Color::srgb(0.07, 0.15, 0.07), Color::srgb(0.16, 0.24, 0.09), P_LEAVES, 1.0, 0.4, 1.0, 0.9, 0.0, 0.0, 0.0, 0.0),
        Mat::Paving => (Color::srgb(0.54, 0.50, 0.42), Color::srgb(0.30, 0.27, 0.23), P_FLAGSTONE, 0.8, 0.3, 0.9, 0.8, 0.0, 0.1, 0.0, 0.0),
        Mat::Limestone => (Color::srgb(0.70, 0.64, 0.52), Color::srgb(0.42, 0.38, 0.31), P_ASHLAR, 0.62, 0.22, 1.0, 0.9, 0.0, 0.25, 0.55, 0.0),
        Mat::Rubble => (Color::srgb(0.62, 0.57, 0.47), Color::srgb(0.55, 0.50, 0.42), P_RUBBLE, 1.0, 0.35, 1.2, 0.92, 0.0, 0.15, 0.6, 0.0),
        Mat::Plaster => (Color::srgb(0.86, 0.83, 0.76), Color::srgb(0.66, 0.60, 0.50), P_PLASTER, 1.0, 0.18, 0.3, 0.9, 0.0, 0.05, 0.8, 0.0),
        Mat::Tile => (Color::srgb(0.54, 0.30, 0.2), Color::srgb(0.30, 0.15, 0.09), P_TILE, 1.0, 0.25, 1.2, 0.7, 0.0, 0.35, 0.0, 0.0),
        Mat::Brick => (Color::srgb(0.55, 0.25, 0.14), Color::srgb(0.68, 0.63, 0.55), P_BRICK, 1.0, 0.25, 0.8, 0.9, 0.0, 0.0, 0.5, 0.0),
        Mat::OpusMixtum => (Color::srgb(0.68, 0.63, 0.53), Color::srgb(0.62, 0.58, 0.50), P_MIXTUM, 1.0, 0.25, 1.0, 0.9, 0.0, 0.1, 0.55, 0.0),
        Mat::Marble => (Color::srgb(0.88, 0.87, 0.84), Color::srgb(0.52, 0.55, 0.60), P_MARBLE, 1.0, 0.1, 0.25, 0.3, 0.0, 0.0, 0.2, 0.0),
        // Пол зала: свой мрамор из Blender уже нужного тона; без грязи у земли (пол в доме метут).
        Mat::HallFloor => (Color::srgb(0.68, 0.66, 0.62), Color::srgb(0.4, 0.42, 0.45), P_MARBLE, 1.0, 0.08, 0.3, 0.35, 0.0, 0.0, 0.0, 0.0),
        Mat::Velum => (Color::srgb(0.46, 0.24, 0.19), Color::srgb(0.3, 0.1, 0.07), P_VELUM, 1.0, 0.15, 0.3, 0.95, 0.0, 0.0, 0.0, 0.0),
        Mat::Mosaic => (Color::srgb(0.85, 0.80, 0.70), Color::srgb(0.58, 0.18, 0.12), P_MOSAIC, 1.0, 0.1, 0.4, 0.55, 0.0, 0.0, 0.0, 0.0),
        Mat::Earth => (Color::srgb(0.48, 0.41, 0.32), Color::srgb(0.66, 0.62, 0.55), P_EARTH, 1.0, 0.3, 0.7, 0.95, 0.0, 0.0, 0.0, 0.0),
        Mat::Tilled => (Color::srgb(0.22, 0.16, 0.11), Color::srgb(0.36, 0.29, 0.21), P_PLAIN, 1.0, 0.35, 0.9, 0.97, 0.0, 0.0, 0.0, 0.0),
        Mat::Terrain => (Color::srgb(0.26, 0.31, 0.215), Color::srgb(0.60, 0.57, 0.50), P_TERRAIN, 1.0, 0.3, 0.8, 0.95, 0.0, 0.0, 0.0, 0.0),
        Mat::Signinum => (Color::srgb(0.68, 0.45, 0.38), Color::srgb(0.50, 0.33, 0.28), P_PLASTER, 1.6, 0.25, 0.4, 0.8, 0.0, 0.1, 0.6, 0.0),
        Mat::Canvas => (Color::srgb(0.5, 0.44, 0.34), Color::srgb(0.44, 0.39, 0.3), P_CANVAS, 1.0, 0.15, 0.2, 0.95, 0.0, 0.0, 0.0, 0.0),
        Mat::Sacking => (Color::srgb(0.5, 0.4, 0.27), Color::srgb(0.32, 0.25, 0.16), P_PLAIN, 1.0, 0.2, 0.35, 1.0, 0.0, 0.0, 0.45, 0.0),
        Mat::Rope => (Color::srgb(0.46, 0.38, 0.26), Color::srgb(0.3, 0.24, 0.15), P_PLAIN, 1.0, 0.25, 0.5, 1.0, 0.0, 0.0, 0.3, 0.0),
        Mat::Icon => (Color::srgb(0.5, 0.36, 0.22), Color::srgb(0.3, 0.2, 0.12), P_ICON, 1.0, 0.0, 0.3, 0.55, 0.0, 0.0, 0.0, 0.0),
        Mat::Felt => (Color::srgb(0.52, 0.47, 0.4), Color::srgb(0.36, 0.31, 0.26), P_PLAIN, 1.0, 0.25, 0.4, 1.0, 0.0, 0.0, 0.4, 0.0),
        // Шерсть, крашенная мареной (ковры, покрывала) и вайдой (покрывала, занавеси).
        Mat::Rug => (Color::srgb(0.5, 0.17, 0.12), Color::srgb(0.32, 0.1, 0.07), P_RUG, 1.0, 0.3, 0.4, 1.0, 0.0, 0.0, 0.3, 0.0),
        Mat::Cloth => (Color::srgb(0.27, 0.31, 0.41), Color::srgb(0.16, 0.19, 0.27), P_PLAIN, 1.0, 0.25, 0.3, 1.0, 0.0, 0.0, 0.2, 0.0),
        // Солома и камыш: стебли по развёртке вниз по скату (раньше — узор досок, кровли выглядели дощатыми).
        Mat::Thatch => (Color::srgb(0.5, 0.43, 0.31), Color::srgb(0.3, 0.24, 0.14), P_THATCH, 1.0, 0.4, 1.0, 1.0, 0.0, 0.3, 0.0, 0.0),
        Mat::Ceramic => (Color::srgb(0.63, 0.43, 0.31), Color::srgb(0.5, 0.32, 0.22), P_CERAMIC, 1.0, 0.2, 0.15, 0.85, 0.0, 0.0, 0.3, 0.0),
        Mat::Bronze => (Color::srgb(0.55, 0.40, 0.22), Color::srgb(0.25, 0.42, 0.33), P_METAL, 1.0, 0.25, 0.3, 0.4, 0.9, 0.0, 0.0, 0.0),
        Mat::Conifer => (Color::srgb(0.08, 0.15, 0.10), Color::srgb(0.12, 0.2, 0.12), P_LEAVES, 1.6, 0.35, 1.0, 0.9, 0.0, 0.0, 0.0, 0.0),
        Mat::HerbGreen => (Color::srgb(0.16, 0.30, 0.10), Color::srgb(0.25, 0.36, 0.14), P_LEAVES, 3.0, 0.35, 0.6, 0.85, 0.0, 0.0, 0.0, 0.0),
        Mat::HerbSilver => (Color::srgb(0.42, 0.48, 0.40), Color::srgb(0.55, 0.58, 0.50), P_LEAVES, 3.0, 0.25, 0.6, 0.9, 0.0, 0.0, 0.0, 0.0),
        Mat::PetalYellow => (Color::srgb(0.95, 0.75, 0.10), Color::srgb(0.8, 0.6, 0.1), P_PLAIN, 1.0, 0.1, 0.0, 0.7, 0.0, 0.0, 0.0, 0.0),
        Mat::PetalPurple => (Color::srgb(0.50, 0.30, 0.65), Color::srgb(0.4, 0.2, 0.5), P_PLAIN, 1.0, 0.1, 0.0, 0.7, 0.0, 0.0, 0.0, 0.0),
        Mat::PetalWhite => (Color::srgb(0.92, 0.90, 0.84), Color::srgb(0.8, 0.8, 0.7), P_PLAIN, 1.0, 0.1, 0.0, 0.7, 0.0, 0.0, 0.0, 0.0),
        Mat::PetalRed => (Color::srgb(0.80, 0.08, 0.05), Color::srgb(0.6, 0.05, 0.03), P_PLAIN, 1.0, 0.1, 0.0, 0.7, 0.0, 0.0, 0.0, 0.0),
        Mat::PetalPink => (Color::srgb(0.85, 0.50, 0.65), Color::srgb(0.7, 0.4, 0.5), P_PLAIN, 1.0, 0.1, 0.0, 0.7, 0.0, 0.0, 0.0, 0.0),
        Mat::Leather => (Color::srgb(0.36, 0.22, 0.13), Color::srgb(0.22, 0.13, 0.07), P_PLAIN, 1.0, 0.3, 0.5, 0.65, 0.0, 0.0, 0.3, 0.0),
        Mat::Bread => (Color::srgb(0.70, 0.45, 0.20), Color::srgb(0.48, 0.28, 0.11), P_PLAIN, 1.0, 0.3, 0.5, 0.9, 0.0, 0.0, 0.0, 0.0),
        Mat::Glass => (Color::srgb(0.42, 0.55, 0.46), Color::srgb(0.30, 0.44, 0.38), P_PLAIN, 1.0, 0.1, 0.05, 0.08, 0.0, 0.0, 0.0, 0.0),
        // Красная охра по штукатурке (цоколь и полосы в горнице).
        Mat::Ochre => (Color::srgb(0.55, 0.22, 0.13), Color::srgb(0.40, 0.15, 0.09), P_PLASTER, 1.0, 0.2, 0.3, 0.9, 0.0, 0.05, 0.5, 0.0),
        Mat::Bedrock => (Color::srgb(0.34, 0.3, 0.25), Color::srgb(0.2, 0.18, 0.15), P_RUBBLE, 1.0, 0.3, 1.2, 0.92, 0.0, 0.2, 0.5, 0.0),
        Mat::Limonite => (Color::srgb(0.33, 0.2, 0.1), Color::srgb(0.2, 0.11, 0.06), P_RUBBLE, 1.0, 0.35, 1.2, 0.9, 0.0, 0.0, 0.3, 0.0),
        Mat::Soot => (Color::srgb(0.075, 0.068, 0.062), Color::srgb(0.03, 0.03, 0.03), P_EARTH, 1.0, 0.3, 0.7, 0.95, 0.0, 0.0, 0.0, 0.0),
        Mat::Shingle => (Color::srgb(0.52, 0.48, 0.4), Color::srgb(0.4, 0.37, 0.31), P_EARTH, 1.0, 0.3, 0.8, 0.9, 0.0, 0.0, 0.0, 0.0),
        // Окорённое бревно: серо-бурое, обветренное; второй цвет — светлый торец.
        Mat::Timber => (Color::srgb(0.4, 0.34, 0.27), Color::srgb(0.5, 0.42, 0.31), P_LOG, 1.0, 0.35, 0.8, 0.85, 0.0, 0.0, 0.0, 0.0),
        Mat::Wicker => (Color::srgb(0.5, 0.39, 0.24), Color::srgb(0.3, 0.22, 0.13), P_PLAIN, 1.0, 0.3, 0.9, 0.9, 0.0, 0.0, 0.2, 0.0),
        Mat::Limewash => (Color::srgb(0.9, 0.88, 0.82), Color::srgb(0.7, 0.66, 0.58), P_PLASTER, 1.0, 0.14, 0.3, 0.9, 0.0, 0.03, 0.7, 0.0),
        Mat::PlasterOchre => (Color::srgb(0.8, 0.68, 0.48), Color::srgb(0.62, 0.5, 0.32), P_PLASTER, 1.0, 0.18, 0.3, 0.9, 0.0, 0.03, 0.75, 0.0),
        Mat::PlasterRose => (Color::srgb(0.8, 0.6, 0.5), Color::srgb(0.6, 0.42, 0.34), P_PLASTER, 1.0, 0.18, 0.3, 0.9, 0.0, 0.03, 0.75, 0.0),
        // Пергамент: тёплый кремовый, матовый, с лёгкой неровностью выделки.
        Mat::Parchment => (Color::srgb(0.80, 0.72, 0.55), Color::srgb(0.66, 0.57, 0.41), P_PLAIN, 1.0, 0.18, 0.15, 0.85, 0.0, 0.0, 0.15, 0.0),
    };
    let photo = photo_layers(mat);
    let tex = surface_textures();
    let roads = ROAD_TEXTURES.get();
    // Слой, файла которого не нашлось, выключает фото только у своих материалов. Рельеф
    // вдобавок берёт почву и гальку по номерам прямо в шейдере.
    let extra_ok = mat != Mat::Terrain || (photo_layer_ok(crate::surface_layers::L_SOIL) && photo_layer_ok(crate::surface_layers::L_GRAVEL));
    let has_photo = tex.is_some() && extra_ok && photo.is_some_and(|(top, side, ..)| photo_layer_ok(top) && photo_layer_ok(side));
    let (top, side, tint, relief) = photo.unwrap_or((0, 0, 0.0, 0.0));
    let layer = |l: u32| &crate::surface_layers::LAYERS[l as usize];
    // Доски на фото шириной 0,8 м — для дверей, ящиков и мостков это бревно, а не доска:
    // рисунок мельче, доска ~0,45 м.
    let photo_zoom = if mat == Mat::Wood { 1.7 } else { 1.0 };
    let mean = |l: u32| Vec3::from_array(layer(l).mean);
    let (vt, vs) = (variant_layers(top), variant_layers(side));
    let inv = |l: u32| photo_zoom / layer(l).meters;
    ExtendedMaterial {
        base: StandardMaterial { base_color: a, perceptual_roughness: rough, metallic: metal, reflectance: 0.4, ..default() },
        extension: SurfaceExt {
            color_b: lin(b).truncate().extend(wet_capacity(mat)),
            params: Vec4::new(pattern, scale, var, bump),
            params2: Vec4::new(moss, grime, glow, 0.0),
            photo: if has_photo { Vec4::new(top as f32, photo_zoom / layer(top).meters, side as f32, photo_zoom / layer(side).meters) } else { Vec4::new(-1.0, 1.0, -1.0, 1.0) },
            // Воде вместо фото передаём солнце (для отражений неба и солнечной дорожки) и «день».
            photo_mean: if mat == Mat::Water { mood().sun.normalize().extend(0.0) } else { mean(top).extend(tint) },
            photo_mean_b: if mat == Mat::Water { Vec4::new(if mood().day { 1.0 } else { 0.0 }, 0.0, 0.0, 0.0) } else { mean(side).extend(relief) },
            variants: Vec4::new(vt[0] as f32, vt[1] as f32, vs[0] as f32, vs[1] as f32),
            variant_inv: Vec4::new(inv(vt[0]), inv(vt[1]), inv(vs[0]), inv(vs[1])),
            far: Vec4::W * if mat == Mat::Terrain && THICK_SEA.load(Ordering::Relaxed) { 1.0 } else { 0.0 },
            far_rect: Vec4::ZERO,
            albedo: tex.map(|t| t.0.clone()),
            nrm: tex.map(|t| t.1.clone()),
            road_atlas: roads.map(|r| r.0.clone()),
            road_index: roads.map(|r| r.1.clone()),
            far_normal: None,
            far_data: None,
            far_cells: None,
            far_draw: FarDraw::Mesh,
            road_a: roads.map_or(Vec4::new(1.0e6, 1.0e6, 1.0, 1.0), |r| r.2[0]),
            road_b: roads.map_or(Vec4::ONE, |r| r.2[1]),
        },
    }
}

/// Гасит ли море свет дна в своей толще: подробная вода — да, простая — прозрачный слой.
static THICK_SEA: AtomicBool = AtomicBool::new(false);

/// Качество воды сменилось: дно, которого не видно сквозь подробную, шейдер земли не считает
/// (`drowned` в surface.wesl). `MRPG_SEA_SKIP=0` — считать, как раньше (сравнить картинку и замеры).
pub fn set_thick_sea(on: bool, mats: &mut Assets<SurfaceMaterial>) {
    let on = on && !std::env::var("MRPG_SEA_SKIP").is_ok_and(|v| v.trim() == "0");
    if THICK_SEA.swap(on, Ordering::Relaxed) == on {
        return;
    }
    let land: Vec<_> = mats.iter().filter(|(_, m)| m.extension.params.x == P_TERRAIN).map(|(id, _)| id).collect();
    for id in land {
        if let Some(mut m) = mats.get_mut(id) {
            m.extension.far.w = if on { 1.0 } else { 0.0 };
        }
    }
}

/// Насколько материал мокнет под дождём (0 — внутри домов или не меняется: ткань, металл, листья).
fn wet_capacity(mat: Mat) -> f32 {
    match mat {
        Mat::Paving | Mat::Cobble => 1.0,
        Mat::Earth | Mat::Tilled => 0.9,
        Mat::Tile | Mat::Roof => 0.8,
        Mat::Terrain => 0.7,
        Mat::Marble => 0.6,
        Mat::Limestone | Mat::Stone | Mat::DarkStone | Mat::Rubble | Mat::Trim | Mat::OpusMixtum | Mat::Brick => 0.5,
        Mat::Grass | Mat::Wood | Mat::Timber | Mat::Thatch | Mat::GateOak => 0.45,
        Mat::Plaster | Mat::Signinum | Mat::Limewash | Mat::PlasterOchre | Mat::PlasterRose => 0.3,
        _ => 0.0,
    }
}

/// Порядок материалов на совпадающих гранях (штукатурка поверх кладки, ковёр поверх ткани,
/// мостовая поверх бутового основания…). Уровень собран из коробок, и у многих
/// разные материалы лежат в одной плоскости: без сдвига глубины они «дерутся» за пиксель,
/// а с дрожанием кадра TAA это видно как мерцание. Возвращает сдвиг грани по нормали в метрах.
pub fn depth_rank(mat: Mat) -> f32 {
    let rank = match mat {
        // Полотно навесов и мешков — поверх крашеной ткани (они лежали в одной плоскости).
        Mat::Canvas | Mat::Sacking => 17,
        Mat::Rug | Mat::Banner | Mat::Velum | Mat::Icon => 16,
        // Войлок на ткани, ткань на остальном.
        Mat::Felt => 15,
        Mat::Cloth => 14,
        Mat::Water | Mat::Coals => 13,
        Mat::Mosaic | Mat::Signinum => 12,
        Mat::Ceramic | Mat::Bronze | Mat::Iron | Mat::Gold | Mat::Glass | Mat::Bread | Mat::Leather | Mat::Wicker | Mat::Parchment => 11,
        Mat::Ochre | Mat::Paving | Mat::Floor | Mat::Cobble => 10,
        Mat::Plaster | Mat::Trim | Mat::Limewash | Mat::PlasterOchre | Mat::PlasterRose => 9,
        // Брус поверх доски.
        Mat::Timber => 8,
        Mat::Wood | Mat::GateOak => 7,
        // Черепица — над кладкой фронтонов (кромка кровли ложилась на фронтон).
        Mat::Tile | Mat::Roof | Mat::Marble | Mat::HallFloor => 6,
        Mat::OpusMixtum | Mat::Brick => 5,
        Mat::Limestone | Mat::Stone | Mat::DarkStone => 4,
        // Бут под соломой; солома выше нуля: подстилка на полу и кожаные вещи на ней иначе совпадали.
        Mat::Rubble => 3,
        Mat::Thatch => 2,
        // Сажа на земле.
        Mat::Soot => 1,
        _ => 0,
    };
    rank as f32 * RANK_STEP
}

/// Сдвиг по нормали за ступень ранга материала, м: незаметно глазу, но глубины уже не совпадают.
/// Больше, чем дают все варианты одного материала ([`VARIANT_STEP`] × 8 = 1,04 мм), с запасом.
pub const RANK_STEP: f32 = 0.0012;

/// Сдвигает вершины меша по их нормалям на `dist` метров.
/// Варианты текстуры одного материала (соседние дома с разной кладкой, черепицей) тоже
/// разводятся — на [`VARIANT_STEP`] за номер варианта, меньше шага между материалами: там,
/// где стены двух домов совпали, одна всегда поверх другой, а не рябью попеременно.
pub fn push_along_normals(mesh: &mut Mesh, dist: f32) {
    use bevy::mesh::VertexAttributeValues as V;
    let variants: Option<Vec<f32>> = match mesh.attribute(Mesh::ATTRIBUTE_UV_1) {
        Some(V::Float32x2(v)) => Some(v.iter().map(|uv| uv[0]).collect()),
        _ => None,
    };
    if dist == 0.0 && variants.is_none() {
        return;
    }
    let Some(V::Float32x3(normals)) = mesh.attribute(Mesh::ATTRIBUTE_NORMAL).cloned() else { return };
    let Some(V::Float32x3(pos)) = mesh.attribute_mut(Mesh::ATTRIBUTE_POSITION) else { return };
    // Сдвиг каждой вершины по своей нормали раздвигал грани коробки на углах: по рёбрам
    // шкафов, ящиков, станка светились щели в 1 см (видно стену за ними). В точке, где сходятся
    // грани с разными нормалями, вершины сдвигаются на сумму этих нормалей: каждая грань уходит
    // на `dist` вдоль своей нормали, а углы остаются сшитыми.
    let key = |p: &[f32; 3]| [(p[0] * 2000.0).round() as i32, (p[1] * 2000.0).round() as i32, (p[2] * 2000.0).round() as i32];
    let mut at: std::collections::HashMap<[i32; 3], Vec<Vec3>> = std::collections::HashMap::with_capacity(pos.len() / 2);
    for (p, n) in pos.iter().zip(&normals) {
        let n = Vec3::from_array(*n);
        let list = at.entry(key(p)).or_default();
        if list.len() < 6 && !list.iter().any(|m| m.dot(n) > 0.995) {
            list.push(n);
        }
    }
    for (k, (p, n)) in pos.iter_mut().zip(&normals).enumerate() {
        let list = &at[&key(p)];
        // Сумма разных нормалей — для углов коробки; гладкая поверхность (одна нормаль) и
        // встречные грани (нормали гасят друг друга) сдвигаются по своей нормали.
        // Направление — сумма нормалей, длина — чтобы каждая грань ушла не меньше чем на `dist`
        // (у угла коробки это ровно (1,1,1)). Острые вершины (конусы, встречные грани) — как раньше.
        let dir = list.iter().copied().sum::<Vec3>().normalize_or_zero();
        let min_dot = list.iter().map(|m| m.dot(dir)).fold(f32::MAX, f32::min);
        let off = if list.len() > 1 && min_dot > 0.55 { dir / min_dot } else { Vec3::from_array(*n) };
        let v = variants.as_ref().map_or(0.0, |v| v[k] * VARIANT_STEP);
        for i in 0..3 {
            p[i] += off[i] * dist + n[i] * v;
        }
    }
}

/// Сдвиг грани по нормали за номер варианта текстуры, м (вариантов до 9: 1,04 мм < [`RANK_STEP`]).
pub const VARIANT_STEP: f32 = 0.00013;

/// Сдвиг вершин варианта `variant` (для аудита мерцания, как в [`push_along_normals`]).
pub fn variant_push(variant: u8) -> f32 {
    variant as f32 * VARIANT_STEP
}

/// Какие фотослои берёт материал: (горизонтальные грани, вертикальные, перекраска 0..1, сила нормалей).
/// `None` — остаётся чисто процедурным (мозаика, листва, вода, угли, знамёна, лепестки).
pub(crate) fn photo_layers(mat: Mat) -> Option<(u32, u32, f32, f32)> {
    use crate::surface_layers::*;
    Some(match mat {
        Mat::DarkStone => (L_ASHLAR, L_ASHLAR, 0.85, 1.0),
        // Местный известняк Херсонеса — тёплый серо-бежевый: оставляем фото почти как есть.
        Mat::Stone | Mat::Trim => (L_ASHLAR, L_ASHLAR, 0.5, 1.0),
        Mat::Limestone => (L_ASHLAR, L_ASHLAR, 0.75, 1.0),
        Mat::Floor => (L_FLAGSTONE, L_ASHLAR, 0.8, 0.8),
        Mat::Paving => (L_FLAGSTONE, L_ASHLAR, 0.6, 0.9),
        Mat::Cobble => (L_COBBLE, L_ASHLAR, 0.5, 1.0),
        Mat::Grass => (L_GRASS, L_SOIL, 0.55, 0.8),
        Mat::Rubble => (L_RUBBLE, L_RUBBLE, 0.6, 1.0),
        Mat::Plaster => (L_PLASTER, L_PLASTER, 0.9, 0.6),
        Mat::Signinum => (L_PLASTER, L_PLASTER, 1.0, 0.5),
        Mat::Brick => (L_BRICK, L_BRICK, 0.5, 1.0),
        Mat::OpusMixtum => (L_ASHLAR, L_BRICK, 0.7, 1.0),
        Mat::Marble => (L_MARBLE, L_MARBLE, 0.6, 0.4),
        Mat::HallFloor => (L_HALLFLOOR, L_HALLFLOOR, 0.3, 1.0),
        Mat::Velum => (L_VELUM, L_VELUM, 0.0, 0.9),
        Mat::Earth => (L_EARTH, L_EARTH, 0.6, 0.9),
        Mat::Tilled => (L_SOIL, L_SOIL, 0.8, 1.0),
        Mat::Terrain => (L_GRASS, L_ROCK, 0.5, 1.0),
        Mat::Wood => (L_WOOD, L_WOOD, 0.85, 0.9),
        // Створки ворот (своя текстура из Blender: доски, гвозди, ржавчина) — тон уже нужный.
        Mat::GateOak => (L_GATE, L_GATE, 0.15, 1.0),
        // Своя черепица (запечена в Blender) уже нужного тона — перекрашиваем слегка.
        Mat::Tile => (L_ROOF, L_ROOF, 0.15, 1.0),
        // Своя солома (тоже из Blender): пучки разного оттенка, перекрашиваем умеренно.
        // Солома под солнцем и дождями сереет: перекраска сильнее, к серо-бурому тону старой кровли.
        Mat::Thatch => (L_THATCH, L_THATCH, 0.6, 1.0),
        // Кованое железо: тёмное, но ржавчина и окалина со скана видны.
        Mat::Iron => (L_IRON, L_IRON, 0.6, 0.8),
        Mat::Lead => (L_IRON, L_IRON, 0.9, 0.6),
        Mat::Bronze => (L_BRONZE, L_BRONZE, 0.5, 0.6),
        Mat::Gold => (L_GOLD, L_GOLD, 0.4, 0.5),
        Mat::Cloth => (L_WOOL, L_WOOL, 1.0, 0.7),
        // Утварь и убранство: глина, кожа, лён, войлок, ковёр, плетёнка — свои фото.
        Mat::Canvas => (L_LINEN, L_LINEN, 1.0, 0.8),
        Mat::Felt => (L_FELT, L_FELT, 1.0, 0.8),
        Mat::Sacking => (L_HESSIAN, L_HESSIAN, 0.6, 1.0),
        Mat::Icon => (L_ICON, L_ICON, 0.0, 0.5),
        Mat::Rope => (L_HESSIAN, L_HESSIAN, 1.0, 1.0),
        Mat::Rug => (L_RUG, L_RUG, 0.6, 0.8),
        Mat::Ceramic => (L_CERAMIC, L_CERAMIC, 0.75, 0.6),
        Mat::Bread => (L_CERAMIC, L_CERAMIC, 1.0, 0.5),
        Mat::Leather => (L_LEATHER, L_LEATHER, 0.8, 0.8),
        Mat::Wicker => (L_WICKER, L_WICKER, 0.65, 1.0),
        // Свежая побелка и её подкрашенные тона — на одном фото, цвет даёт перекраска.
        Mat::Limewash => (L_LIMEWASH, L_LIMEWASH, 0.8, 0.7),
        Mat::PlasterOchre | Mat::PlasterRose => (L_LIMEWASH, L_LIMEWASH, 1.0, 0.7),
        Mat::Ochre => (L_PLASTER, L_PLASTER, 1.0, 0.5),
        Mat::Bedrock => (L_ROCK, L_ROCK, 0.8, 1.0),
        Mat::Limonite => (L_SOIL, L_ROCK, 0.85, 1.0),
        Mat::Soot => (L_SOIL, L_SOIL, 0.95, 0.9),
        Mat::Shingle => (L_GRAVEL, L_GRAVEL, 0.45, 0.9),
        // Дерево без швов: волокна идут вдоль бревна (по развёртке, см. шейдер).
        Mat::Timber => (L_BEAM, L_BEAM, 0.55, 1.0),
        _ => return None,
    })
}

/// Варианты слоя: та же поверхность, но другая картинка — черепица с другими сколами и
/// потёками, кладка с другими камнями, штукатурка с другими пятнами. Постройка берёт основной
/// слой или один из двух вариантов по своему номеру (`level::Builder::variant`), поэтому
/// соседние дома не повторяют друг друга. У слоя без вариантов (или если файла варианта нет)
/// оба места занимает он сам.
pub fn variant_layers(base: u32) -> [u32; 2] {
    use crate::surface_layers::*;
    let v = match base {
        L_ROOF => [L_ROOF_B, L_ROOF_C],
        L_RUBBLE => [L_RUBBLE_B, L_RUBBLE_C],
        L_ASHLAR => [L_ASHLAR_B, L_ASHLAR_C],
        L_PLASTER => [L_PLASTER_B, L_PLASTER_C],
        L_LIMEWASH => [L_LIMEWASH_B, L_LIMEWASH_C],
        L_WOOD => [L_WOOD_B, L_WOOD_C],
        _ => [base, base],
    };
    v.map(|l| if photo_layer_ok(l) { l } else { base })
}

static SURFACE_TEXTURES: std::sync::OnceLock<Option<(Handle<Image>, Handle<Image>)>> = std::sync::OnceLock::new();
/// Карта дорог для шейдера земли: атлас, карта плиток, параметры (см. `level::roads`).
static ROAD_TEXTURES: std::sync::OnceLock<(Handle<Image>, Handle<Image>, [Vec4; 2])> = std::sync::OnceLock::new();
/// Картинка шума для шейдера поверхностей (`surface_noise.rs`).
static SURFACE_NOISE: std::sync::OnceLock<Handle<Image>> = std::sync::OnceLock::new();
/// Каких слоёв не нашлось (или они битые): их место в массиве пустое.
static MISSING_LAYERS: std::sync::OnceLock<Vec<bool>> = std::sync::OnceLock::new();

fn surface_textures() -> Option<&'static (Handle<Image>, Handle<Image>)> {
    SURFACE_TEXTURES.get().and_then(|t| t.as_ref())
}

/// Картинка шума поверхностей, если она есть.
pub(crate) fn surface_noise() -> Option<Handle<Image>> {
    SURFACE_NOISE.get().cloned()
}

fn photo_layer_ok(l: u32) -> bool {
    !MISSING_LAYERS.get().is_some_and(|m| m.get(l as usize).copied().unwrap_or(true))
}

/// Склеивает слои (с мип-уровнями) в данные одного массива текстур: ((ширина, высота, мипы),
/// байты, каких слоёв нет). Раньше один недостающий файл (новый слой при старой папке assets)
/// выключал фото у всего города: мостовая становилась шахматкой, стены — гладким кирпичом.
/// Теперь место такого слоя пустое, а его материалы остаются процедурными ([`photo_layer_ok`]).
/// `None` — только если не загрузился ни один слой.
fn pack_layers(decoded: &[Option<Image>]) -> Option<((u32, u32, u32), Vec<u8>, Vec<bool>)> {
    let first = decoded.iter().flatten().find(|i| i.data.is_some())?;
    let (w, h, levels) = (first.width(), first.height(), first.texture_descriptor.mip_level_count);
    let bytes = first.data.as_ref().map_or(0, Vec::len);
    let mut data = Vec::with_capacity(bytes * decoded.len());
    let mut missing = vec![false; decoded.len()];
    for (k, img) in decoded.iter().enumerate() {
        let fits = img.as_ref().filter(|i| i.width() == w && i.height() == h && i.texture_descriptor.mip_level_count == levels && i.texture_descriptor.format == first.texture_descriptor.format);
        match fits.and_then(|i| i.data.as_ref()).filter(|d| d.len() == bytes) {
            Some(d) => data.extend_from_slice(d),
            None => {
                missing[k] = true;
                data.resize(data.len() + bytes, 0);
            }
        }
    }
    Some(((w, h, levels), data, missing))
}

/// Собирает массивы слоёв фотоматериалов (assets/textures/surface) с мип-уровнями, сжатые в BC7.
fn load_surface_textures(images: &mut Assets<Image>) -> Option<(Handle<Image>, Handle<Image>)> {
    use bevy::render::render_resource::{Extent3d, TextureDimension, TextureViewDescriptor, TextureViewDimension};
    let dir = bevy::asset::io::file::FileAssetReader::get_base_path().join("assets/textures/surface");
    let layers = crate::surface_layers::LAYERS;
    // MRPG_FLAT=1 — без рельефа (для снимков «до/после»); на низких эффектах рельефа тоже нет.
    let relief = std::env::var_os("MRPG_FLAT").is_none() && crate::settings::startup().effects > 0;
    let load = |suffix: &'static str, srgb: bool| -> Option<(Image, Vec<bool>)> {
        // Слои читаем, считаем мипы и сжимаем параллельно в пуле сжатия (по потоку на ядро) —
        // это ~46 картинок 2048². Со второго запуска сжатые слои берутся из кэша на диске.
        let decoded: Vec<Option<Image>> = crate::tex_compress::pool().scope(|s| {
            for l in layers {
                let path = dir.join(format!("{}_{}.jpg", l.name, suffix));
                s.spawn(async move { load_surface_layer(&path, l.name, suffix, srgb, relief) });
            }
        });
        let format = decoded.iter().flatten().next()?.texture_descriptor.format;
        let ((w, h, levels), data, missing) = pack_layers(&decoded)?;
        for (k, _) in missing.iter().enumerate().filter(|(_, m)| **m) {
            warn!("фотослой {} ({suffix}) не загружен — его материалы остаются процедурными", layers[k].name);
        }
        let mut arr = Image::new_uninit(Extent3d { width: w, height: h, depth_or_array_layers: decoded.len() as u32 }, TextureDimension::D2, format, RenderAssetUsages::RENDER_WORLD);
        arr.data = Some(data);
        arr.texture_descriptor.mip_level_count = levels;
        arr.sampler = crate::textures::quality_sampler(true);
        arr.texture_view_descriptor = Some(TextureViewDescriptor { dimension: Some(TextureViewDimension::D2Array), ..default() });
        Some((arr, missing))
    };
    let started = std::time::Instant::now();
    let (albedo, miss_a) = load("albedo", true)?;
    let (nrm, miss_n) = load("nrm", false)?;
    let missing: Vec<bool> = miss_a.iter().zip(&miss_n).map(|(a, n)| *a || *n).collect();
    let ok = missing.iter().filter(|m| !**m).count();
    let size = albedo.texture_descriptor.size;
    info!(
        "Фотоматериалы: {ok} из {} слоёв {}×{} ({:?}) за {:.2} с",
        layers.len(),
        size.width,
        size.height,
        albedo.texture_descriptor.format,
        started.elapsed().as_secs_f32()
    );
    let _ = MISSING_LAYERS.set(missing);
    Some((images.add(albedo), images.add(nrm)))
}

/// Один слой фотоматериала: цвет (с картой высот в альфе) или нормали с шероховатостью.
/// Ключ кэша — байты файлов слоя: поменялся файл — слой пересжимается.
fn load_surface_layer(path: &std::path::Path, name: &str, suffix: &str, srgb: bool, relief: bool) -> Option<Image> {
    use bevy::image::{CompressedImageFormats, ImageSampler, ImageType};
    let bytes = std::fs::read(path).map_err(|e| warn!("нет текстуры {}: {e}", path.display())).ok()?;
    // Карта высот слоя (tools/textures/build_heights.py) едет в альфа-канале цвета: по ней шейдер
    // делает объёмный рельеф. Нет файла — слой остаётся плоским.
    let height = (suffix == "albedo" && relief).then(|| std::fs::read(path.with_file_name(format!("{name}_h.jpg"))).ok()).flatten();
    let cap = crate::textures::texture_cap();
    let q = crate::tex_compress::quality();
    let key = crate::tex_compress::enabled().then(|| crate::tex_compress::key(&[&bytes, height.as_deref().unwrap_or(&[])], &format!("surface|{suffix}|{srgb}|q{q:?}")));
    if let Some(c) = key.and_then(crate::tex_compress::load) {
        let mut img = c.into_image();
        crate::textures::cap_size(&mut img, cap);
        return Some(img);
    }
    let decode = |b: &[u8], srgb: bool| Image::from_buffer(b, ImageType::Extension("jpg"), CompressedImageFormats::NONE, srgb, ImageSampler::Default, RenderAssetUsages::default()).ok();
    let mut img = decode(&bytes, srgb)?;
    crate::textures::generate_mips(&mut img, suffix == "nrm");
    if let Some(mut h) = height.as_deref().and_then(|b| decode(b, false)) {
        crate::textures::generate_mips(&mut h, false);
        if let (Some(d), Some(hd)) = (img.data.as_mut(), h.data.as_ref())
            && d.len() == hd.len()
        {
            for (px, hx) in d.chunks_exact_mut(4).zip(hd.chunks_exact(4)) {
                px[3] = hx[0];
            }
        }
    }
    if let Some(k) = key
        && crate::tex_compress::compress(&mut img, q)
    {
        crate::tex_compress::store(k, &img);
    }
    crate::textures::cap_size(&mut img, cap);
    Some(img)
}

// ---------- Витражи ----------

#[derive(Asset, TypePath, AsBindGroup, Debug, Clone)]
pub struct GlassMaterial {
    /// x — вид (0 ланцет, 1 роза), y — яркость, z, w — запас.
    #[uniform(0)]
    pub params: Vec4,
}

impl Material for GlassMaterial {
    fn fragment_shader() -> ShaderRef {
        "embedded://medieval_rpg/shaders/glass.wesl".into()
    }
}

pub fn glass_material(rose: bool) -> GlassMaterial {
    GlassMaterial { params: Vec4::new(if rose { 1.0 } else { 0.0 }, 2.6, 0.0, 0.0) }
}

// ---------- Пламя факелов ----------

#[derive(Asset, TypePath, AsBindGroup, Debug, Clone, Default)]
pub struct FlameMaterial {
    #[uniform(0)]
    pub params: Vec4,
}

impl Material for FlameMaterial {
    fn fragment_shader() -> ShaderRef {
        "embedded://medieval_rpg/shaders/flame.wesl".into()
    }
    fn alpha_mode(&self) -> AlphaMode {
        AlphaMode::Add
    }
}

/// Пламя всегда повёрнуто к камере (по вертикальной оси).
#[derive(Component)]
pub struct Billboard;

/// Мерцание источника света.
#[derive(Component)]
pub struct Flicker {
    pub base: f32,
    pub phase: f32,
}

/// Настенный факел: огонь факела (torch.rs) на гнезде у верха факела; свет чуть отодвинут
/// от стены, чтобы стена освещалась ровнее.
/// `pos` — чаша скобы, `out` — от стены (ноль — факел на столбе). Факел в скобе чуть
/// отклонён от стены, как его и вставляли, чтобы огонь не лизал кладку.
pub fn spawn_flame(commands: &mut Commands, cup: Vec3, out: Vec3, phase: f32) {
    let axis = (Vec3::Y + out * 0.22).normalize();
    // Кулак модели — в чаше; голова (гнездо огня) — выше по древку.
    let head = cup + axis * crate::torch::HEAD_ABOVE_GRIP;
    let fire = crate::torch::TorchFire::new(crate::torch::FireKind::Wall, (phase * 1000.0) as u32).with_light_offset(out * 0.55 - Vec3::Y * 0.22).in_holder(axis);
    commands.spawn((Transform::from_translation(head), Visibility::default(), fire));
}

/// Костёр: несколько языков пламени разной высоты над углями (середина выше и ярче, по краям
/// — короткие, у каждого своя фаза), один мерцающий свет. Одна карточка читалась плоским
/// листом; языки-билборды, разнесённые по кругу, со всех сторон дают объём живого огня.
/// `p` — середина углей, `r` — радиус огня (под котлом ~0,2: пламя лижет дно, не выше).
pub fn spawn_fire(commands: &mut Commands, mesh: Handle<Mesh>, material: Handle<FlameMaterial>, p: Vec3, r: f32, phase: f32) {
    // Карточка пламени 0,42 × 0,75 м с серединой в начале координат.
    let tongue = |commands: &mut Commands, at: Vec3, s: Vec3| {
        commands.spawn((Mesh3d(mesh.clone()), MeshMaterial3d(material.clone()), Transform::from_translation(at + Vec3::Y * (0.75 * 0.5 * s.y - 0.04)).with_scale(s), Billboard, NotShadowCaster, NotShadowReceiver));
    };
    let k = (r / 0.3).clamp(0.5, 1.6);
    tongue(commands, p, Vec3::new(1.45 * k, 1.15 * k, 1.0));
    let n = 7;
    for i in 0..n {
        let a = std::f32::consts::TAU * i as f32 / n as f32 + phase * 0.37;
        let d = r * (0.2 + 0.32 * ((i * 7 + 3) % 5) as f32 / 4.0);
        let h = k * (0.45 + 0.5 * ((i * 3 + 1) % 4) as f32 / 3.0);
        tongue(commands, p + Vec3::new(a.cos() * d, 0.0, a.sin() * d), Vec3::new(0.95 * k, h, 1.0));
    }
    let intensity = 60_000.0 * k;
    commands.spawn((
        PointLight { color: Color::srgb(1.0, 0.55, 0.25), intensity, range: 14.0, radius: r.max(0.15), shadow_maps_enabled: false, ..default() },
        Transform::from_translation(p + Vec3::Y * (0.55 * k)),
        Flicker { base: intensity, phase },
    ));
}

/// Камера, которая сейчас рисует (для снимков `MRPG_CAM` камера игрока выключена — небо и
/// факелы должны идти за камерой снимка).
pub fn active_camera<'a>(cameras: &'a Query<(&GlobalTransform, &Camera), With<Camera3d>>) -> Option<&'a GlobalTransform> {
    cameras.iter().find(|(_, c)| c.is_active).or_else(|| cameras.iter().next()).map(|(t, _)| t)
}

fn billboard_flames(cameras: Query<(&GlobalTransform, &Camera), With<Camera3d>>, mut flames: Query<&mut Transform, With<Billboard>>) {
    let Some(cam) = active_camera(&cameras) else { return };
    let cam_pos = cam.translation();
    for mut t in &mut flames {
        let d = cam_pos - t.translation;
        let yaw = d.x.atan2(d.z);
        t.rotation = Quat::from_rotation_y(yaw);
    }
}

fn flicker_lights(time: Res<Time>, mood: Option<Res<crate::daylight::CurrentMood>>, mut lights: Query<(&mut PointLight, &Flicker)>) {
    let t = time.elapsed_secs();
    // Ночью глаз привыкает к темноте: огонь кажется ярче и светит дальше.
    let boost = 1.0 + 1.3 * mood.map_or(0.0, |m| m.0.night);
    for (mut light, f) in &mut lights {
        let p = f.phase;
        let n = (t * 9.1 + p).sin() * 0.5 + (t * 23.7 + p * 2.3).sin() * 0.3 + (t * 4.3 + p * 0.7).sin() * 0.2;
        light.intensity = f.base * boost * (0.85 + 0.12 * n);
    }
}

/// Далёкие факелы и светильники выключаем: в городе их сотни, а освещают они лишь пару комнат.
fn cull_far_lights(time: Res<Time>, settings: Res<crate::settings::Settings>, mut next: Local<f32>, cameras: Query<(&GlobalTransform, &Camera), With<Camera3d>>, mut lights: Query<(&GlobalTransform, &PointLight, &mut Visibility), With<Flicker>>) {
    let now = time.elapsed_secs();
    if now < *next {
        return;
    }
    *next = now + 0.25;
    let Some(cam) = active_camera(&cameras) else { return };
    let c = cam.translation();
    for (t, light, mut vis) in &mut lights {
        let far = settings.light_distance() + light.range * if settings.effects == 0 { 1.2 } else { 2.0 };
        let want = if t.translation().distance_squared(c) < far * far { Visibility::Inherited } else { Visibility::Hidden };
        if *vis != want {
            *vis = want;
        }
    }
}

// ---------- Небо ----------

#[derive(Component)]
pub struct SkyDome;

/// Сфера, вывернутая внутрь (камера внутри неё).
fn sky_mesh(radius: f32) -> Mesh {
    let (rings, segs) = (32usize, 64usize);
    let mut pos = Vec::new();
    let mut nrm = Vec::new();
    let mut uv = Vec::new();
    for r in 0..=rings {
        let phi = r as f32 / rings as f32 * std::f32::consts::PI;
        for s in 0..=segs {
            let th = s as f32 / segs as f32 * std::f32::consts::TAU;
            let d = Vec3::new(phi.sin() * th.cos(), phi.cos(), phi.sin() * th.sin());
            pos.push((d * radius).to_array());
            nrm.push((-d).to_array());
            uv.push([s as f32 / segs as f32, r as f32 / rings as f32]);
        }
    }
    let mut idx = Vec::new();
    let w = segs as u32 + 1;
    for r in 0..rings as u32 {
        for s in 0..segs as u32 {
            let (a, b, c, d) = (r * w + s, r * w + s + 1, (r + 1) * w + s, (r + 1) * w + s + 1);
            idx.extend_from_slice(&[a, b, c, b, d, c]);
        }
    }
    Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default())
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, pos)
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, nrm)
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uv)
        .with_inserted_indices(Indices::U32(idx))
}

/// Чем очищается кадр: дымка. Прозрачность 0 — «здесь ещё ничего не нарисовано»: по ней лист дальней
/// земли не закрашивает то, что нарисовано раньше него (`surface_table.rs`, [`FarDraw::Screen`]).
pub fn clear_color(m: &Mood) -> Color {
    m.fog().with_alpha(0.0)
}

fn setup_environment(mut commands: Commands, mut meshes: ResMut<Assets<Mesh>>, mut skies: ResMut<Assets<SkyMaterial>>, mut images: ResMut<Assets<Image>>) {
    let m = mood();
    commands.insert_resource(ClearColor(clear_color(&m)));
    // Свет неба: то же небо в кубической карте, отфильтрованной на процессоре один раз.
    let started = std::time::Instant::now();
    let (diffuse, specular) = crate::sky::sky_environment(&m.sky_uniform());
    info!("Карта окружения неба за {:.2} с", started.elapsed().as_secs_f32());
    commands.insert_resource(crate::sky::SkyEnvironment { diffuse: images.add(diffuse), specular: images.add(specular) });
    // Размер карты теней и каскады — по настройкам (`settings::apply_sun`).
    commands.insert_resource(bevy::light::DirectionalLightShadowMap { size: 2048 });
    commands.insert_resource(GlobalAmbientLight { color: m.ambient.0, brightness: m.ambient.1, ..default() });

    let sun = m.sun.normalize();
    commands.spawn((
        Mesh3d(meshes.add(sky_mesh(SKY_RADIUS))),
        MeshMaterial3d(skies.add(SkyMaterial {
            sky: m.sky_uniform(),
            clouds: images.add(Image::default()),
            dome: default(),
            mountains: images.add(Image::default()),
            clouds_before: images.add(Image::default()),
            before: default(),
        })),
        Transform::IDENTITY,
        SkyDome,
        NotShadowCaster,
        NotShadowReceiver,
    ));

    // Солнце (ночью — луна): направление, цвет и сила ведёт `daylight.rs` по часам мира.
    commands.spawn((
        DirectionalLight { color: m.sun_color, illuminance: m.lux, shadow_maps_enabled: true, ..default() },
        Transform::from_translation(sun * 100.0).looking_at(Vec3::ZERO, Vec3::Y),
        CascadeShadowConfigBuilder { num_cascades: 4, first_cascade_far_bound: 12.0, maximum_distance: m.shadow_distance, ..default() }.build(),
        VolumetricLight,
        SunLight,
        // Солнце видит и слой теней своего тела (камера его не рисует).
        crate::self_body::sun_layers(),
    ));
    // Лёгкая дымка: в ней видны лучи низкого солнца между домами, из окон и от факелов.
    // В Херсонесе она гуще у земли — вечерний дым очагов и морская мгла, утром бывает туман.
    match crate::level::active() {
        crate::level::LevelKind::Castle => {
            commands.spawn((
                FogVolume { fog_color: Color::srgb(0.85, 0.8, 0.8), density_factor: 0.03, absorption: 0.0, scattering: 0.25, scattering_asymmetry: 0.6, ..default() },
                Transform::from_xyz(0.0, 20.0, 0.0).with_scale(Vec3::new(600.0, 40.0, 600.0)),
            ));
        }
        crate::level::LevelKind::Chersonesus => {
            commands.spawn((
                FogVolume { fog_color: Color::srgb(0.95, 0.9, 0.88), density_factor: m.haze, absorption: 0.0, scattering: 0.3, scattering_asymmetry: 0.72, ..default() },
                Transform::from_xyz(0.0, 6.0, 0.0).with_scale(Vec3::new(1800.0, 14.0, 1800.0)),
                HazeVolume,
            ));
        }
    }
}

/// Солнце уровня (ночью им светит луна).
#[derive(Component)]
pub struct SunLight;

/// Объёмная дымка у земли.
#[derive(Component)]
pub struct HazeVolume;

/// Радиус сферы неба, больше которого она не бывает (м).
pub const SKY_RADIUS: f32 = 900.0;

/// Слой глубины, в который поджаты дальняя земля и вода за куполом неба, — в долях радиуса купола
/// (`LAYER_FROM` и `LAYER_TO` в far_land.wesl). Начинается сразу за куполом: всё, что стоит на своём
/// месте ближе купола, ближе и слоя.
pub const FAR_LAYER: (f32, f32) = (1.0002, 1.0045);

/// Во сколько раз сфера неба больше купола: её плоские грани (они ближе вершин) лежат за слоем.
const SKY_BEHIND: f32 = 1.008;

/// На каком расстоянии от камеры стоит купол неба (м).
pub fn sky_dome_radius(settings: &crate::settings::Settings) -> f32 {
    crate::settings::sky_radius(settings).min(SKY_RADIUS)
}

fn follow_sky(cameras: Query<(&GlobalTransform, &Camera), With<Camera3d>>, settings: Res<crate::settings::Settings>, mut sky: Query<&mut Transform, With<SkyDome>>) {
    let Some(cam) = active_camera(&cameras) else { return };
    // Сфера неба — внутри дальности прорисовки, иначе камера её обрежет.
    let scale = sky_dome_radius(&settings) / SKY_RADIUS * SKY_BEHIND;
    for mut t in &mut sky {
        t.translation = cam.translation();
        t.scale = Vec3::splat(scale);
    }
}

// ---------- Замер скорости ----------

/// `MRPG_FPS_LOG=файл` — раз в 5 с дописывать в файл средний FPS, среднее и худшее время кадра
/// (замер без оверлея: окно можно не трогать).
fn fps_log_path() -> Option<&'static std::path::PathBuf> {
    static P: std::sync::OnceLock<Option<std::path::PathBuf>> = std::sync::OnceLock::new();
    P.get_or_init(|| std::env::var_os("MRPG_FPS_LOG").map(Into::into)).as_ref()
}

fn log_fps(time: Res<Time<Real>>, clock: Option<Res<crate::world_clock::WorldClock>>, mut acc: Local<(f32, u32, f32)>) {
    let dt = time.delta_secs();
    let (sum, frames, worst) = &mut *acc;
    *sum += dt;
    *frames += 1;
    *worst = worst.max(dt);
    if *sum < 5.0 {
        return;
    }
    let hour = clock.map_or(0.0, |c| crate::daylight::sky_time(&c) / 3600.0);
    let line = format!("t {:.0} с  FPS {:.1}  кадр {:.2} мс (худший {:.1} мс)  часы {:.2}\n", time.elapsed_secs(), *frames as f32 / *sum, *sum * 1000.0 / *frames as f32, *worst * 1000.0, hour % 24.0);
    if let Some(path) = fps_log_path() {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
            let _ = f.write_all(line.as_bytes());
        }
    }
    *acc = (0.0, 0, 0.0);
}

// ---------- Камера и пост-обработка ----------

/// Лёгкое затемнение углов кадра, как у объектива.
pub const VIGNETTE: Vignette =
    Vignette { intensity: 0.32, radius: 0.85, smoothness: 3.0, roundness: 1.0, center: Vec2::splat(0.5), edge_compensation: 1.0, color: Color::BLACK };

fn setup_camera(event: On<Add<Camera3d>>, mut commands: Commands) {
    // Сглаживание, блум, SSAO, объёмный туман, дымка и дальность — по настройкам
    // (см. `settings::apply_cameras`).
    let m = mood();
    commands.entity(event.entity).insert((Hdr, Tonemapping::TonyMcMapface, color_grading(&m), Msaa::Off));
    // Обычно углы темнеют в самом переводе цвета (см. `bevy_shaders`), без отдельного прохода.
    if !crate::bevy_shaders::draws_vignette() {
        commands.entity(event.entity).insert(VIGNETTE);
    }
}

/// Дальняя дымка того же цвета, что горизонт неба (см. `Mood`). Не дальше дальности
/// прорисовки: край, где камера перестаёт рисовать, тонет в дымке.
pub fn distance_fog(m: &Mood, draw_distance: f32) -> DistanceFog {
    DistanceFog {
        color: m.fog(),
        // Свечение дымки к солнцу — слабее, чем у неба: иначе город против солнца тонет в оранжевом.
        directional_light_color: Color::linear_rgba(m.horizon_sun.0.x * 0.55, m.horizon_sun.0.y * 0.55, m.horizon_sun.0.z * 0.55, 1.0),
        directional_light_exponent: m.horizon_sun.1,
        falloff: fog_falloff(m, draw_distance),
    }
}

/// Как дымка густеет с расстоянием. В ясную погоду видно дальше, чем рисует камера, и дымка
/// нужна только затем, чтобы край прорисовки не обрывался: ближняя треть чистая (деревья и
/// стены в сотне метров — в полную силу, без молока), дальше дымка линейно густеет до края.
/// В дождь чистая полоса короче, в туман дымка стоит от самой камеры и до края видимости.
fn fog_falloff(m: &Mood, draw_distance: f32) -> FogFalloff {
    if crate::far_terrain::far_active() {
        // За краем прорисовки — дальняя земля с настоящими горами (far_terrain.rs): прятать
        // край в молоко больше не нужно. Дымка — по погоде: в ясный день у купола неба
        // (900 м) она едва заметна, дальше её ведёт воздушная перспектива дальней земли.
        let end = m.visibility * 1.3;
        return FogFalloff::Linear { start: end * 0.12 * (0.6 + 0.4 * m.dayness), end };
    }
    let end = m.visibility.min(draw_distance);
    let clear = ((m.visibility / draw_distance - 1.0) / 0.5).clamp(0.0, 1.0) * (m.visibility / 2200.0).min(1.0);
    FogFalloff::Linear { start: end * 0.32 * clear * (0.6 + 0.4 * m.dayness), end }
}

/// Цветокоррекция: чуть больше контраста в средних тонах, насыщенные света (закатное
/// золото), чуть приглушённые тени — как на плёнке.
pub fn color_grading(m: &Mood) -> ColorGrading {
    let section = |saturation: f32, contrast: f32| ColorGradingSection { saturation, contrast, ..default() };
    // Днём — глубже тени и плотнее средние тона (как на референсе); на закате и ночью
    // цветокоррекция прежняя: закаты и так контрастные, лишний контраст топит землю в черноте.
    let k = ((m.sun.y - 0.2) / 0.3).clamp(0.0, 1.0) * (1.0 - m.night);
    let l = |a: f32, b: f32| a + (b - a) * k;
    ColorGrading {
        // Ночью глаз привыкает к темноте, но краски уходят (сумеречное зрение).
        global: ColorGradingGlobal { exposure: m.exposure, post_saturation: l(1.0, 0.87) - 0.3 * m.night - 0.15 * m.overcast, ..default() },
        shadows: section(l(0.9, 0.86), l(1.0, 1.08)),
        midtones: section(l(1.02, 0.94), l(1.14, 1.2)),
        highlights: section(l(1.06, 1.04), l(1.0, 1.08)),
    }
}

/// Свет неба (карта окружения) — на каждую 3D-камеру, как только карта готова.
fn attach_sky_light(mut commands: Commands, env: Option<Res<crate::sky::SkyEnvironment>>, cameras: Query<Entity, (With<Camera3d>, Without<EnvironmentMapLight>)>) {
    let Some(env) = env else { return };
    let m = mood();
    for e in &cameras {
        commands.entity(e).insert(crate::sky::sky_environment_light(&env, &m));
    }
}

#[cfg(test)]
mod tests {
    use crate::surface_layers::*;

    /// За куполом неба всё идёт по порядку: купол, слой дальней земли и воды, грани сферы неба,
    /// спрятанные узлы предпрохода. Шейдер считает с теми же числами.
    #[test]
    fn far_layer_lies_between_dome_and_sky() {
        use super::{FAR_LAYER, SKY_BEHIND, sky_mesh};
        use bevy::prelude::*;
        let src = include_str!("shaders/far_land.wesl");
        let value = |name: &str| -> f32 {
            let line = src.lines().find(|l| l.starts_with(&format!("const {name}:"))).unwrap_or_else(|| panic!("{name} в far_land.wesl"));
            line.split('=').nth(1).unwrap().trim().trim_end_matches(';').parse().unwrap()
        };
        assert_eq!((value("LAYER_FROM"), value("LAYER_TO")), FAR_LAYER);
        assert!(FAR_LAYER.0 > 1.0 && FAR_LAYER.0 < FAR_LAYER.1);
        // Самая близкая к камере точка сферы — посреди её плоской грани.
        let mesh = sky_mesh(1.0);
        let pos: Vec<Vec3> = mesh.attribute(Mesh::ATTRIBUTE_POSITION).unwrap().as_float3().unwrap().iter().map(|p| Vec3::from_array(*p)).collect();
        let idx: Vec<usize> = mesh.indices().unwrap().iter().collect();
        let nearest = idx
            .chunks(3)
            .filter_map(|t| Some((pos[t[0]], (pos[t[1]] - pos[t[0]]).cross(pos[t[2]] - pos[t[0]]).try_normalize()?)))
            .map(|(a, n)| a.dot(n).abs())
            .fold(f32::MAX, f32::min);
        assert!(nearest > 0.99 && nearest * SKY_BEHIND > FAR_LAYER.1 + 0.0005, "грани сферы неба ближе слоя: {nearest}");
        let hidden = include_str!("shaders/surface_prepass_vertex.wesl").split("surface.far.y * ").nth(1).unwrap().split(')').next().unwrap();
        assert!(hidden.parse::<f32>().unwrap() > SKY_BEHIND + 0.005);
    }

    /// Вариант шейдера выбирается по тем же условиям, что и ветка в surface.wesl.
    #[test]
    fn surface_variant_matches_shader() {
        use super::{FarDraw, SurfaceExt, SurfaceKey, SurfaceKind};
        let src = include_str!("shaders/surface.wesl");
        let line = src.lines().map(str::trim).find(|l| l.starts_with("let uv_kind")).expect("uv_kind в surface.wesl");
        let mut kinds: Vec<i32> = line.split("kind ==").skip(1).map(|t| t.trim().trim_end_matches(';').split_whitespace().next().unwrap().parse().unwrap()).collect();
        kinds.sort();
        assert_eq!(kinds, super::UV_KINDS.to_vec());
        let key = |kind: f32, photo: f32, far: f32| {
            let mut m = SurfaceExt::default();
            m.params.x = kind;
            m.photo.x = photo;
            m.far.x = far;
            SurfaceKey::from(&m)
        };
        let near = SurfaceKey { kind: SurfaceKind::Uv, far: false, far_draw: FarDraw::Mesh };
        assert_eq!(key(5.0, -1.0, 0.0), near);
        assert_eq!(key(12.0, 3.0, 0.0), SurfaceKey { kind: SurfaceKind::UvPhoto, ..near });
        assert_eq!(key(7.0, 15.0, 0.0), SurfaceKey { kind: SurfaceKind::Metal, ..near });
        assert_eq!(key(7.0, -1.0, 0.0), near);
        // Узоры без фото в вариантах с фото не собираются: слой, которому они нужны, туда не попадёт.
        use crate::level::Mat;
        for mat in [Mat::Banner, Mat::Water, Mat::Coals, Mat::Roof] {
            assert!(super::photo_layers(mat).is_none(), "{mat:?}");
        }
        assert_eq!(key(0.0, -1.0, 0.0).kind, SurfaceKind::Procedural);
        assert_eq!(key(0.0, 3.0, 0.0).kind, SurfaceKind::Photo);
        assert_eq!(key(17.0, 3.0, 0.0).kind, SurfaceKind::Procedural);
        assert_eq!(key(32.0, 20.0, 0.0).kind, SurfaceKind::Pottery);
        assert_eq!(key(32.0, -1.0, 0.0).kind, SurfaceKind::Procedural);
        assert_eq!(key(19.0, 0.0, 0.0), SurfaceKey { kind: SurfaceKind::Terrain, ..near });
        assert_eq!(key(19.0, 0.0, 1.0), SurfaceKey { kind: SurfaceKind::FarNear, far: true, ..near });
        assert_eq!(key(19.0, 0.0, 2.0), SurfaceKey { kind: SurfaceKind::FarPlain, far: true, ..near });
        let defs: Vec<String> = key(19.0, 0.0, 2.0).shader_defs().into_iter().map(|d| format!("{d:?}")).collect();
        assert!(defs.iter().any(|d| d.contains("\"SURF_FAR2\"")) && defs.iter().any(|d| d.contains("\"SURF_FARX\"")) && defs.iter().any(|d| d.contains("\"SURF_SPLIT\"")), "{defs:?}");
    }

    /// Шейдер рельефа берёт почву и гальку по номерам слоёв напрямую.
    #[test]
    fn terrain_layers_match_shader() {
        assert_eq!(L_SOIL, 8);
        assert_eq!(L_GRAVEL, 18);
        // Номер фото и сторона плитки — в слове слоя (`ground_inv`): сторона в половинах метра, у слоёв со
        // стенами — в двух метрах (рисунок скалы и сланца вдвое крупнее плитки).
        let src = include_str!("shaders/surface.wesl");
        for (word, layer) in [
            ("W_GRASS", crate::surface_layers::L_GRASS),
            ("W_SOIL", L_SOIL),
            ("W_GRAVEL", L_GRAVEL),
            ("W_ROCK", crate::surface_layers::L_ROCK),
            ("W_DIRT", crate::surface_layers::L_EARTH),
            ("W_SNOW", crate::surface_layers::L_SNOW),
            ("W_SLATE", crate::surface_layers::L_ALPROCK),
        ] {
            assert!(src.contains(&format!("word = {word};")), "{word} не читается");
            let text = src.split(&format!("const {word}: u32 = ")).nth(1).unwrap_or_else(|| panic!("нет {word}")).split(';').next().unwrap();
            let bits = text.split(" | ").fold(0u32, |sum, part| {
                let mut n = part.trim_matches(['(', ')']).split(" << ").map(|v| v.trim_end_matches('u').parse::<u32>().unwrap());
                sum | n.next().unwrap() << n.next().unwrap_or(0)
            });
            assert_eq!(bits & 63, layer, "{word}: номер фото");
            let walls = bits & (1 << 25) != 0;
            let value = if walls { 0.5 } else { 2.0 } / (bits >> 28) as f32;
            let want = if walls { 0.5 } else { 1.0 } / crate::surface_layers::LAYERS[layer as usize].meters;
            assert!((value - want).abs() < 1e-6, "{word}: {value}, а плитка слоя — {want}");
        }
        // Дороги в шейдере земли — слой утоптанной земли.
        assert_eq!(crate::surface_layers::L_EARTH, 6);
        assert_eq!(crate::level::roads::TILE + 2, crate::level::roads::SLOT);
        // Вариант не догоняет полуступень ранга материала (с запасом на допуск детектора мерцания).
        assert!((crate::level::VARIANTS - 1) as f32 * super::VARIANT_STEP < super::RANK_STEP - 0.0001);
    }

    /// Ячейки Вороного обходят все девять клеток по разу, четыре ближние — первыми: на этом держится
    /// ранний выход из обхода (`voronoi`).
    #[test]
    fn voronoi_visits_every_cell_once() {
        let src = include_str!("shaders/surface.wesl");
        let codes = src.split("let at = (vec2<u32>(").nth(1).expect("нет порядка клеток").split(')').next().unwrap();
        let codes: Vec<u32> = codes.split(", ").map(|n| n.trim_end_matches('u').parse().unwrap()).collect();
        let cells: Vec<(u32, u32)> = (0..9).map(|k| (codes[0] >> (2 * k) & 3, codes[1] >> (2 * k) & 3)).collect();
        assert!(cells[..4].iter().all(|&(x, y)| x < 2 && y < 2), "у первых четырёх нет дальней стороны: {cells:?}");
        assert!(cells.iter().all(|&(x, y)| x < 3 && y < 3), "{cells:?}");
        assert_eq!(cells.iter().collect::<std::collections::HashSet<_>>().len(), 9, "{cells:?}");
    }

    /// Слой без файла (или другого размера) не должен выключать фото у остальных.
    #[test]
    fn missing_layer_keeps_the_others() {
        use bevy::asset::RenderAssetUsages;
        use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
        let img = |size: u32, v: u8| bevy::image::Image::new_fill(Extent3d { width: size, height: size, depth_or_array_layers: 1 }, TextureDimension::D2, &[v, v, v, 255], TextureFormat::Rgba8Unorm, RenderAssetUsages::default());
        let ((w, h, levels), data, missing) = super::pack_layers(&[Some(img(4, 10)), None, Some(img(8, 30)), Some(img(4, 20))]).unwrap();
        assert_eq!((w, h, levels), (4, 4, 1));
        assert_eq!(missing, vec![false, true, true, false]);
        assert_eq!(data.len(), 4 * 4 * 4 * 4);
        assert_eq!((data[0], data[64], data[128], data[192]), (10, 0, 0, 20));
        assert!(super::pack_layers(&[None, None]).is_none());
    }

    #[test]
    fn every_surface_layer_file_exists() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/textures/surface");
        for l in LAYERS {
            for suffix in ["albedo", "nrm"] {
                let p = dir.join(format!("{}_{}.jpg", l.name, suffix));
                assert!(p.exists(), "нет {}", p.display());
            }
        }
    }
}

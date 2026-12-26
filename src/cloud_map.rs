//! Карта объёмных облаков на всё небо.
//!
//! Объёмные облака — это луч сквозь слой облаков с десятками шагов на каждую точку неба; считать
//! так всё небо в каждом кадре дорого и шумно. Поэтому небо с облаками рисуется отдельно, в
//! картинку-«рыбий глаз» (`shaders/cloud_map.wesl`), и понемногу: за кадр — полоска в несколько
//! десятков строк, вся карта — за пару секунд. Купол неба (`shaders/sky.wesl`) эту картинку только
//! читает. Картинок три: одну видно, другая дорисовывается, а третья — та, что была видна до этого:
//! готовая карта сменяет её плавно ([`FADE_SECS`]). За круг карты облака на ней чуть расходятся с
//! настоящими (ветер несёт верх и низ облака по небу с разной скоростью), и без перехода каждая
//! смена карты была бы скачком. Ночью объёмных облаков не видно, и карта не рисуется.
//! Облака плывут и между обновлениями: купол сдвигает взгляд на путь, пройденный ветром с
//! момента снимка карты (и на путь самой камеры). Путь ветра шейдеры считают сами по времени, и
//! материалы неба и моря правятся, только когда сменилась карта или ветер ([`CloudDome::keep`]).

use crate::graphics::{SkyDome, SkyMaterial};
use crate::sky::SkyUniform;
use crate::sky_strips::{self, SkyMap, SkyStripPlugin, Strip};
use bevy::asset::embedded_asset;
use bevy::math::Vec4Swizzles;
use bevy::prelude::*;
use bevy::render::render_resource::{AsBindGroup, ShaderType};

/// За сколько секунд карта перерисовывается целиком.
const CYCLE_SECS: f32 = 2.0;
/// За сколько секунд новая карта сменяет прежнюю на куполе. Как `CLOUD_FADE` в sky.wesl.
const FADE_SECS: f32 = 0.7;
/// Камера ушла от точки съёмки так далеко (новое место, телепорт), что облака на карте стоят не там:
/// новая карта рисуется быстро, как первая, м.
const FAR_JUMP: f32 = 400.0;
/// Не больше этой доли карты за кадр (при низкой частоте кадров карта обновляется дольше,
/// зато кадр не становится ещё тяжелее).
const MAX_PART: u32 = 24;
/// Строк в полоске не меньше этого: луч сквозь облака долгий, и тонкая полоска держит видеокарту
/// почти столько же. Строки копятся кадр-другой.
const MIN_ROWS: u32 = 24;

/// Как `CloudView` в cloud_map.wesl.
#[derive(ShaderType, Clone, Copy, Debug, Default)]
pub struct CloudView {
    /// xyz — откуда снимается карта.
    pub origin: Vec4,
    /// xy — на сколько метров ветер унёс облака, z — номер круга, w — сторона карты в точках.
    pub wind: Vec4,
    /// x — шагов луча, y — шагов к солнцу.
    pub quality: Vec4,
}

/// Как `CloudDome` в sky.wesl.
#[derive(ShaderType, Clone, Copy, Debug, Default, Reflect)]
pub struct CloudDome {
    /// xyz — откуда снята видимая карта, w — 1, если она готова.
    pub origin: Vec4,
    /// xy — на сколько метров ветер унёс облака с момента снимка, z — 1, если готова панорама
    /// гор (её ведёт mountain_map.rs).
    pub drift: Vec4,
    /// xy — ветер, м/с, z — время шейдеров (`globals.time`), для которого посчитан `drift.xy`.
    pub wind: Vec4,
}

impl CloudDome {
    /// На сколько метров ветер унёс облака к времени шейдеров `now` — как `cloud_drift` в sky.wesl.
    fn drift_at(&self, now: f32) -> Vec2 {
        let dt = now - self.wind.z;
        // Время шейдеров идёт по кругу в час.
        self.drift.xy() + self.wind.xy() * if dt < -1800.0 { dt + 3600.0 } else { dt }
    }

    /// Можно ли оставить в материале `self` вместо `want`: карта та же, а облака разошлись меньше
    /// чем на четверть метра — с земли это тысячная доля градуса. Материал, который правят каждый
    /// кадр, Bevy каждый кадр готовит заново.
    fn keep(&self, want: &CloudDome) -> bool {
        self.origin == want.origin && self.drift_at(want.wind.z).distance(want.drift.xy()) < 0.25
    }
}

/// Прежняя карта, пока новая её сменяет. Как `CloudBefore` в sky.wesl.
#[derive(ShaderType, Clone, Copy, Debug, Default, Reflect)]
pub struct CloudBefore {
    /// xyz — откуда снята, w — время шейдеров (`globals.time`), когда на смену ей пришла новая.
    pub origin: Vec4,
    /// xy — на сколько метров ветер унёс облака с её снимка до снимка новой.
    pub drift: Vec4,
}

/// Что читает шейдер карты.
#[derive(AsBindGroup, Debug, Clone)]
pub struct CloudPaint {
    #[uniform(0)]
    pub sky: SkyUniform,
    /// Шум формы облаков (`cloud_noise.rs`).
    #[texture(1)]
    #[sampler(2)]
    pub noise: Handle<Image>,
    #[uniform(3)]
    pub view: CloudView,
}

impl SkyMap for CloudPaint {
    const SHADER: &'static str = "embedded://medieval_rpg/shaders/cloud_map.wesl";
    const NAME: &'static str = "cloud_map";
}

#[derive(Resource)]
pub struct CloudMap {
    images: [Handle<Image>; 3],
    size: u32,
    /// Какая из картинок сейчас дорисовывается. Видимая — предыдущая по кругу, перед ней — прежняя.
    back: usize,
    /// Сколько её строк уже отдано на отрисовку.
    row: u32,
    /// Сколько строк накопилось с прошлой полоски.
    due: f32,
    cycle: u32,
    /// Видимая картинка дорисована хотя бы раз.
    ready: bool,
    /// Откуда и при каком сносе ветром снята каждая картинка.
    shots: [(Vec3, Vec2); 3],
    wind: Vec2,
    /// Когда видимая картинка сменила прежнюю (время шейдеров).
    shown_at: f32,
}

/// Шагов луча и шагов к солнцу по настройке эффектов (на низких — прежние плоские облака).
fn quality(effects: u8) -> Vec2 {
    match effects {
        0 => Vec2::ZERO,
        1 => Vec2::new(64.0, 5.0),
        2 => Vec2::new(96.0, 6.0),
        _ => Vec2::new(128.0, 6.0),
    }
}

pub struct CloudMapPlugin;

impl Plugin for CloudMapPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "shaders/cloud_map.wesl");
        app.add_plugins(SkyStripPlugin::<CloudPaint>::default()).add_systems(Startup, setup).add_systems(Update, drive);
        if still() {
            if let Some(render) = app.get_sub_app_mut(bevy::render::RenderApp) {
                render.add_systems(bevy::render::Render, still_time.in_set(bevy::render::RenderSystems::PrepareAssets));
            }
        }
    }
}

/// Небо и шейдеры замирают (`MRPG_STILL=1`): облака не плывут, время шейдеров стоит. Для
/// снимков «до/после» одного места двумя сборками: иначе облака и их тени на горах в каждом
/// прогоне стоят по-своему (сколько кадров прошло до снимка, столько они и проплыли).
pub fn still() -> bool {
    static S: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *S.get_or_init(|| std::env::var("MRPG_STILL").is_ok_and(|v| v.trim() == "1"))
}

/// Время шейдеров при `MRPG_STILL=1`, с.
pub const STILL_AT: f32 = 100.0;

/// Время шейдеров (`globals.time`) при `MRPG_STILL=1` — всегда одно. Шаг кадра — не больше обычного: по
/// нему листва считает, где была кадром раньше, и на программном рендере, где кадр идёт секунды,
/// сглаживание кадров смазывало бы стоящую на месте траву.
fn still_time(mut time: ResMut<Time>) {
    const AT: std::time::Duration = std::time::Duration::from_secs(STILL_AT as u64);
    let d = time.delta().min(std::time::Duration::from_millis(1));
    let mut t = Time::default();
    t.advance_to(AT - d);
    t.advance_by(d);
    *time = t;
}

fn setup(mut commands: Commands, mut images: ResMut<Assets<Image>>) {
    // Сторона карты: на высоких эффектах точка карты — около 0,09° неба.
    // `MRPG_CLOUD_MAP=512` — меньше (для снимков на программном рендере).
    let size = std::env::var("MRPG_CLOUD_MAP").ok().and_then(|s| s.parse().ok()).unwrap_or(if crate::settings::startup().effects >= 2 { 2048u32 } else { 1024 }).clamp(256, 4096);
    let maps = [(); 3].map(|_| images.add(sky_strips::map_image::<CloudPaint>(UVec2::splat(size))));
    let paint = CloudPaint { sky: SkyUniform::default(), noise: images.add(crate::cloud_noise::cloud_noise_image()), view: CloudView::default() };
    commands.insert_resource(Strip::new(paint, maps[0].clone()));
    commands.insert_resource(CloudMap { images: maps, size, back: 0, row: 0, due: 0.0, cycle: 0, ready: false, shots: [(Vec3::ZERO, Vec2::ZERO); 3], wind: Vec2::ZERO, shown_at: 0.0 });
}

/// Видны ли объёмные облака при таком свете: ночью вместо них плоские (`vol_k` в sky.wesl и
/// water.wesl), и карта не нужна.
fn seen(sky: &SkyUniform) -> bool {
    sky.sun.w.clamp(0.0, 1.0) * (1.0 - sky.extra.x.clamp(0.0, 1.0)) > 0.0005
}

#[allow(clippy::too_many_arguments)]
fn drive(
    time: Res<Time>,
    settings: Res<crate::settings::Settings>,
    map: Option<ResMut<CloudMap>>,
    strip: Option<ResMut<Strip<CloudPaint>>>,
    mut skies: ResMut<Assets<SkyMaterial>>,
    mut waters: ResMut<Assets<crate::sky::WaterMaterial>>,
    dome: Query<&MeshMaterial3d<SkyMaterial>, With<SkyDome>>,
    views: Query<(&GlobalTransform, &Camera), With<Camera3d>>,
) {
    let (Some(mut map), Some(mut strip)) = (map, strip) else { return };
    let q = quality(settings.effects);
    let sky = crate::graphics::mood().sky_uniform();
    let on = q.x > 0.0 && seen(&sky) && crate::level::active() == crate::level::LevelKind::Chersonesus;
    // Облака плывут по ветру погоды (extra.zw — ветер, м/с).
    let speed = if still() { Vec2::ZERO } else { Vec2::new(8.0, 2.8) + Vec2::new(sky.extra.z, sky.extra.w) * 3.0 };
    map.wind += speed * time.delta_secs();
    if !on {
        strip.area = URect::default();
        if map.ready || map.row > 0 {
            map.ready = false;
            map.row = 0;
            for h in &dome {
                if let Some(mut mat) = skies.get_mut(&h.0) {
                    mat.dome.origin.w = 0.0;
                }
            }
            for (_, w) in waters.iter_mut() {
                w.extension.dome.origin.w = 0.0;
            }
        }
        return;
    }
    let eye = views.iter().find(|(_, c)| c.is_active).or_else(|| views.iter().next()).map_or(Vec3::ZERO, |(t, _)| t.translation());
    // Время шейдеров.
    let now = if still() { STILL_AT } else { time.elapsed_secs_wrapped() };
    // Картинка дорисована в прошлом кадре — показываем её и начинаем другую.
    if map.row >= map.size {
        // Первой карте сменять нечего: она видна сразу. И под `MRPG_STILL`: время шейдеров стоит,
        // переход бы не кончился.
        map.shown_at = if map.ready && !still() { now } else { now - 2.0 * FADE_SECS };
        map.ready = true;
        map.back = (map.back + 1) % 3;
        map.row = 0;
        map.cycle += 1;
    }
    let (size, back) = (map.size, map.back);
    let (front, before) = ((back + 2) % 3, (back + 1) % 3);
    let hurry = !map.ready || eye.distance(map.shots[front].0) > FAR_JUMP;
    // Шейдер карты ещё собирается: первая полоска ждёт его. И заново — если камера перенеслась, пока
    // карта рисовалась.
    if !strip.drawn() || eye.distance(map.shots[back].0) > FAR_JUMP {
        map.row = 0;
    }
    if map.row == 0 {
        // Весь круг карта рисуется с одной точки и при одном положении облаков — иначе полоски
        // не сошлись бы друг с другом.
        map.shots[back] = (eye, map.wind);
        strip.map.sky = sky;
        strip.map.view = CloudView { origin: eye.extend(0.0), wind: Vec4::new(map.wind.x, map.wind.y, map.cycle as f32, size as f32), quality: q.extend(0.0).extend(0.0) };
    }
    // Первую карту рисуем быстро (небо ждёт), дальше — понемногу.
    map.due += size as f32 * time.delta_secs() / CYCLE_SECS;
    let rows = if hurry {
        size.div_ceil(16)
    } else if map.due >= MIN_ROWS.min(size - map.row) as f32 {
        (map.due.ceil() as u32).min(size.div_ceil(MAX_PART)).next_multiple_of(sky_strips::GROUP)
    } else {
        0
    }
    .min(size - map.row);
    if rows > 0 {
        // Полоска округлена до целых рабочих групп: лишнее вычитается из следующей.
        map.due = if hurry { 0.0 } else { (map.due - rows as f32).min(0.0) };
    }
    strip.image = map.images[back].clone();
    strip.area = URect::new(0, map.row, size, map.row + rows);
    map.row += rows;
    let (origin, wind) = map.shots[front];
    let shown = &map.images[front];
    let mut want = CloudDome { origin: origin.extend(if map.ready { 1.0 } else { 0.0 }), drift: (map.wind - wind).extend(0.0).extend(0.0), wind: speed.extend(now).extend(0.0) };
    for h in &dome {
        if skies.get(&h.0).is_some_and(|mat| mat.clouds == *shown && mat.dome.keep(&want)) {
            continue;
        }
        if let Some(mut mat) = skies.get_mut(&h.0) {
            mat.clouds = shown.clone();
            want.drift.z = mat.dome.drift.z;
            mat.dome = want;
            mat.clouds_before = map.images[before].clone();
            mat.before = CloudBefore { origin: map.shots[before].0.extend(map.shown_at), drift: (wind - map.shots[before].1).extend(0.0).extend(0.0) };
        }
    }
    // Те же облака отражаются в воде.
    let stale: Vec<_> = waters.iter().filter(|(_, w)| w.extension.clouds.as_ref() != Some(shown) || !w.extension.dome.keep(&want)).map(|(id, _)| id).collect();
    for id in stale {
        if let Some(mut w) = waters.get_mut(id) {
            w.extension.clouds = Some(shown.clone());
            want.drift.z = w.extension.dome.drift.z;
            w.extension.dome = want;
        }
    }
}

//! Панорама дальних гор.
//!
//! Горы на горизонте — это луч по карте высот (десятки шагов, в каждом — несколько слоёв шума)
//! и ещё склон, снег и дымка в найденной точке. Считать так каждую точку неба и каждое отражение
//! в воде в каждом кадре дорого, а горы не меняются: меняется только свет на них, и тот медленно.
//! Поэтому горы рисуются отдельно, в длинную картинку-панораму (`shaders/mountain_map.wesl`:
//! по горизонтали — азимут в сторону суши, по вертикали — высота над горизонтом), понемногу —
//! несколько столбцов за кадр. Купол неба и море эту картинку только читают.

use crate::graphics::{SkyDome, SkyMaterial};
use crate::sky::SkyUniform;
use crate::sky_strips::{self, SkyMap, SkyStripPlugin, Strip};
use bevy::asset::embedded_asset;
use bevy::prelude::*;
use bevy::render::render_resource::AsBindGroup;

/// За сколько секунд панорама перерисовывается целиком (свет на горах меняется медленно).
const CYCLE_SECS: f32 = 8.0;
/// Полоска — не уже этой доли панорамы: столбцы копятся несколько кадров. Луч по горам долгий, и
/// полоска в три столбца держала видеокарту почти столько же (0,45 мс), сколько широкая.
const STRIP_PART: u32 = 128;

/// Что читает шейдер панорамы.
#[derive(AsBindGroup, Debug, Clone)]
pub struct MountainPaint {
    #[uniform(0)]
    pub sky: SkyUniform,
    /// xy — размер панорамы в точках.
    #[uniform(1)]
    pub view: Vec4,
    /// Откуда смотрим (`MountainView` в шейдере).
    #[uniform(2)]
    pub eye: MountainView,
}

/// Горы считаются от игрока: ближние предгорья — настоящая земля (`level/mountains.rs`), и
/// панорама продолжает их только дальше края прорисовки (или края карты).
#[derive(Clone, Copy, Debug, Default, bevy::render::render_resource::ShaderType)]
pub struct MountainView {
    /// xyz — глаз, w — с какого расстояния начинать луч (там стоит купол неба).
    pub eye: Vec4,
    /// Прямоугольник нарисованной земли: xmin, xmax, zmin, zmax.
    pub edge: Vec4,
    /// Дымка у ближних гор: полная до x, сходит к y (м).
    pub fade: Vec4,
}

impl SkyMap for MountainPaint {
    const SHADER: &'static str = "embedded://medieval_rpg/shaders/mountain_map.wesl";
    const NAME: &'static str = "mountain_map";
}

#[derive(Resource)]
pub struct MountainMap {
    image: Handle<Image>,
    size: UVec2,
    /// Сколько столбцов текущего круга уже отдано на отрисовку.
    col: u32,
    /// Сколько столбцов накопилось с прошлой полоски.
    due: f32,
    /// Панорама дорисована хотя бы раз.
    ready: bool,
    /// Откуда начат текущий круг (если игрок ушёл далеко — рисуем заново и быстро).
    from: Vec3,
}

pub struct MountainMapPlugin;

impl Plugin for MountainMapPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "shaders/mountain_map.wesl");
        app.add_plugins(SkyStripPlugin::<MountainPaint>::default()).add_systems(Startup, setup).add_systems(Update, drive);
    }
}

/// Размер панорамы. На куполе неба её точка (около 0,05° на высоких эффектах) — не крупнее точки
/// экрана. Когда горы — настоящая дальняя земля (`far`), панорама видна только в ряби моря, где
/// соседние точки экрана смотрят в разные стороны: там точка вдвое крупнее ничего не меняет, а
/// рисовать вчетверо меньше.
fn size_for(far: bool) -> UVec2 {
    // `MRPG_CLOUD_MAP` (для снимков на программном рендере) уменьшает и её.
    let small = std::env::var("MRPG_CLOUD_MAP").ok().and_then(|s| s.parse::<u32>().ok()).is_some_and(|s| s <= 1024);
    let width = if small || far || crate::settings::startup().effects < 2 { 2048u32 } else { 4096 };
    // По высоте панорама охватывает 0,86 рад (из предгорий главная гряда встаёт высоко).
    UVec2::new(width, width / 6)
}

fn target(images: &mut Assets<Image>, size: UVec2) -> Handle<Image> {
    images.add(sky_strips::map_image::<MountainPaint>(size))
}

fn setup(mut commands: Commands, mut images: ResMut<Assets<Image>>) {
    let size = size_for(crate::settings::startup().far_land);
    let image = target(&mut images, size);
    let paint = MountainPaint { sky: SkyUniform::default(), view: size.as_vec2().extend(0.0).extend(0.0), eye: MountainView::default() };
    commands.insert_resource(Strip::new(paint, image.clone()));
    commands.insert_resource(MountainMap { image, size, col: 0, due: 0.0, ready: false, from: Vec3::splat(f32::MAX) });
}

#[allow(clippy::too_many_arguments)]
fn drive(
    time: Res<Time>,
    map: Option<ResMut<MountainMap>>,
    strip: Option<ResMut<Strip<MountainPaint>>>,
    mut images: ResMut<Assets<Image>>,
    mut skies: ResMut<Assets<SkyMaterial>>,
    mut waters: ResMut<Assets<crate::sky::WaterMaterial>>,
    dome: Query<&MeshMaterial3d<SkyMaterial>, With<SkyDome>>,
    eyes: Query<(&GlobalTransform, &Camera), With<Camera3d>>,
    settings: Res<crate::settings::Settings>,
) {
    let (Some(mut map), Some(mut strip)) = (map, strip) else { return };
    let on = crate::level::active() == crate::level::LevelKind::Chersonesus;
    if on {
        // Дальнюю землю включили или выключили в настройках.
        let size = size_for(crate::far_terrain::far_active());
        if map.size != size {
            map.image = target(&mut images, size);
            (map.size, map.col, map.ready) = (size, 0, false);
            strip.image = map.image.clone();
            strip.map.view = size.as_vec2().extend(0.0).extend(0.0);
        }
        if map.col >= map.size.x {
            map.ready = true;
            map.col = 0;
        }
        let eye = crate::graphics::active_camera(&eyes).map(|c| c.translation()).unwrap_or(Vec3::ZERO);
        // Ушёл далеко (новое место, телепорт) — старая панорама врёт: прячем её и рисуем заново.
        if eye.distance(map.from) > 150.0 {
            map.ready = false;
            map.col = 0;
            map.from = eye;
        }
        // Шейдер панорамы ещё собирается: первые столбцы ждут его.
        if !strip.drawn() {
            map.col = 0;
        }
        // Свет и дымка — на начало круга (за круг они почти не меняются).
        if map.col == 0 {
            strip.map.sky = crate::graphics::mood().sky_uniform();
        }
        // Глаз — каждый кадр (столбцы, нарисованные в разных кадрах, сходятся на шагах игрока).
        strip.map.eye = view_from(eye, &settings);
        // Первую панораму рисуем быстро (небо ждёт), дальше — понемногу.
        map.due += map.size.x as f32 * time.delta_secs() / CYCLE_SECS;
        let cols = if !map.ready {
            map.size.x / 16
        } else if map.due >= (map.size.x / STRIP_PART) as f32 {
            (map.due as u32).min(map.size.x / 64) / sky_strips::GROUP * sky_strips::GROUP
        } else {
            0
        }
        .min(map.size.x - map.col);
        if cols > 0 {
            // Полоска — из целых рабочих групп, остаток достанется следующей.
            map.due = (map.due - cols as f32).clamp(0.0, sky_strips::GROUP as f32);
        }
        strip.area = URect::new(map.col, 0, map.col + cols, map.size.y);
        map.col += cols;
    } else {
        strip.area = URect::default();
        map.ready = false;
        map.col = 0;
    }
    // Купол и море читают готовую панораму (drift.z — готова ли она). Когда горы — настоящая
    // дальняя земля (far_terrain.rs), купол их не рисует: панорама остаётся только для
    // отражений в море.
    let flag = if on && map.ready { 1.0 } else { 0.0 };
    let dome_flag = if crate::far_terrain::far_active() { 0.0 } else { flag };
    for h in &dome {
        if let Some(sky) = skies.get(&h.0)
            && (sky.dome.drift.z != dome_flag || sky.mountains != map.image)
            && let Some(mut sky) = skies.get_mut(&h.0)
        {
            sky.mountains = map.image.clone();
            sky.dome.drift.z = dome_flag;
        }
    }
    let stale: Vec<_> = waters.iter().filter(|(_, w)| w.extension.dome.drift.z != flag || w.extension.mountains.as_ref() != Some(&map.image)).map(|(id, _)| id).collect();
    for id in stale {
        if let Some(mut w) = waters.get_mut(id) {
            w.extension.mountains = Some(map.image.clone());
            w.extension.dome.drift.z = flag;
        }
    }
}

/// Вид на горы из точки `eye`: луч начинается у купола неба (за ним уже не рисует камера) или
/// раньше — где кончается земля карты.
fn view_from(eye: Vec3, settings: &crate::settings::Settings) -> MountainView {
    let dome = crate::graphics::sky_dome_radius(settings);
    if crate::far_terrain::far_active() {
        // Только для отражений: луч от купола, без края карты и без дымки у него (земля за
        // краем есть везде — дальняя).
        return MountainView { eye: eye.extend(dome), edge: Vec4::new(-1e6, 1e6, -1e6, 1e6), fade: Vec4::ZERO };
    }
    let half = crate::level::WORLD_HALF;
    MountainView {
        eye: eye.extend(dome),
        edge: Vec4::new(-half, half, -half, crate::level::mountains::MESH_SOUTH),
        fade: Vec4::new(dome, dome + 700.0, 0.0, 0.0),
    }
}

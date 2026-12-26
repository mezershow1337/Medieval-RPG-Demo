//! Правки шейдеров Bevy: свет считается только там, где он есть, а закрытое стенами отсеивается
//! точнее. Картинка та же.
//!
//! Расчёт света Bevy общий для всех материалов игры — стен, земли, листвы, людей, вещей, — и
//! делает для каждой точки кадра работу, которая ни на что не влияет:
//!
//! - Тени (восемь выборок из карты теней) читаются раньше, чем станет известно, падает ли свет
//!   на поверхность. Стена, отвёрнутая от солнца, и грань, отвёрнутая от факела, света не
//!   получают при любой тени. У листвы (она просвечивает) теней две — на лицевую и на обратную
//!   сторону, а свет падает только на одну. Теперь сначала считается свет, и тень читается,
//!   только если он не ноль.
//! - Лампы раскладываются по клеткам кадра с запасом, и в клетку попадают лампы, которые до точки
//!   не достают: там множитель расстояния — ровно ноль. Такие лампы пропускаем сразу.
//! - Свет неба Bevy ищет в цикле по пробам отражений, стоящим в мире, и только потом берёт карту
//!   неба камеры. Проб в мире у игры нет (только `EnvironmentMapLight` у камеры), а поиск держал
//!   в регистрах видеокарты матрицу пробы и из-за неё RX 580 вела меньше точек сразу. Карту неба
//!   камеры берём прямо — та же формула, что у Bevy для видеокарт без массивов текстур.
//!
//! Отсев закрытого (occlusion culling): меш не рисуется, если вся его рамка на экране лежит дальше
//! того, что уже нарисовано.
//!
//! - Bevy берёт глубину под рамкой из мипа, где рамка не больше одной клетки, и смотрит на четыре
//!   клетки — это участок экрана в 4–16 раз больше самой рамки. Стоит в него попасть кусочку неба,
//!   и меш рисуется. Из села Фоки город за стеной — полоска в два десятка пикселей под небом, и
//!   видеокарта рисовала его весь, до утвари внутри домов. Теперь — самый мелкий мип, где под
//!   рамкой не больше [`CULL_CELLS`] клеток, и ровно эти клетки.
//! - Дальняя земля ложится у самого купола неба (`far_clip` в far_land.wesl), то есть
//!   ближе, чем стоит её рамка, и для видеокарты у неё рамки не было вовсе: горы до горизонта
//!   рисовались целиком и за домами. Теперь рамка есть (`far_terrain::drawn_box`), а сравниваются
//!   расстояния — с тем же поджатием, что у вершин.
//!
//! Затемнение углов кадра (виньетка) у Bevy — отдельный проход на весь экран прямо перед переводом
//! цвета в экранный. Это одно умножение, и делается оно теперь в том же проходе, что и перевод.
//!
//! Место вершины на экране помечено `@invariant`: предпроход и основной проход получают его до
//! бита одинаковым, и листва красится только там, где глубина ровно та же (`vegetation.rs`).
//!
//! Правится текст, вшитый самим Bevy: места правок ищутся по точному куску кода. Если Bevy
//! обновится и куска не станет, шейдер остаётся как у Bevy (в журнале — предупреждение), а тест
//! `bevy_sources_still_match` это покажет сразу.
//!
//! `MRPG_BEVY_LIGHT=1` — свет как у Bevy, `MRPG_BEVY_CULL=1` — отсев, `MRPG_BEVY_LEAF=1` — глубина
//! листвы, `MRPG_BEVY_VIGNETTE=1` — виньетка (для замеров «до/после»).

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use bevy::asset::AssetServer;
use bevy::asset::io::embedded::EmbeddedAssetRegistry;
use bevy::prelude::*;

/// Расчёт света точки (`apply_pbr_lighting`).
const LIGHTING: &str = "bevy_pbr/render/pbr_functions.wesl";
/// Свет неба из карты окружения.
const SKY: &str = "bevy_pbr/light_probe/environment_map.wesl";
/// Отсев мешей на видеокарте.
const CULLING: &str = "bevy_pbr/render/mesh_preprocess.wesl";

/// Место вершины на экране в основном проходе и в предпроходе (`VertexOutput`).
const MAIN_IO: &str = "bevy_pbr/render/forward_io.wesl";
const PREPASS_IO: &str = "bevy_pbr/prepass/io.wesl";

/// Перевод цвета в экранный.
const TONEMAPPING: &str = "bevy_core_pipeline/tonemapping/tonemapping_frag.wesl";

/// Выключатель правки глубины листвы.
pub const LEAF_SWITCH: &str = "MRPG_BEVY_LEAF";

/// Правка выключена (`<имя>=1`): как у Bevy.
pub fn as_in_bevy(switch: &str) -> bool {
    std::env::var(switch).is_ok_and(|v| v.trim() == "1")
}

/// Исправленные шейдеры Bevy и выключатель каждого.
const PATCHES: [(&str, &str); 6] = [
    (LIGHTING, "MRPG_BEVY_LIGHT"),
    (SKY, "MRPG_BEVY_LIGHT"),
    (CULLING, "MRPG_BEVY_CULL"),
    (MAIN_IO, LEAF_SWITCH),
    (PREPASS_IO, LEAF_SWITCH),
    (TONEMAPPING, "MRPG_BEVY_VIGNETTE"),
];

/// Виньетку рисует перевод цвета, отдельный проход Bevy не нужен.
static OWN_VIGNETTE: AtomicBool = AtomicBool::new(false);

/// Углы кадра уже затемняет правка к [`TONEMAPPING`]: камере не нужна `Vignette` Bevy.
pub fn draws_vignette() -> bool {
    OWN_VIGNETTE.load(Ordering::Relaxed)
}

pub struct BevyShadersPlugin;

impl Plugin for BevyShadersPlugin {
    fn build(&self, app: &mut App) {
        app.add_observer(no_spot_lights);
    }

    // В `finish`: шейдеры Bevy к этому времени уже вшиты, а конвейеры ещё не собирались.
    fn finish(&self, app: &mut App) {
        for (path, switch) in PATCHES {
            if as_in_bevy(switch) {
                info!("{path}: как у Bevy ({switch}=1)");
                continue;
            }
            let Some(patched) = embedded_text(app.world(), path).and_then(|src| patch(path, &src)) else {
                warn!("Правка к {path} не подошла, остаётся шейдер Bevy");
                continue;
            };
            app.world().resource::<EmbeddedAssetRegistry>().insert_asset(path.into(), Path::new(path), patched.into_bytes());
            // Bevy начинает читать свои шейдеры при запуске — перечитываем.
            app.world().resource::<AssetServer>().reload(format!("embedded://{path}"));
            if path == TONEMAPPING {
                OWN_VIGNETTE.store(true, Ordering::Relaxed);
            }
        }
    }
}

/// Прожекторов в игре нет, и расчёт их света в шейдеры не входит (`SPOT_LIGHTS` в `pbr_functions.wesl`
/// из `vendor/bevy_pbr`). Если прожектор появится, он молча не светил бы.
fn no_spot_lights(event: On<Add<SpotLight>>) {
    error!("Прожектор {} не светит: включите в шейдерах `SPOT_LIGHTS` (vendor/bevy_pbr/src/render/pbr_functions.wesl)", event.entity);
}

/// Текст шейдера, вшитого в программу.
fn embedded_text(world: &World, path: &str) -> Option<String> {
    let source = world.resource::<AssetServer>().get_source("embedded").ok()?;
    let mut bytes = Vec::new();
    bevy::tasks::block_on(async {
        let mut reader = source.reader().read(Path::new(path)).await.ok()?;
        reader.read_to_end(&mut bytes).await.ok()
    })?;
    String::from_utf8(bytes).ok()
}

/// Исправленный шейдер Bevy; `None` — в тексте нет места правки (или оно не одно).
fn patch(path: &str, src: &str) -> Option<String> {
    // Исходники Bevy из crates.io — с \n, но на Windows не полагаемся на это.
    let src = src.replace("\r\n", "\n");
    match path {
        LIGHTING => LIGHTING_EDITS.iter().try_fold(src, |text, (from, to)| replace_once(&text, from, to)),
        SKY => {
            let text = replace_between(&src, SKY_FROM, SKY_TO, SKY_RADIANCES)?;
            replace_once(&text, SKY_EARLY_OUT, "")
        }
        CULLING => {
            let text = replace_between(&src, CULL_FROM, CULL_TO, CULL_TEST)?;
            replace_once(&text, CULL_FNS_BEFORE, &format!("{}{CULL_FNS_BEFORE}", cull_functions()))
        }
        MAIN_IO | PREPASS_IO => replace_once(&src, POSITION_OUT, POSITION_OUT_INVARIANT),
        TONEMAPPING => replace_once(&src, HDR_COLOR, &format!("{}{}", HDR_COLOR.replacen("let", "var", 1), vignette())),
        _ => None,
    }
}

/// Цвет точки до перевода в экранный.
const HDR_COLOR: &str = "    let hdr_color = textureSample(hdr_texture, hdr_sampler, in.uv);\n";

/// Виньетка Bevy (`vignette.wesl`) с нашими значениями: она круглая, посередине и поджата к краям
/// кадра, так что от сторон кадра не зависит — остаётся расстояние до середины в долях экрана.
fn vignette() -> String {
    let v = crate::graphics::VIGNETTE;
    assert!(v.smoothness == 3.0);
    format!(
        "    // MRPG: углы кадра темнее (вместо отдельного прохода Bevy).
    let from_center = in.uv - 0.5;
    let inside = saturate(1.0 - dot(from_center, from_center) * {:?});
    hdr_color = vec4(hdr_color.rgb * (1.0 - (1.0 - inside * inside * inside) * {:?}), 1.0);
",
        1.0 / (v.radius * v.radius),
        v.intensity
    )
}

fn replace_once(text: &str, from: &str, to: &str) -> Option<String> {
    (text.matches(from).count() == 1).then(|| text.replacen(from, to, 1))
}

/// Заменяет всё от `from` до `to`; сами метки остаются.
fn replace_between(text: &str, from: &str, to: &str, with: &str) -> Option<String> {
    let start = text.find(from)? + from.len();
    let end = start + text[start..].find(to)?;
    Some(format!("{}{with}{}", &text[..start], &text[end..]))
}

const POSITION_OUT: &str = "    /// and `frag coord` when used as a fragment stage input\n    @builtin(position) position: vec4<f32>,\n";
const POSITION_OUT_INVARIANT: &str = "    /// and `frag coord` when used as a fragment stage input\n    // MRPG: до бита одинаково в обоих проходах.\n    @invariant @builtin(position) position: vec4<f32>,\n";

const LIGHTING_EDITS: &[(&str, &str)] = &[
    // Лампы: недостающие — мимо, свет — раньше тени.
    (
        "            i < clusterable_object_index_ranges.first_spot_light_index_offset;
            i = i + 1u) {
        let light_id = clustering::get_clusterable_object_id(i);
",
        "            i < clusterable_object_index_ranges.first_spot_light_index_offset;
            i = i + 1u) {
        let light_id = clustering::get_clusterable_object_id(i);

        // MRPG: лампа дальше своего радиуса не светит (`getDistanceAttenuation` там — ровно ноль).
        // У листвы обратная сторона отстоит на `thickness`: при нуле это та же точка. Остальным
        // толщина не нужна вовсе, и спрашивать её нельзя: ради неё каждая точка читала бы матрицу меша.
        @if(STANDARD_MATERIAL_DIFFUSE_TRANSMISSION)
        let mrpg_one_point = thickness == 0.0;
        @else
        let mrpg_one_point = true;
        let mrpg_to_light = view_bindings::clustered_lights.data[light_id].position_radius.xyz - in.world_position.xyz;
        if (mrpg_one_point && dot(mrpg_to_light, mrpg_to_light) * view_bindings::clustered_lights.data[light_id].color_inverse_square_range.w >= 1.0) {
            continue;
        }
",
    ),
    (
        "        var shadow: f32 = 1.0;
        if ((in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u
                && (view_bindings::clustered_lights.data[light_id].flags & mesh_view_types::POINT_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u) {
            shadow = shadows::fetch_point_shadow(",
        "        // MRPG: сначала свет, тень — только если он есть.
        let light_contrib = lighting::point_light(light_id, &lighting_input, enable_diffuse, true);

        var shadow: f32 = 1.0;
        if (any(light_contrib != vec3<f32>(0.0)) && (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u
                && (view_bindings::clustered_lights.data[light_id].flags & mesh_view_types::POINT_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u) {
            shadow = shadows::fetch_point_shadow(",
    ),
    (
        "        let light_contrib = lighting::point_light(light_id, &lighting_input, enable_diffuse, true);
        direct_light += light_contrib * shadow;",
        "        direct_light += light_contrib * shadow;",
    ),
    (
        "        var transmitted_shadow: f32 = 1.0;
        if ((in.flags & (MESH_FLAGS_SHADOW_RECEIVER_BIT | MESH_FLAGS_TRANSMITTED_SHADOW_RECEIVER_BIT)) == (MESH_FLAGS_SHADOW_RECEIVER_BIT | MESH_FLAGS_TRANSMITTED_SHADOW_RECEIVER_BIT)
                && (view_bindings::clustered_lights.data[light_id].flags & mesh_view_types::POINT_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u) {
            transmitted_shadow = shadows::fetch_point_shadow(",
        "        let transmitted_light_contrib =
            lighting::point_light(light_id, &transmissive_lighting_input, enable_diffuse, true);

        var transmitted_shadow: f32 = 1.0;
        if (any(transmitted_light_contrib != vec3<f32>(0.0))
                && (in.flags & (MESH_FLAGS_SHADOW_RECEIVER_BIT | MESH_FLAGS_TRANSMITTED_SHADOW_RECEIVER_BIT)) == (MESH_FLAGS_SHADOW_RECEIVER_BIT | MESH_FLAGS_TRANSMITTED_SHADOW_RECEIVER_BIT)
                && (view_bindings::clustered_lights.data[light_id].flags & mesh_view_types::POINT_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u) {
            transmitted_shadow = shadows::fetch_point_shadow(",
    ),
    (
        "        let transmitted_light_contrib =
            lighting::point_light(light_id, &transmissive_lighting_input, enable_diffuse, true);
        transmitted_light += transmitted_light_contrib * transmitted_shadow;",
        "        transmitted_light += transmitted_light_contrib * transmitted_shadow;",
    ),
    // Солнце и луна.
    (
        "        var shadow: f32 = 1.0;
        if ((in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u
                && (view_bindings::lights.directional_lights[i].flags & mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u) {",
        "        // MRPG: сначала свет, тень — только если он есть.
        var light_contrib = lighting::directional_light(i, &lighting_input, enable_diffuse);

        var shadow: f32 = 1.0;
        var mrpg_shaded = any(light_contrib != vec3<f32>(0.0));
        // Эту же тень берёт свечение дымки (`fog_shadow`).
        @if(FOG_SHADOW_FROM_LIGHT && DISTANCE_FOG)
        mrpg_shaded = mrpg_shaded || (i == 0u && fog_needs_shadow(in.world_position.xyz, view_bindings::lights.directional_lights[i].direction_to_light));
        if (mrpg_shaded && (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u
                && (view_bindings::lights.directional_lights[i].flags & mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u) {",
    ),
    (
        "        var light_contrib = lighting::directional_light(i, &lighting_input, enable_diffuse);

        @if(DIRECTIONAL_LIGHT_SHADOW_MAP_DEBUG_CASCADES)",
        "        @if(DIRECTIONAL_LIGHT_SHADOW_MAP_DEBUG_CASCADES)",
    ),
    (
        "        var transmitted_shadow: f32 = 1.0;
        if ((in.flags & (MESH_FLAGS_SHADOW_RECEIVER_BIT | MESH_FLAGS_TRANSMITTED_SHADOW_RECEIVER_BIT)) == (MESH_FLAGS_SHADOW_RECEIVER_BIT | MESH_FLAGS_TRANSMITTED_SHADOW_RECEIVER_BIT)
                && (view_bindings::lights.directional_lights[i].flags & mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u) {",
        "        let transmitted_light_contrib =
            lighting::directional_light(i, &transmissive_lighting_input, enable_diffuse);

        var transmitted_shadow: f32 = 1.0;
        if (any(transmitted_light_contrib != vec3<f32>(0.0))
                && (in.flags & (MESH_FLAGS_SHADOW_RECEIVER_BIT | MESH_FLAGS_TRANSMITTED_SHADOW_RECEIVER_BIT)) == (MESH_FLAGS_SHADOW_RECEIVER_BIT | MESH_FLAGS_TRANSMITTED_SHADOW_RECEIVER_BIT)
                && (view_bindings::lights.directional_lights[i].flags & mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u) {",
    ),
    (
        "        let transmitted_light_contrib =
            lighting::directional_light(i, &transmissive_lighting_input, enable_diffuse);
        transmitted_light += transmitted_light_contrib * transmitted_shadow;",
        "        transmitted_light += transmitted_light_contrib * transmitted_shadow;",
    ),
];

const SKY_FROM: &str = "@if(MULTIPLE_LIGHT_PROBES_IN_ARRAY)\n";
const SKY_TO: &str = "@else   // MULTIPLE_LIGHT_PROBES_IN_ARRAY\n";

/// Как вариант Bevy «только карта неба камеры», но карта берётся из массива текстур.
const SKY_RADIANCES: &str = "
// MRPG: проб отражений в мире нет, берём карту неба камеры сразу, без поиска по пробам.
fn compute_radiances(
    input: LayerLightingInput,
    clusterable_object_index_ranges: ptr<function, ClusterableObjectIndexRanges>,
    world_position: vec3<f32>,
    found_diffuse_indirect: bool,
) -> EnvironmentMapRadiances {
    var radiances: EnvironmentMapRadiances;
    radiances.irradiance = vec3(0.0);
    radiances.radiance = vec3(0.0);
    let cubemap = light_probes.view_cubemap_index;
    if (cubemap < 0) {
        return radiances;
    }
    let intensity = light_probes.intensity_for_view;

    var enable_diffuse = !found_diffuse_indirect;
    @if(LIGHTMAP)
    enable_diffuse = enable_diffuse && light_probes.view_environment_map_affects_lightmapped_mesh_diffuse != 0u;

    // Карта неба не повёрнута (`sky::sky_environment_light`): поворот на ноль — тридцать лишних команд
    // на точку. Кубические карты левые, поэтому z с обратным знаком.
    if (enable_diffuse) {
        var irradiance_sample_dir = input.N;
        irradiance_sample_dir.z = -irradiance_sample_dir.z;
        radiances.irradiance = textureSampleLevel(
            bindings::diffuse_environment_maps[cubemap],
            bindings::environment_map_sampler,
            irradiance_sample_dir,
            0.0).rgb * intensity;
    }

    var radiance_sample_dir = radiance_sample_direction(input.N, input.R, input.roughness);
    radiance_sample_dir.z = -radiance_sample_dir.z;
    let radiance_level = input.perceptual_roughness * f32(light_probes.smallest_specular_mip_level_for_view);
    radiances.radiance = textureSampleLevel(
        bindings::specular_environment_maps[cubemap],
        bindings::environment_map_sampler,
        radiance_sample_dir,
        radiance_level).rgb * intensity;
    return radiances;
}

";

/// Выход, когда карта неба чёрная: дальше всё умножается на неё, и ноль получается и без него. А с
/// ним у листвы видеокарта читала отражение обратной стороны, которое ни во что не входит.
const SKY_EARLY_OUT: &str = "    if (all(radiances.irradiance == vec3(0.0)) && all(radiances.radiance == vec3(0.0))) {
        out.diffuse = vec3(0.0);
        out.specular = vec3(0.0);
        return out;
    }
";

/// Проверка «закрыт ли меш» в `mesh_preprocess.wesl`: от рамки на экране до ветки закрытых.
const CULL_FROM: &str = "    max_depth_view = min(-view.clip_from_view[3][2], max_depth_view);\n";
const CULL_TO: &str = " {\n@if(EARLY_PHASE) {\n        // If this is the early phase, we need to make a note of this mesh so\n";

const CULL_TEST: &str = "
    // MRPG: рамка сравнивается с глубиной точно под ней (bevy_shaders.rs).
    @if(EARLY_PHASE)
    let max_depth_ndc = prev_view_z_to_depth_ndc(max_depth_view);
    @else   // EARLY_PHASE
    let max_depth_ndc = view_z_to_depth_ndc(max_depth_view);

    // Меш, который не режется краем кадра, может рисоваться не там, где стоит (дальняя земля).
    let mrpg_moved = (current_input[input_index].flags & MESH_FLAGS_NO_FRUSTUM_CULLING_BIT) != 0u;
    var mrpg_away = 0.0;
    if (mrpg_moved) {
        let center = (world_from_local * vec4(aabb_center, 1.0)).xyz;
        let half = abs(world_from_local[0].xyz) * aabb_half_extents.x
            + abs(world_from_local[1].xyz) * aabb_half_extents.y
            + abs(world_from_local[2].xyz) * aabb_half_extents.z;
        // Запас 5 % и метр: дрожание кадра (TAA) и глубина посреди крупных треугольников
        // (`MAX_LEG` в far_terrain.rs).
        mrpg_away = mrpg_squeezed(length(max(abs(view.world_position - center) - half, vec3(0.0))) * 0.95 - 1.0);
    }

    @if(EARLY_PHASE)
    let mrpg_view_from_local = previous_view_uniforms.view_from_world * previous_world_from_local;
    @else   // EARLY_PHASE
    let mrpg_view_from_local = view.view_from_world * world_from_local;

    // Are we culled out?
    if (aabb_half_extents.x < 1.0e30 && mrpg_hidden(aabb, max_depth_ndc, mrpg_moved, mrpg_away, mrpg_view_from_local, aabb_center, aabb_half_extents))";

/// Перед чем вставить функции отсева.
const CULL_FNS_BEFORE: &str = "@if(FRUSTUM_CULLING)\n/// Returns true if the view frustum intersects an oriented bounding box (OBB).\n";

/// Сколько клеток глубины смотреть под рамкой, не больше.
pub const CULL_CELLS: usize = 128;

fn cull_functions() -> String {
    CULL_FNS
        .replace("CELLS_MAX", &CULL_CELLS.to_string())
        .replace("DOME_SHARE", &format!("{:?}", crate::settings::SKY_SHARE))
        .replace("DOME_MAX", &format!("{:?}", crate::graphics::SKY_RADIUS))
        .replace("LAYER_FROM", &format!("{:?}", crate::graphics::FAR_LAYER.0))
        .replace("LAYER_TO", &format!("{:?}", crate::graphics::FAR_LAYER.1))
}

/// Глубина обратная (ближе — больше), в клетке пирамиды — самая дальняя.
const CULL_FNS: &str = "@if(OCCLUSION_CULLING)
/// MRPG: расстояние, на котором рисуется дальняя земля (`far_clip` в far_land.wesl).
fn mrpg_squeezed(d: f32) -> f32 {
    // Дальняя грань кадра стоит на дальности прорисовки, купол неба — чуть ближе (graphics.rs).
    let dome = min(dot(vec4(view.world_position, 1.0), view.frustum[5]) * DOME_SHARE, DOME_MAX);
    let s0 = dome * LAYER_FROM;
    if (d <= s0) {
        return d;
    }
    return s0 + dome * (LAYER_TO - LAYER_FROM) * log(d / s0) / log(max(52800.0 / s0, 2.0));
}

@if(OCCLUSION_CULLING)
/// MRPG: закрыт ли меш. `rect` — рамка на экране (доли кадра), `depth` — её ближняя глубина;
/// у меша, который рисуется не там, где стоит (`moved`), вместо глубины — расстояние `away`.
/// `view_from_local`, `center`, `half` — сама рамка меша в осях камеры.
fn mrpg_hidden(rect_uv: vec4<f32>, depth: f32, moved: bool, away: f32, view_from_local: mat4x4<f32>, center: vec3<f32>, half: vec3<f32>) -> bool {
    @if(EARLY_PHASE)
    let clip_from_view = previous_view_uniforms.clip_from_view;
    @else   // EARLY_PHASE
    let clip_from_view = view.clip_from_view;
    // Рамка задевает камеру (на экране её нет) или камера без перспективы.
    if (depth >= 0.999 || clip_from_view[3][3] == 1.0) {
        return false;
    }
    let rect = clamp(rect_uv, vec4(0.0), vec4(1.0));
    // Самый мелкий мип, где под рамкой не больше CELLS_MAX клеток.
    let coarsest = i32(textureNumLevels(depth_pyramid)) - 1;
    // Размер мипа считаем сами (стороны пирамиды — степени двойки): спрашивать его у текстуры дольше, а lavapipe
    // отвечает сразу восьми соседним мешам размером мипа первого из них.
    let full = vec2<i32>(textureDimensions(depth_pyramid, 0));
    let area = (rect.zw - rect.xy) * vec2<f32>(full);
    var level = clamp(i32(log2(max(area.x * area.y / CELLS_MAX.0, 1.0)) * 0.5), 0, coarsest);
    var size = vec2<i32>(1);
    var first = vec2<i32>(0);
    var last = vec2<i32>(0);
    loop {
        size = max(full >> vec2(u32(level)), vec2(1));
        first = min(vec2<i32>(rect.xy * vec2<f32>(size)), size - 1);
        last = min(vec2<i32>(rect.zw * vec2<f32>(size)), size - 1);
        if ((last.x - first.x + 1) * (last.y - first.y + 1) <= CELLS_MAX || level >= coarsest) {
            break;
        }
        level += 1;
    }
    // Лучи — для расстояния до закрывающего.
    let ray_scale = vec2(1.0 / clip_from_view[0][0], 1.0 / clip_from_view[1][1]);
    let near = clip_from_view[3][2];
    // Глубина плоскости линейна по экрану, поэтому у каждой клетки — своя ближняя глубина рамки:
    // `front` — самая ближняя в клетке у граней, повёрнутых к камере (рамка за всеми тремя
    // сразу), `leave` — самая дальняя у граней, где луч из рамки выходит (вышел раньше, чем вошёл, —
    // рамки в этой клетке нет). Число клетки по x и y, единица.
    var front = array<vec3<f32>, 3>(vec3(0.0, 0.0, 1.0e30), vec3(0.0, 0.0, 1.0e30), vec3(0.0, 0.0, 1.0e30));
    var leave = array<vec3<f32>, 3>(vec3(0.0, 0.0, -1.0e30), vec3(0.0, 0.0, -1.0e30), vec3(0.0, 0.0, -1.0e30));
    if (!moved) {
        let c = (view_from_local * vec4(center, 1.0)).xyz;
        // Рамка с запасом: сантиметр и 0,2 мм на метр дальности (точность чисел).
        let pad = 0.01 + 2.0e-4 * length(c);
        let cell_size = 1.0 / vec2<f32>(size);
        for (var k = 0u; k < 3u; k += 1u) {
            let across = cross(view_from_local[(k + 1u) % 3u].xyz, view_from_local[(k + 2u) % 3u].xyz);
            let n = across / max(length(across), 1.0e-20);
            let middle = dot(n, c);
            let reach = abs(dot(n, view_from_local[k].xyz)) * half[k] + pad;
            if (abs(middle) <= reach) {
                // Камера между гранями: обе не перед ней.
                continue;
            }
            // Глубина по экрану: при x и y кадра (−1…1) и в его середине.
            let line = near * vec3(n.xy * ray_scale, dot(n.xy * ray_scale, clip_from_view[2].xy) - n.z);
            // То же по клеткам: при номере клетки по x и y и в середине нулевой.
            let by_cell = vec3(line.x * 2.0 * cell_size.x, -line.y * 2.0 * cell_size.y, line.x * (cell_size.x - 1.0) + line.y * (1.0 - cell_size.y) + line.z);
            // От середины клетки до края.
            let edge = dot(abs(line.xy), cell_size);
            let enter = 1.0 / (middle - sign(middle) * reach);
            let far_side = 1.0 / (middle + sign(middle) * reach);
            front[k] = by_cell * enter + vec3(0.0, 0.0, edge * abs(enter));
            leave[k] = by_cell * far_side - vec3(0.0, 0.0, edge * abs(far_side));
        }
    }
    for (var y = first.y; y <= last.y; y += 1) {
        for (var x = first.x; x <= last.x; x += 1) {
            let occluder = textureLoad(depth_pyramid, vec2<i32>(x, y), level).x;
            if (moved) {
                // Самый косой луч клетки: дальше `near / occluder * k` закрывающего в ней нет.
                let a = abs(vec2(f32(x), f32(y)) / vec2<f32>(size) * 2.0 - 1.0);
                let b = abs(vec2(f32(x + 1), f32(y + 1)) / vec2<f32>(size) * 2.0 - 1.0);
                let ray = max(a, b) * ray_scale;
                if (!(near * sqrt(1.0 + dot(ray, ray)) < away * occluder)) {
                    return false;
                }
            } else {
                let cell = vec3(f32(x), f32(y), 1.0);
                let nearest = min(min(depth, dot(cell, front[0])), min(dot(cell, front[1]), dot(cell, front[2])));
                let gone = max(max(dot(cell, leave[0]), dot(cell, leave[1])), dot(cell, leave[2]));
                if (!(nearest < max(occluder, gone))) {
                    return false;
                }
            }
        }
    }
    return true;
}

";

#[cfg(test)]
mod tests {
    use super::*;

    /// Исходник Bevy (`крейт/путь`), с которым собирается игра: свой из `vendor` или из crates.io.
    fn bevy_source(path: &str) -> Option<String> {
        let (krate, path) = path.split_once('/')?;
        let vendored = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("vendor/{krate}/src")).join(path);
        if let Ok(src) = std::fs::read_to_string(vendored) {
            return Some(src);
        }
        let lock = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.lock")).ok()?;
        let version = lock.split(&format!("name = \"{krate}\"\nversion = \"")).nth(1)?.split('"').next()?;
        let cargo = std::env::var_os("CARGO_HOME").map(std::path::PathBuf::from).or_else(|| {
            Some(Path::new(&std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))?).join(".cargo"))
        })?;
        std::fs::read_dir(cargo.join("registry/src")).ok()?.flatten().find_map(|index| {
            let file = index.path().join(format!("{krate}-{version}/src")).join(path);
            std::fs::read_to_string(file).ok()
        })
    }

    #[test]
    fn bevy_sources_still_match() {
        for (path, _) in PATCHES {
            let Some(src) = bevy_source(path) else {
                eprintln!("исходников Bevy рядом нет, {path} не проверен");
                continue;
            };
            let out = patch(path, &src).unwrap_or_else(|| panic!("правка к {path} не подошла к этой версии Bevy"));
            assert!(out.contains("MRPG"));
            assert_eq!(out.matches('{').count(), out.matches('}').count(), "{path}: скобки не сошлись");
        }
    }

    /// Тень любого света читается после самого света.
    #[test]
    fn light_comes_before_its_shadow() {
        let Some(src) = bevy_source(LIGHTING) else { return };
        let out = patch(LIGHTING, &src).unwrap();
        let at = |s: &str| out.find(s).unwrap_or_else(|| panic!("нет «{s}»"));
        assert!(at("lighting::point_light(light_id, &lighting_input") < at("shadow = shadows::fetch_point_shadow(light_id, in.world_position"));
        assert!(at("lighting::directional_light(i, &lighting_input") < at("shadow = shadows::fetch_directional_shadow(i, in.world_position"));
        assert!(at("lighting::point_light(light_id, &transmissive_lighting_input") < at("transmitted_shadow = shadows::fetch_point_shadow"));
        assert!(at("lighting::directional_light(i, &transmissive_lighting_input") < at("transmitted_shadow = shadows::fetch_directional_shadow"));
        for call in ["lighting::point_light(light_id, &", "lighting::directional_light(i, &"] {
            assert_eq!(out.matches(call).count(), 2, "{call}");
        }
    }
}

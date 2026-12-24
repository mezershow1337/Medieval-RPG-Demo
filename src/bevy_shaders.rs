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
//! Место вершины на экране помечено `@invariant`: предпроход и основной проход получают его до
//! бита одинаковым, и листва красится только там, где глубина ровно та же (`vegetation.rs`).
//!
//! Правится текст, вшитый самим Bevy: места правок ищутся по точному куску кода. Если Bevy
//! обновится и куска не станет, шейдер остаётся как у Bevy (в журнале — предупреждение), а тест
//! `bevy_sources_still_match` это покажет сразу.
//!
//! `MRPG_BEVY_LIGHT=1` — свет как у Bevy, `MRPG_BEVY_CULL=1` — отсев, `MRPG_BEVY_LEAF=1` — глубина
//! листвы (для замеров «до/после»).

use std::path::Path;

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

/// Выключатель правки глубины листвы.
pub const LEAF_SWITCH: &str = "MRPG_BEVY_LEAF";

/// Правка выключена (`<имя>=1`): как у Bevy.
pub fn as_in_bevy(switch: &str) -> bool {
    std::env::var(switch).is_ok_and(|v| v.trim() == "1")
}

/// Исправленные шейдеры Bevy и выключатель каждого.
const PATCHES: [(&str, &str); 5] = [(LIGHTING, "MRPG_BEVY_LIGHT"), (SKY, "MRPG_BEVY_LIGHT"), (CULLING, "MRPG_BEVY_CULL"), (MAIN_IO, LEAF_SWITCH), (PREPASS_IO, LEAF_SWITCH)];

pub struct BevyShadersPlugin;

impl Plugin for BevyShadersPlugin {
    fn build(&self, _app: &mut App) {}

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
        }
    }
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
        _ => None,
    }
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
        // У листвы обратная сторона отстоит на `thickness`: при нуле это та же точка.
        let mrpg_to_light = view_bindings::clustered_lights.data[light_id].position_radius.xyz - in.world_position.xyz;
        if (thickness == 0.0 && dot(mrpg_to_light, mrpg_to_light) * view_bindings::clustered_lights.data[light_id].color_inverse_square_range.w >= 1.0) {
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
        if (any(light_contrib != vec3<f32>(0.0)) && (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u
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

    // Кубические карты левые, поэтому z с обратным знаком.
    if (enable_diffuse) {
        var irradiance_sample_dir = quat_rotate(light_probes.view_rotation, input.N);
        irradiance_sample_dir.z = -irradiance_sample_dir.z;
        radiances.irradiance = textureSampleLevel(
            bindings::diffuse_environment_maps[cubemap],
            bindings::environment_map_sampler,
            irradiance_sample_dir,
            0.0).rgb * intensity;
    }

    var radiance_sample_dir = quat_rotate(light_probes.view_rotation, radiance_sample_direction(input.N, input.R, input.roughness));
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

    // Are we culled out?
    if (aabb_half_extents.x < 1.0e30 && mrpg_hidden(aabb, max_depth_ndc, mrpg_moved, mrpg_away))";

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
fn mrpg_hidden(rect_uv: vec4<f32>, depth: f32, moved: bool, away: f32) -> bool {
    @if(EARLY_PHASE)
    let clip_from_view = previous_view_uniforms.clip_from_view;
    @else   // EARLY_PHASE
    let clip_from_view = view.clip_from_view;
    // Рамка задевает камеру (на экране её нет) или камера без перспективы.
    if (moved && (depth >= 0.999 || clip_from_view[3][3] == 1.0)) {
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
            } else if (!(depth < occluder)) {
                return false;
            }
        }
    }
    return true;
}

";

#[cfg(test)]
mod tests {
    use super::*;

    /// Исходники bevy_pbr той версии, с которой собирается игра.
    fn bevy_source(path: &str) -> Option<String> {
        let lock = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.lock")).ok()?;
        let version = lock.split("name = \"bevy_pbr\"\nversion = \"").nth(1)?.split('"').next()?;
        let cargo = std::env::var_os("CARGO_HOME").map(std::path::PathBuf::from).or_else(|| {
            Some(Path::new(&std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))?).join(".cargo"))
        })?;
        std::fs::read_dir(cargo.join("registry/src")).ok()?.flatten().find_map(|index| {
            let file = index.path().join(format!("bevy_pbr-{version}/src")).join(path.strip_prefix("bevy_pbr/")?);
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

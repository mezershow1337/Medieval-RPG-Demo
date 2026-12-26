// Небо, которое отражается в воде: переливы, заря, ореолы солнца и луны, пелена и перистые облака —
// той же формулой, что у купола (sky.wesl), картой «рыбий глаз» (dome_uv в sky_common).
// Объёмные облака и горы вода кладёт поверх из их собственных карт. Рисуется полосками (water_sky.rs).

import medieval_rpg::shaders::sky_common::{SkyParams, dome_dir, sky_radiance_parts};

// zenith.w — время шейдеров.
@group(0) @binding(0)
var<uniform> sky: SkyParams;
// x — доля плоских кучевых (день — 0: их место у объёмных), y — сторона карты в точках.
@group(0) @binding(1)
var<uniform> paint: vec4<f32>;

// Точка карты: `at` — её середина.
fn sky_at(at: vec2<f32>) -> vec4<f32> {
    let d = dome_dir(at / paint.y);
    // За краем круга — цвет у самого горизонта: вода читает карту вместе с соседними точками.
    let dir = normalize(vec3<f32>(d.x, max(d.y, 1e-4), d.z));
    var cover = 0.0;
    return vec4<f32>(sky_radiance_parts(dir, sky, sky.zenith.w, false, &cover, paint.x, false), 1.0);
}

@fragment
fn fragment(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {
    return sky_at(frag.xy);
}

// Полоска карты (sky_strips.rs): xy — её первая точка в карте, zw — в картинке, куда пишем.
@group(1) @binding(0)
var map: texture_storage_2d<rgba16float, write>;
@group(1) @binding(1)
var<uniform> strip: vec4<u32>;

@compute @workgroup_size(8, 8)
fn compute(@builtin(global_invocation_id) id: vec3<u32>) {
    let at = id.xy + strip.xy;
    textureStore(map, id.xy + strip.zw, sky_at(vec2<f32>(at) + 0.5));
}

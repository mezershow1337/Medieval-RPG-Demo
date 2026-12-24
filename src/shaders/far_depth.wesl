// Дальняя земля в предпроходе, если её цвет считается по точкам экрана (surface.wesl, `far_point`):
// глубина своя у каждой точки. По узлам она ложится в слой неровно: посреди треугольника уходила бы
// от настоящей на проценты расстояния, а по ней потом находится само место на земле.

import bevy_pbr::{
    prepass::io::VertexOutput,
    render::mesh_view_bindings::view,
};
@if(MOTION_VECTOR_PREPASS)
import bevy_pbr::render::pbr_prepass_functions::calculate_motion_vector;
import medieval_rpg::shaders::far_land::{far_hidden, far_squeezed, far_start};

// Общее у всех поверхностей одного материала вида (surface_table.rs: `SurfaceDraw`): карта
// дорог и дальняя земля. Поля те же, что в surface.wesl (тест `surface_table::tests`).
struct SurfaceShared {
    road_a: vec4<f32>,
    road_b: vec4<f32>,
    far: vec4<f32>,
    far_rect: vec4<f32>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(107)
var<uniform> surface: SurfaceShared;

// Как `FragmentOutput` предпрохода Bevy, но с глубиной.
struct FarDepthOutput {
@if(NORMAL_PREPASS)
    @location(0) normal: vec4<f32>,
@if(MOTION_VECTOR_PREPASS)
    @location(1) motion_vector: vec2<f32>,
    @builtin(frag_depth) depth: f32,
}

@fragment
fn fragment(in: VertexOutput) -> FarDepthOutput {
    let wp = in.world_position.xyz;
    let d = length(wp - view.world_position.xyz);
    // Под землёй старой карты (ближе купола) дальней земли нет.
    if far_hidden(wp, d, 3.0, surface.far, surface.far_rect) {
        discard;
    }
    var out: FarDepthOutput;
@if(NORMAL_PREPASS)
    out.normal = vec4<f32>(in.world_normal * 0.5 + vec3<f32>(0.5), 1.0);
@if(MOTION_VECTOR_PREPASS)
    out.motion_vector = calculate_motion_vector(in.world_position, in.previous_world_position);
    // position.z — глубина точки на её месте; полоска у самого купола — сразу в начало слоя.
    let away = max(d, far_start(surface.far) * 1.000001);
    out.depth = in.position.z * d / far_squeezed(away, surface.far);
    return out;
}

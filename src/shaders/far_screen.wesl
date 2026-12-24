// Лист во весь экран, которым рисуется дальняя земля за куполом неба (far_terrain.rs, `FarDraw`):
// цвет точек считает surface.wesl (`far_point`). Лист стоит перед самой ближней точкой слоя
// глубины: всё, что ближе него, видеокарта отсекает, не запуская расчёт цвета.

import bevy_pbr::render::{
    forward_io::{Vertex, VertexOutput, decompress_vertex},
    mesh_view_bindings::view,
};
import medieval_rpg::shaders::far_land::far_start;

// Поля те же, что в surface.wesl (тест `surface_table::tests`).
struct SurfaceShared {
    road_a: vec4<f32>,
    road_b: vec4<f32>,
    far: vec4<f32>,
    far_rect: vec4<f32>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(107)
var<uniform> surface: SurfaceShared;

@vertex
fn vertex(vertex_in: Vertex) -> VertexOutput {
    let vertex = decompress_vertex(vertex_in, vertex_in.instance_index);
    var out: VertexOutput;
    // Слой — шар вокруг глаза, а глубина считается вдоль взгляда: в углу кадра он ближе всего.
    let p = view.clip_from_view;
    let corner = vec3<f32>((1.0 + abs(p[2][0])) / p[0][0], (1.0 + abs(p[2][1])) / p[1][1], 1.0);
    let depth = p[3][2] * length(corner) / far_start(surface.far) * 1.0001;
    out.position = vec4<f32>(vertex.position.xy, min(depth, 1.0), 1.0);
    // Остальное шейдер цвета берёт из глубины и карт.
    out.world_position = vec4<f32>(0.0, 0.0, 0.0, 1.0);
    out.world_normal = vec3<f32>(0.0, 1.0, 0.0);
@if(VERTEX_UVS_A)
    out.uv = vec2<f32>(0.0);
@if(VERTEX_UVS_B)
    out.uv_b = vec2<f32>(0.0);
@if(VERTEX_TANGENTS)
    out.world_tangent = vec4<f32>(0.0);
@if(VERTEX_COLORS)
    out.color = vec4<f32>(1.0);
@if(VERTEX_OUTPUT_INSTANCE_INDEX)
    out.instance_index = vertex_in.instance_index;
@if(VISIBILITY_RANGE_DITHER)
    out.visibility_range_dither = 0;
    return out;
}

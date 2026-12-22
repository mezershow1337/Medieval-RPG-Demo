// Вершины поверхностей уровня — как у Bevy (bevy_pbr::render::mesh), плюс дальняя земля
// (far_terrain.rs): её участки «поджимают» глубину к куполу неба, а внутри старой карты ближе
// купола уходят под землю (там землю рисует сама карта). Положение на экране не меняется:
// точка сдвигается вдоль луча из глаза.

import bevy_pbr::render::{
    mesh_bindings::mesh,
    mesh_functions,
    skinning,
    morph::{morph_position, morph_normal, morph_tangent},
    forward_io::{Vertex, UncompressedVertex, VertexOutput, decompress_vertex},
    view_transformations::position_world_to_clip,
};
import medieval_rpg::shaders::far_land::{far_node, far_clip};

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

@if(MORPH_TARGETS)
/// The instance_index parameter must match vertex_in.instance_index. This is a work around for a wgpu dx12 bug.
/// See https://github.com/gfx-rs/naga/issues/2416
fn morph_vertex(vertex_in: UncompressedVertex, instance_index: u32) -> UncompressedVertex {
    var vertex = vertex_in;
    let first_vertex = mesh[instance_index].first_vertex_index;
    let vertex_index = vertex.index - first_vertex;
    let morph_descriptor_index = mesh[instance_index].morph_descriptor_index;

    let weight_count = bevy_pbr::render::morph::layer_count(morph_descriptor_index);
    for (var i: u32 = 0u; i < weight_count; i ++) {
        let weight = bevy_pbr::render::morph::weight_at(i, morph_descriptor_index);
        if weight == 0.0 {
            continue;
        }
        vertex.position += weight * morph_position(vertex_index, i, morph_descriptor_index);
        @if(VERTEX_NORMALS)
        vertex.normal += weight * morph_normal(vertex_index, i, morph_descriptor_index);
        @if(VERTEX_TANGENTS)
        vertex.tangent += vec4(weight * morph_tangent(vertex_index, i, morph_descriptor_index), 0.0);
    }
    return vertex;
}

@vertex
fn vertex(vertex_no_morph: Vertex) -> VertexOutput {
    var out: VertexOutput;
    let uncompressed_vertex_no_morph = decompress_vertex(vertex_no_morph, vertex_no_morph.instance_index);
@if(MORPH_TARGETS)
    var vertex = morph_vertex(uncompressed_vertex_no_morph, vertex_no_morph.instance_index);
@else
    var vertex = uncompressed_vertex_no_morph;

    let mesh_world_from_local = mesh_functions::get_world_from_local(vertex_no_morph.instance_index);

@if(SKINNED)
    // Use vertex_no_morph.instance_index instead of vertex.instance_index to work around a wgpu dx12 bug.
    // See https://github.com/gfx-rs/naga/issues/2416 .
    var world_from_local = skinning::skin_model(
        vertex.joint_indices,
        vertex.joint_weights,
        vertex_no_morph.instance_index
    );
@else
    var world_from_local = mesh_world_from_local;

@if(VERTEX_NORMALS && SKINNED)
    out.world_normal = skinning::skin_normals(world_from_local, vertex.normal);
@if(VERTEX_NORMALS && !SKINNED)
    out.world_normal = mesh_functions::mesh_normal_local_to_world(
        vertex.normal,
        // Use vertex_no_morph.instance_index instead of vertex.instance_index to work around a wgpu dx12 bug.
        // See https://github.com/gfx-rs/naga/issues/2416
        vertex_no_morph.instance_index
    );

@if(VERTEX_POSITIONS)
    out.world_position = mesh_functions::mesh_position_local_to_world(world_from_local, vec4<f32>(vertex.position, 1.0));
    // Ушла ли вершина под землю старой карты (фрагментный шейдер такие отбрасывает сразу).
    var sunk = false;
@if(VERTEX_POSITIONS) {
    if surface.far.x > 0.5 {
        // Шаг сетки участка — во втором числе UV, морф — в цвете вершины (far_terrain.rs).
        var cell = 2.0;
        var morph = vec2<f32>(0.0, 1.0);
@if(VERTEX_UVS_A) {
        cell = vertex.uv.y;
}
@if(VERTEX_COLORS) {
        morph = vertex.color.xy;
}
        let node = far_node(out.world_position.xyz, cell, morph, surface.far, surface.far_rect);
        sunk = node.sunk;
        out.world_position = vec4<f32>(node.world, 1.0);
        out.position = far_clip(node.world, surface.far);
        // В предпроходе та же глубина (surface_prepass_vertex.wesl); здесь она на две миллионных
        // ближе, чтобы видимое прошло проверку наверняка.
        out.position.z *= 1.000002;
    } else {
        out.position = position_world_to_clip(out.world_position.xyz);
    }
}

@if(VERTEX_UVS_A) {
    out.uv = vertex.uv;
    if sunk {
        out.uv.y = -100.0;
    }
}
@if(VERTEX_UVS_B)
    out.uv_b = vertex.uv_b;

@if(VERTEX_TANGENTS)
    out.world_tangent = mesh_functions::mesh_tangent_local_to_world(
        world_from_local,
        vertex.tangent,
        // Use vertex_no_morph.instance_index instead of vertex.instance_index to work around a wgpu dx12 bug.
        // See https://github.com/gfx-rs/naga/issues/2416
        vertex_no_morph.instance_index
    );

@if(VERTEX_COLORS)
    // У дальней земли в цвете вершины — морф (см. выше), сам цвет белый.
    out.color = select(vertex.color, vec4<f32>(1.0), surface.far.x > 0.5);

@if(VERTEX_OUTPUT_INSTANCE_INDEX)
    // Use vertex_no_morph.instance_index instead of vertex.instance_index to work around a wgpu dx12 bug.
    // See https://github.com/gfx-rs/naga/issues/2416
    out.instance_index = vertex_no_morph.instance_index;

@if(VISIBILITY_RANGE_DITHER)
    out.visibility_range_dither = mesh_functions::get_visibility_range_dither_level(
        vertex_no_morph.instance_index, mesh_world_from_local[3]);

    return out;
}


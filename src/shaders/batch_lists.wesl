// Списки рисования для видеокарты сразу для всех групп мешей (batch_lists.rs). Считает то же, что
// allocate_uniforms.wesl и unpack_bins.wesl у Bevy, но не по вызову на группу, а одним на всех:
// каждая рабочая группа берёт из `workgroups`, какую группу мешей и какую её часть обработать.

import bevy_render::occlusion_culling::mesh_preprocess_types::{IndirectParametersMetadata, PreprocessWorkItem};

// Как `GpuBatchSet` в bevy_render (shared_unpacking.rs).
struct BatchSet {
    batch_set_index: u32,
    bin_count: u32,
    first_indirect_parameters_index: u32,
    first_output_mesh_uniform_index: u32,
    instance_count: u32,
    first_work_item_index: u32,
    base_indirect_parameters_index: u32,
    first_bin: u32,
    first_bin_metadata_index: u32,
    first_instance: u32,
    pad_a: u32,
    pad_b: u32,
}

@group(0) @binding(0) var<storage> batch_sets: array<BatchSet>;
// x — группа мешей, y — номер части в ней.
@group(0) @binding(1) var<storage> workgroups: array<vec2<u32>>;
// По корзинам (одинаковые меши): x — где её команда рисования, y — сколько мешей в корзинах до неё.
@group(0) @binding(2) var<storage> bins: array<vec2<u32>>;

@if(BINS) @group(0) @binding(3) var<storage, read_write> draws: array<IndirectParametersMetadata>;

// Номер корзины → её место в `bins`.
@if(!BINS) @group(0) @binding(3) var<storage> bin_metadata_indices: array<u32>;
// x — данные меша, y — номер его корзины.
@if(!BINS) @group(0) @binding(4) var<storage> instances: array<vec2<u32>>;
@if(!BINS) @group(0) @binding(5) var<storage, read_write> work_items: array<PreprocessWorkItem>;

const SIZE: u32 = 64u;

// Командам рисования — откуда брать данные мешей; счётчики видимых — в ноль.
@if(BINS)
@compute @workgroup_size(64)
fn fill_draws(@builtin(workgroup_id) group: vec3<u32>, @builtin(local_invocation_id) local: vec3<u32>) {
    let work = workgroups[group.x];
    let batch = batch_sets[work.x];
    let i = work.y * SIZE + local.x;
    if (i >= batch.bin_count) {
        return;
    }
    let bin = bins[batch.first_bin + i];
    let at = batch.first_indirect_parameters_index + bin.x;
    draws[at].base_output_index = batch.first_output_mesh_uniform_index + bin.y;
    draws[at].batch_set_index = batch.batch_set_index;
    draws[at].mesh_index = 0u;
    draws[at].early_instance_count = 0u;
    draws[at].late_instance_count = 0u;
}

// Мешам — в какую команду рисования каждый попадёт, если пройдёт отсев.
@if(!BINS)
@compute @workgroup_size(64)
fn fill_work_items(@builtin(workgroup_id) group: vec3<u32>, @builtin(local_invocation_id) local: vec3<u32>) {
    let work = workgroups[group.x];
    let batch = batch_sets[work.x];
    let i = work.y * SIZE + local.x;
    if (i >= batch.instance_count) {
        return;
    }
    let instance = instances[batch.first_instance + i];
    let bin = bins[batch.first_bin + bin_metadata_indices[batch.first_bin_metadata_index + instance.y]];
    let at = batch.first_work_item_index + i;
    work_items[at].input_index = instance.x;
    work_items[at].output_or_indirect_parameters_index = batch.base_indirect_parameters_index + bin.x;
}

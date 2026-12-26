//! Списки рисования на видеокарте — несколькими вызовами вместо сотен.
//!
//! Меши Bevy рисует группами (один конвейер, один набор текстур). Каждый кадр видеокарта сама
//! раскладывает меши групп по командам рисования: для каждой камеры, каскада теней и грани факела,
//! отдельно для каждой группы. Это 400–500 вызовов за кадр; все они пишут в одни и те же буферы,
//! и перед каждым следующим видеокарта ждёт, пока закончится предыдущий. Работы в них почти нет,
//! а на RX 580 уходило 1–2,5 мс кадра, и процессору — их запись.
//!
//! Правленый `bevy_render` (`batching::shared_unpacking`) складывает данные всех групп в общие
//! буферы, а здесь один вызов обрабатывает сразу все группы фазы (`shaders/batch_lists.wesl`).
//! Списки выходят те же самые, картинка не меняется.
//!
//! `MRPG_BATCH_LISTS=bevy` — как у Bevy (для замеров «до/после»).

use bevy::asset::{embedded_asset, load_embedded_asset};
use bevy::core_pipeline::Core3d;
use bevy::core_pipeline::schedule::camera_driver;
use bevy::ecs::schedule::ScheduleCleanupPolicy;
use bevy::pbr::{MeshInputUniform, MeshUniform, PreprocessPipelines, allocate_uniforms, unpack_bins};
use bevy::prelude::*;
use bevy::render::batching::gpu_preprocessing::{BatchedInstanceBuffers, IndirectParametersBuffers, PreprocessWorkItemBuffers, SceneUnpackingBuffers};
use bevy::render::batching::shared_unpacking;
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::render_resource::binding_types::{storage_buffer_read_only_sized, storage_buffer_sized};
use bevy::render::render_resource::{
    BindGroupLayoutDescriptor, BindGroupLayoutEntries, BindingResource, Buffer, BufferBinding, BufferUsages, CachedComputePipelineId, ComputePassDescriptor, ComputePipelineDescriptor, PipelineCache,
    RawBufferVec, ShaderStages,
};
use bevy::render::renderer::{RenderContext, RenderDevice, RenderGraph, RenderGraphSystems, RenderQueue};
use bevy::render::{RenderApp, RenderStartup};

pub struct BatchListsPlugin;

impl Plugin for BatchListsPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "shaders/batch_lists.wesl");
    }

    // В `finish`: системы Bevy к этому времени точно добавлены.
    fn finish(&self, app: &mut App) {
        let Some(render) = app.get_sub_app_mut(RenderApp) else { return };
        if !shared_unpacking::enabled() {
            info!("Списки рисования: по вызову на каждую группу мешей, как у Bevy (MRPG_BATCH_LISTS=bevy)");
            return;
        }
        // Данных для этих систем Bevy больше нет; без них не открываются и пустые проходы.
        let _ = render.remove_systems_in_set(Core3d, allocate_uniforms, ScheduleCleanupPolicy::RemoveSystemsOnly);
        let _ = render.remove_systems_in_set(Core3d, unpack_bins, ScheduleCleanupPolicy::RemoveSystemsOnly);
        render.add_systems(RenderStartup, init);
        render.add_systems(RenderGraph, fill_lists.in_set(RenderGraphSystems::Render).before(camera_driver));
        info!("Списки рисования: все группы мешей сразу");
    }
}

/// Проход по корзинам или по мешам.
struct Pass {
    layout: BindGroupLayoutDescriptor,
    pipeline: CachedComputePipelineId,
}

#[derive(Resource)]
struct BatchLists {
    bins: Pass,
    instances: Pass,
    /// Рабочие группы всех вызовов подряд: (группа мешей, номер части в ней).
    workgroups: RawBufferVec<[u32; 2]>,
}

fn init(mut commands: Commands, cache: Res<PipelineCache>, assets: Res<AssetServer>) {
    let shader = load_embedded_asset!(assets.as_ref(), "shaders/batch_lists.wesl");
    let read = || storage_buffer_read_only_sized(false, None);
    let write = || storage_buffer_sized(false, None);
    let pass = |entry: &'static str, defs: Vec<bevy::shader::ShaderDefVal>, layout: BindGroupLayoutDescriptor| Pass {
        pipeline: cache.queue_compute_pipeline(ComputePipelineDescriptor {
            label: Some(entry.into()),
            layout: vec![layout.clone()],
            shader: shader.clone(),
            shader_defs: defs,
            entry_point: Some(entry.into()),
            ..default()
        }),
        layout,
    };
    let mut workgroups = RawBufferVec::new(BufferUsages::STORAGE);
    workgroups.set_label(Some("batch lists workgroups"));
    commands.insert_resource(BatchLists {
        bins: pass("fill_draws", vec!["BINS".into()], BindGroupLayoutDescriptor::new("fill draws", &BindGroupLayoutEntries::sequential(ShaderStages::COMPUTE, (read(), read(), read(), write())))),
        instances: pass(
            "fill_work_items",
            vec![],
            BindGroupLayoutDescriptor::new("fill work items", &BindGroupLayoutEntries::sequential(ShaderStages::COMPUTE, (read(), read(), read(), read(), read(), write()))),
        ),
        workgroups,
    });
}

#[allow(clippy::too_many_arguments)]
fn fill_lists(
    lists: Option<ResMut<BatchLists>>,
    buffers: Option<ResMut<SceneUnpackingBuffers>>,
    draws: Option<Res<IndirectParametersBuffers>>,
    instances: Option<Res<BatchedInstanceBuffers<MeshUniform, MeshInputUniform>>>,
    culling: Option<ResMut<PreprocessPipelines>>,
    cache: Res<PipelineCache>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    mut ctx: RenderContext,
) {
    let Some(mut culling) = culling else { return };
    // Пока списки не заполнены (наши шейдеры ещё собираются), в них мусор: по ним видеокарта
    // нарисовала бы первую попавшуюся вещь сотни тысяч раз и могла перестать отвечать. Отсев и
    // рисование мешей ждут этой отметки.
    culling.lists_filled = false;
    let (Some(mut lists), Some(mut buffers), Some(draws), Some(instances)) = (lists, buffers, draws, instances) else { return };
    let lists = &mut *lists;
    let shared = &mut buffers.shared;
    let (Some(for_bins), Some(for_instances)) = (cache.get_compute_pipeline(lists.bins.pipeline), cache.get_compute_pipeline(lists.instances.pipeline)) else { return };

    // Часть общей таблицы для одного вызова: начинается там, откуда видеокарта умеет привязать буфер.
    let align = (device.limits().min_storage_buffer_offset_alignment as usize / size_of::<[u32; 2]>()).max(1);
    lists.workgroups.clear();
    let mut place = |work: &[[u32; 2]]| {
        while !lists.workgroups.len().is_multiple_of(align) {
            lists.workgroups.push([0; 2]);
        }
        let from = lists.workgroups.len();
        lists.workgroups.extend(work.iter().copied());
        from..lists.workgroups.len()
    };
    let mut bin_calls: Vec<(std::ops::Range<usize>, &Buffer)> = Vec::new();
    for ((phase, indexed), work) in shared.bin_workgroups.iter().filter(|(_, w)| !w.is_empty()) {
        let Some(phase) = draws.get(phase) else { continue };
        let Some(out) = (if *indexed { phase.indexed.metadata_buffer() } else { phase.non_indexed.metadata_buffer() }) else { continue };
        bin_calls.push((place(work), out));
    }
    let mut instance_calls: Vec<(std::ops::Range<usize>, &Buffer)> = Vec::new();
    for ((key, is_indexed), work) in shared.instance_workgroups.iter().filter(|(_, w)| !w.is_empty()) {
        let Some(items) = instances.phase_instance_buffers.get(&key.phase).and_then(|p| p.work_item_buffers.get(&key.view)) else { continue };
        let out = match items {
            PreprocessWorkItemBuffers::Direct(all) => all.buffer(),
            PreprocessWorkItemBuffers::Indirect { indexed, .. } if *is_indexed => indexed.buffer(),
            PreprocessWorkItemBuffers::Indirect { non_indexed, .. } => non_indexed.buffer(),
        };
        let Some(out) = out else { continue };
        instance_calls.push((place(work), out));
    }
    if bin_calls.is_empty() && instance_calls.is_empty() {
        culling.lists_filled = true;
        return;
    }
    lists.workgroups.write_buffer(&device, &queue);
    shared.batch_sets.write_buffer(&device, &queue);
    let (Some(workgroups), Some(batch_sets)) = (lists.workgroups.buffer(), shared.batch_sets.buffer()) else { return };
    let (Some(bins), Some(indices), Some(meshes)) = (shared.bins.buffer(), shared.bin_metadata_indices.buffer(), shared.instances.buffer()) else { return };

    let recorder = ctx.diagnostic_recorder();
    let diagnostics = recorder.as_deref();
    let mut pass = ctx.command_encoder().begin_compute_pass(&ComputePassDescriptor { label: Some("batch lists"), timestamp_writes: None });
    let span = diagnostics.pass_span(&mut pass, "batch_lists");
    let part = |range: &std::ops::Range<usize>| {
        BindingResource::Buffer(BufferBinding {
            buffer: workgroups,
            offset: (range.start * size_of::<[u32; 2]>()) as u64,
            size: std::num::NonZeroU64::new((range.len() * size_of::<[u32; 2]>()) as u64),
        })
    };
    pass.set_pipeline(for_bins);
    let layout = cache.get_bind_group_layout(&lists.bins.layout);
    for (range, out) in &bin_calls {
        let group = device.create_bind_group("fill draws", &layout, &bevy::render::render_resource::BindGroupEntries::sequential((batch_sets.as_entire_binding(), part(range), bins.as_entire_binding(), out.as_entire_binding())));
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups(range.len() as u32, 1, 1);
    }
    pass.set_pipeline(for_instances);
    let layout = cache.get_bind_group_layout(&lists.instances.layout);
    for (range, out) in &instance_calls {
        let group = device.create_bind_group(
            "fill work items",
            &layout,
            &bevy::render::render_resource::BindGroupEntries::sequential((
                batch_sets.as_entire_binding(),
                part(range),
                bins.as_entire_binding(),
                indices.as_entire_binding(),
                meshes.as_entire_binding(),
                out.as_entire_binding(),
            )),
        );
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups(range.len() as u32, 1, 1);
    }
    span.end(&mut pass);
    culling.lists_filled = true;
}

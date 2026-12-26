//! Свечение ярких мест (bloom) — без отдельного прохода на весь экран.
//!
//! Bevy собирает свечение ступенями (первая — 512 строк, каждая следующая вдвое меньше), потом ещё
//! одним проходом на весь экран подмешивает его к кадру, и только затем следующий проход переводит
//! цвет в экранный. Подмешивание — это девять чтений на точку и запись в картинку, где на точку
//! восемь байт. Здесь его делает сам перевод цвета, а чтений четыре: сумма у них та же
//! (`shaders/glow.wesl`). Ступени, веса и доля свечения — как у Bevy.
//!
//! `MRPG_BEVY_BLOOM=1` — как у Bevy (для замеров «до/после»).

use bevy::asset::{embedded_asset, load_embedded_asset};
use bevy::core_pipeline::tonemapping::{DebandDither, Tonemapping, TonemappingLuts, get_lut_bind_group_layout_entries, get_lut_bindings, tonemapping};
use bevy::core_pipeline::{Core3d, Core3dSystems, FullscreenShader};
use bevy::ecs::schedule::ScheduleCleanupPolicy;
use bevy::ecs::system::EntityCommands;
use bevy::image::ToExtents;
use bevy::platform::collections::HashMap;
use bevy::post_process::bloom::Bloom;
use bevy::prelude::*;
use bevy::render::camera::ExtractedCamera;
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::extract_component::{ExtractComponent, ExtractComponentPlugin};
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::binding_types::{sampler, texture_2d, uniform_buffer, uniform_buffer_sized};
use bevy::render::render_resource::{
    BindGroup, BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, BlendComponent, BlendFactor, BlendOperation, BlendState, Buffer, BufferDescriptor, BufferId, BufferUsages,
    CachedRenderPipelineId, ColorTargetState, ColorWrites, DynamicBindGroupLayoutEntries, FilterMode, FragmentState, LoadOp, Operations, PipelineCache, RenderPassColorAttachment, RenderPassDescriptor,
    RenderPipeline, RenderPipelineDescriptor, Sampler, SamplerBindingType, SamplerDescriptor, ShaderStages, StoreOp, TextureDescriptor, TextureDimension, TextureFormat, TextureSampleType,
    TextureUsages, TextureView, TextureViewDescriptor, TextureViewId,
};
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue, ViewQuery};
use bevy::render::texture::{FallbackImage, GpuImage};
use bevy::render::view::{ExtractedView, ViewTarget, ViewUniform, ViewUniformOffset, ViewUniforms};
use bevy::render::{Render, RenderApp, RenderStartup, RenderSystems};
use bevy::shader::ShaderDefVal;

pub struct GlowPlugin;

/// Свечение ярких мест: его доля в кадре. Вместо [`Bloom`] Bevy.
#[derive(Component, Clone, Copy, PartialEq, ExtractComponent)]
#[extract_component_filter(With<Camera>)]
#[extract_app(RenderApp)]
pub struct Glow(f32);

fn as_in_bevy() -> bool {
    crate::bevy_shaders::as_in_bevy("MRPG_BEVY_BLOOM")
}

/// Включает камере свечение или выключает его (`None`).
pub fn set(camera: &mut EntityCommands, share: Option<f32>) {
    match share {
        Some(intensity) if as_in_bevy() => camera.insert(Bloom { intensity, ..Bloom::NATURAL }),
        Some(share) => camera.insert(Glow(share)),
        None => camera.remove::<(Bloom, Glow)>(),
    };
}

impl Plugin for GlowPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "shaders/glow.wesl");
        app.add_plugins(ExtractComponentPlugin::<Glow>::default());
    }

    // В `finish`: системы Bevy к этому времени точно добавлены.
    fn finish(&self, app: &mut App) {
        if as_in_bevy() {
            info!("Свечение ярких мест: как у Bevy (MRPG_BEVY_BLOOM=1)");
            return;
        }
        let Some(render) = app.get_sub_app_mut(RenderApp) else { return };
        let _ = render.remove_systems_in_set(Core3d, tonemapping, ScheduleCleanupPolicy::RemoveSystemsOnly);
        render
            .add_systems(RenderStartup, init)
            .add_systems(Render, (choose.in_set(RenderSystems::Prepare), prepare_steps.in_set(RenderSystems::PrepareResources)))
            .add_systems(Core3d, ((steps, tone).chain(), tonemapping.run_if(not(glows))).chain().in_set(Core3dSystems::PostProcess));
    }
}

/// Ступени, как у Bevy: у первой столько строк, каждая следующая вдвое меньше.
const FIRST_ROWS: u32 = 512;
const STEPS: u32 = 8;
const STEP_FORMAT: TextureFormat = TextureFormat::Rg11b10Ufloat;

fn first_step(frame: UVec2) -> UVec2 {
    (frame.as_vec2() * (FIRST_ROWS as f32 / frame.y.max(1) as f32)).round().as_uvec2().max(UVec2::ONE)
}

/// Сколько от ступени `step` уходит в прежнюю, вдвое большую (`compute_blend_factor` у Bevy с
/// `Bloom::NATURAL`): чем шире пятно, тем больше.
fn step_share(share: f32, step: u32) -> f32 {
    let wide = step as f32 / (STEPS - 1) as f32;
    let boost = 1.0 - (1.0 - wide).powf(1.0 / (1.0 - Bloom::NATURAL.low_frequency_boost_curvature));
    share + (1.0 - share) * Bloom::NATURAL.low_frequency_boost * boost
}

#[derive(Resource)]
struct Pipelines {
    step_layout: BindGroupLayoutDescriptor,
    tone_layout: BindGroupLayoutDescriptor,
    smooth: Sampler,
    first: CachedRenderPipelineId,
    down: CachedRenderPipelineId,
    up: CachedRenderPipelineId,
    /// Перевод цвета без формата картинки и настроек цвета.
    tone: RenderPipelineDescriptor,
    /// По форматам картинки и настройкам цвета.
    ready: HashMap<(TextureFormat, Grading), CachedRenderPipelineId>,
}

/// Какие настройки цвета в деле: остального в шейдере нет (как у Bevy).
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Grading {
    hue: bool,
    white: bool,
    sections: bool,
}

impl Grading {
    fn of(view: &ExtractedView) -> Self {
        let grading = &view.color_grading;
        Self { hue: grading.global.hue != 0.0, white: grading.global.temperature != 0.0 || grading.global.tint != 0.0, sections: grading.all_sections().any(|section| *section != default()) }
    }

    fn defs(self) -> impl Iterator<Item = ShaderDefVal> {
        [(self.hue, "HUE_ROTATE"), (self.white, "WHITE_BALANCE"), (self.sections, "SECTIONAL_COLOR_GRADING")].into_iter().filter(|(on, _)| *on).map(|(_, name)| name.into())
    }
}

fn init(mut commands: Commands, device: Res<RenderDevice>, cache: Res<PipelineCache>, screen: Res<FullscreenShader>, assets: Res<AssetServer>) {
    let shader = load_embedded_asset!(assets.as_ref(), "shaders/glow.wesl");
    let step_layout =
        BindGroupLayoutDescriptor::new("glow step", &BindGroupLayoutEntries::sequential(ShaderStages::FRAGMENT, (texture_2d(TextureSampleType::Float { filterable: true }), sampler(SamplerBindingType::Filtering))));
    let step = |entry: &'static str, blend: Option<BlendState>| {
        cache.queue_render_pipeline(RenderPipelineDescriptor {
            label: Some(format!("glow {entry}").into()),
            layout: vec![step_layout.clone()],
            vertex: screen.to_vertex_state(),
            fragment: Some(FragmentState {
                shader: shader.clone(),
                entry_point: Some(entry.into()),
                targets: vec![Some(ColorTargetState { format: STEP_FORMAT, blend, write_mask: ColorWrites::ALL })],
                ..default()
            }),
            ..default()
        })
    };
    let mix = BlendComponent { src_factor: BlendFactor::Constant, dst_factor: BlendFactor::OneMinusConstant, operation: BlendOperation::Add };
    let [lut, lut_sampler] = get_lut_bind_group_layout_entries();
    let tone_layout = BindGroupLayoutDescriptor::new(
        "glow tone",
        &DynamicBindGroupLayoutEntries::new_with_indices(
            ShaderStages::FRAGMENT,
            (
                (0, texture_2d(TextureSampleType::Float { filterable: true })),
                (1, sampler(SamplerBindingType::Filtering)),
                (2, uniform_buffer::<ViewUniform>(true)),
                (3, lut),
                (4, lut_sampler),
                (5, texture_2d(TextureSampleType::Float { filterable: false })),
                (6, uniform_buffer_sized(false, None)),
            ),
        ),
    );
    commands.insert_resource(Pipelines {
        first: step("first", None),
        down: step("down", None),
        up: step("up", Some(BlendState { color: mix, alpha: mix })),
        tone: RenderPipelineDescriptor {
            label: Some("glow tone".into()),
            layout: vec![tone_layout.clone()],
            vertex: screen.to_vertex_state(),
            fragment: Some(FragmentState {
                shader,
                entry_point: Some("tone".into()),
                shader_defs: vec![
                    ShaderDefVal::UInt("TONEMAPPING_LUT_TEXTURE_BINDING_INDEX".into(), 3),
                    ShaderDefVal::UInt("TONEMAPPING_LUT_SAMPLER_BINDING_INDEX".into(), 4),
                    "TONEMAP_METHOD_TONY_MC_MAPFACE".into(),
                ],
                ..default()
            }),
            ..default()
        },
        step_layout,
        tone_layout,
        smooth: device.create_sampler(&SamplerDescriptor { mag_filter: FilterMode::Linear, min_filter: FilterMode::Linear, ..default() }),
        ready: default(),
    });
}

/// Камера, чей кадр в этот раз переводится в цвета экрана вместе со свечением, — этим конвейером.
#[derive(Component)]
struct Tone(CachedRenderPipelineId);

fn glows(view: ViewQuery<Has<Tone>>) -> bool {
    view.into_inner()
}

#[allow(clippy::type_complexity)]
fn choose(
    mut commands: Commands,
    pipelines: Option<ResMut<Pipelines>>,
    mut cache: ResMut<PipelineCache>,
    views: Query<(Entity, &ExtractedView, &ExtractedCamera, Has<Glow>, Option<&Tonemapping>, Option<&DebandDither>, Has<Tone>), With<ViewTarget>>,
) {
    let Some(mut pipelines) = pipelines else { return };
    for (entity, view, camera, glows, tonemapping, dither, was) in &views {
        // Другой перевод цвета игра не включает.
        let ours = glows && camera.hdr && camera.viewport.is_none() && tonemapping == Some(&Tonemapping::TonyMcMapface) && dither == Some(&DebandDither::Enabled);
        let pipeline = ours
            .then(|| {
                let grading = Grading::of(view);
                let Pipelines { first, down, up, tone, ready, .. } = &mut *pipelines;
                let id = *ready.entry((view.target_format, grading)).or_insert_with(|| {
                    let mut pipeline = tone.clone();
                    if let Some(fragment) = &mut pipeline.fragment {
                        fragment.shader_defs.extend(grading.defs());
                        fragment.targets = vec![Some(ColorTargetState { format: view.target_format, blend: None, write_mask: ColorWrites::ALL })];
                    }
                    cache.queue_render_pipeline(pipeline)
                });
                // Без ожидания первый кадр с новыми настройками цвета остался бы непереведённым.
                cache.block_on_render_pipeline(id);
                [id, *first, *down, *up].iter().all(|id| cache.get_render_pipeline(*id).is_some()).then_some(id)
            })
            .flatten();
        match pipeline {
            Some(id) => {
                commands.entity(entity).insert(Tone(id));
            }
            None if was => {
                commands.entity(entity).remove::<(Tone, Steps)>();
            }
            None => {}
        }
    }
}

/// Ступени свечения одной камеры.
#[derive(Component)]
struct Steps {
    frame: UVec2,
    views: Vec<TextureView>,
    /// Чтение каждой ступени.
    reads: Vec<BindGroup>,
    /// `Look` в `shaders/glow.wesl`.
    look: Buffer,
    look_now: [f32; 4],
}

fn prepare_steps(
    mut commands: Commands,
    pipelines: Option<Res<Pipelines>>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    cache: Res<PipelineCache>,
    mut views: Query<(Entity, &Glow, &ExtractedCamera, Option<&mut Steps>)>,
) {
    let Some(pipelines) = pipelines else { return };
    for (entity, Glow(share), camera, steps) in &mut views {
        let Some(frame) = camera.physical_viewport_size else { continue };
        let vignette = crate::graphics::VIGNETTE;
        let dark = if crate::bevy_shaders::draws_vignette() { vignette.intensity } else { 0.0 };
        let look = [*share, 1.0 / (vignette.radius * vignette.radius), dark, 0.0];
        if let Some(mut steps) = steps
            && steps.frame == frame
        {
            if steps.look_now != look {
                queue.write_buffer(&steps.look, 0, &bytes(look));
                steps.look_now = look;
            }
            continue;
        }
        let texture = device.create_texture(&TextureDescriptor {
            label: Some("glow"),
            size: first_step(frame).to_extents(),
            mip_level_count: STEPS,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: STEP_FORMAT,
            usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let views: Vec<_> = (0..STEPS).map(|step| texture.create_view(&TextureViewDescriptor { base_mip_level: step, mip_level_count: Some(1), ..default() })).collect();
        let layout = cache.get_bind_group_layout(&pipelines.step_layout);
        let reads = views.iter().map(|view| device.create_bind_group("glow step", &layout, &BindGroupEntries::sequential((view, &pipelines.smooth)))).collect();
        let buffer = device.create_buffer(&BufferDescriptor { label: Some("glow look"), size: 16, usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST, mapped_at_creation: false });
        queue.write_buffer(&buffer, 0, &bytes(look));
        commands.entity(entity).insert(Steps { frame, views, reads, look: buffer, look_now: look });
    }
}

fn bytes(look: [f32; 4]) -> [u8; 16] {
    let mut out = [0; 16];
    for (to, number) in out.chunks_exact_mut(4).zip(look) {
        to.copy_from_slice(&number.to_ne_bytes());
    }
    out
}

/// Треугольник закрывает всю картинку, и что в ней было, не важно.
///
/// Обычно проход сперва стирает картинку. Окно видеокарта стирает по-настоящему, точку за точкой.
pub fn painted_over() -> LoadOp<wgpu::Color> {
    // SAFETY: проход записывает каждую точку картинки и прежние не читает.
    LoadOp::DontCare(unsafe { wgpu::LoadOpDontCare::enabled() })
}

fn whole(view: &TextureView, load: LoadOp<wgpu::Color>) -> RenderPassColorAttachment<'_> {
    RenderPassColorAttachment { view, depth_slice: None, resolve_target: None, ops: Operations { load, store: StoreOp::Store } }
}

/// Кадр → ступени всё меньше → обратно, складывая их.
fn steps(
    view: ViewQuery<(&ViewTarget, &Steps, &Glow), With<Tone>>,
    pipelines: Res<Pipelines>,
    cache: Res<PipelineCache>,
    mut ctx: RenderContext,
    mut group: Local<Option<(TextureViewId, BindGroup)>>,
) {
    let (target, steps, Glow(share)) = view.into_inner();
    let [Some(first), Some(down), Some(up)] = [pipelines.first, pipelines.down, pipelines.up].map(|id| cache.get_render_pipeline(id)) else { return };
    let frame = target.main_texture_view();
    if group.as_ref().is_none_or(|(view, _)| *view != frame.id()) {
        let new = ctx.render_device().create_bind_group("glow frame", &cache.get_bind_group_layout(&pipelines.step_layout), &BindGroupEntries::sequential((frame, &pipelines.smooth)));
        *group = Some((frame.id(), new));
    }
    let Some((_, frame)) = group.as_ref() else { return };

    let diagnostics = ctx.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let span = diagnostics.time_span(ctx.command_encoder(), "bloom");
    let mut draw = |to: &TextureView, pipeline: &RenderPipeline, from: &BindGroup, share: Option<f32>| {
        let load = if share.is_some() { LoadOp::Load } else { painted_over() };
        let mut pass = ctx.command_encoder().begin_render_pass(&RenderPassDescriptor {
            label: Some("glow"),
            color_attachments: &[Some(whole(to, load))],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, from, &[]);
        if let Some(share) = share {
            pass.set_blend_constant(LinearRgba::gray(share).into());
        }
        pass.draw(0..3, 0..1);
    };
    draw(&steps.views[0], first, frame, None);
    for step in 1..STEPS as usize {
        draw(&steps.views[step], down, &steps.reads[step - 1], None);
    }
    for step in (1..STEPS as usize).rev() {
        draw(&steps.views[step - 1], up, &steps.reads[step], Some(step_share(*share, step as u32)));
    }
    span.end(ctx.command_encoder());
}

/// Перевод цвета в экранный (`tonemapping` у Bevy) вместе со свечением и тёмными углами.
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
fn tone(
    view: ViewQuery<(&ViewTarget, &ViewUniformOffset, &Steps, &Tone, &Tonemapping)>,
    pipelines: Res<Pipelines>,
    cache: Res<PipelineCache>,
    uniforms: Res<ViewUniforms>,
    images: Res<RenderAssets<GpuImage>>,
    luts: Res<TonemappingLuts>,
    fallback: Res<FallbackImage>,
    mut ctx: RenderContext,
    mut group: Local<Option<([TextureViewId; 3], BufferId, BindGroup)>>,
) {
    let (target, offset, steps, Tone(pipeline), tonemapping) = view.into_inner();
    let (Some(pipeline), Some(view_buffer), Some(view_binding)) = (cache.get_render_pipeline(*pipeline), uniforms.uniforms.buffer().map(|b| b.id()), uniforms.uniforms.binding()) else { return };
    let (lut, lut_sampler) = get_lut_bindings(&images, &luts, tonemapping, &fallback);
    let frame = target.post_process_write();
    let views = [frame.source.id(), steps.views[0].id(), lut.id()];
    if group.as_ref().is_none_or(|(v, b, _)| *v != views || *b != view_buffer) {
        let new = ctx.render_device().create_bind_group(
            "glow tone",
            &cache.get_bind_group_layout(&pipelines.tone_layout),
            &BindGroupEntries::sequential((&steps.views[0], &pipelines.smooth, view_binding, lut, lut_sampler, frame.source, steps.look.as_entire_binding())),
        );
        *group = Some((views, view_buffer, new));
    }
    let Some((_, _, group)) = group.as_ref() else { return };

    let diagnostics = ctx.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let span = diagnostics.time_span(ctx.command_encoder(), "tonemapping");
    {
        let mut pass = ctx.command_encoder().begin_render_pass(&RenderPassDescriptor {
            label: Some("tonemapping"),
            color_attachments: &[Some(whole(frame.destination, painted_over()))],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, group, &[offset.offset]);
        pass.draw(0..3, 0..1);
    }
    span.end(ctx.command_encoder());
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Чтение с линейной выборкой, край продолжается.
    fn read(row: &[f32], at: f32) -> f32 {
        let texel = |i: i32| row[i.clamp(0, row.len() as i32 - 1) as usize];
        let (i, f) = ((at - 0.5).floor(), (at - 0.5).rem_euclid(1.0));
        texel(i as i32) * (1.0 - f) + texel(i as i32 + 1) * f
    }

    #[test]
    fn two_reads_give_the_same_as_three() {
        // По каждой оси отдельно: в кадре и веса, и места чтений — произведение осей.
        let row = [0.3, 7.0, 0.0, 1.5, 40.0, 2.0, 0.1, 9.0];
        for i in 0..400 {
            let at = i as f32 / 400.0 * row.len() as f32;
            let three = read(&row, at - 1.0) * 0.25 + read(&row, at) * 0.5 + read(&row, at + 1.0) * 0.25;
            let f = (at - 0.5).rem_euclid(1.0);
            let center = at - f;
            let two = read(&row, center - 1.0 + (2.0 - f) / (3.0 - 2.0 * f)) * (0.75 - 0.5 * f) + read(&row, center + 1.0 + f / (1.0 + 2.0 * f)) * (0.25 + 0.5 * f);
            assert!((three - two).abs() < 1e-4 * three.max(1.0), "место {at}: {three} и {two}");
        }
    }

    #[test]
    fn steps_are_as_in_bevy() {
        // Размеры и доли из `prepare_bloom_textures` и `compute_blend_factor`.
        assert_eq!(Bloom::NATURAL.max_mip_dimension, FIRST_ROWS);
        assert_eq!(Bloom::NATURAL.max_mip_dimension.ilog2() - 1, STEPS);
        assert_eq!((Bloom::NATURAL.high_pass_frequency, Bloom::NATURAL.prefilter.threshold), (1.0, 0.0));
        assert_eq!(first_step(UVec2::new(1920, 1080)), UVec2::new(910, 512));
        assert_eq!(first_step(UVec2::new(1, 5000)), UVec2::new(1, 512));
        assert_eq!(step_share(0.16, 0), 0.16);
        assert!((step_share(0.16, 1) - (0.16 + 0.84 * 0.7 * (1.0 - (6.0f32 / 7.0).powi(20)))).abs() < 1e-5);
        assert!((step_share(0.16, 7) - 0.748).abs() < 1e-5);
    }
}

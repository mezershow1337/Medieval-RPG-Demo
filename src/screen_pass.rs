//! Последние шаги кадра — сразу в окно.
//!
//! Bevy ведёт кадр в своей картинке (8 байт на точку): в ней же подчёркивает резкость, на неё кладёт
//! интерфейс и в конце отдельным проходом во весь экран копирует её в окно. На RX 580 при 1920×1080
//! копия стоит 0,2 мс в каждом кадре, где бы игрок ни был. Здесь резкость пишется сразу в окно,
//! интерфейс ложится там же поверх, и копировать нечего. Точки выходят те же: картинка кадра уже в
//! цветах экрана, а смешивает видеокарта и в окне в линейном свете (формат sRGB).
//!
//! Так рисуется камера с подчёркиванием резкости, которая первой заполняет окно (или картинку сцены
//! при масштабе рендера не 100 %) целиком. Остальные — как у Bevy.
//!
//! `MRPG_SCREEN_COPY=1` — все как у Bevy (для замеров «до/после»).

use bevy::anti_alias::contrast_adaptive_sharpening::{CasUniform, cas};
use bevy::anti_alias::fxaa::fxaa;
use bevy::anti_alias::smaa::smaa;
use bevy::camera::CameraOutputMode;
use bevy::core_pipeline::tonemapping::tonemapping;
use bevy::core_pipeline::upscaling::upscaling;
use bevy::core_pipeline::{Core3d, Core3dSystems, FullscreenShader};
use bevy::ecs::schedule::ScheduleCleanupPolicy;
use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use bevy::render::camera::ExtractedCamera;
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::extract_component::{ComponentUniforms, DynamicUniformIndex};
use bevy::render::render_phase::ViewSortedRenderPhases;
use bevy::render::render_resource::binding_types::{sampler, texture_2d, uniform_buffer};
use bevy::render::render_resource::{
    BindGroup, BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, BufferId, CachedRenderPipelineId, ColorTargetState, ColorWrites, FragmentState, PipelineCache, RenderPassDescriptor,
    RenderPipelineDescriptor, Sampler, SamplerBindingType, SamplerDescriptor, ShaderStages, TextureFormat, TextureSampleType, TextureViewId,
};
use bevy::render::renderer::{RenderContext, RenderDevice, ViewQuery};
use bevy::render::view::{ExtractedView, ResolvedCompositingSpace, ViewTarget, prepare_view_targets};
use bevy::render::{Render, RenderApp, RenderStartup, RenderSystems};
use bevy::ui_render::{TransparentUi, UiCameraView, UiViewTarget, ui_pass};

pub struct ScreenPassPlugin;

impl Plugin for ScreenPassPlugin {
    fn build(&self, _app: &mut App) {}

    // В `finish`: системы Bevy к этому времени точно добавлены.
    fn finish(&self, app: &mut App) {
        let Some(render) = app.get_sub_app_mut(RenderApp) else { return };
        if std::env::var("MRPG_SCREEN_COPY").is_ok_and(|v| v.trim() == "1") {
            info!("Последний шаг кадра: копия в окно, как у Bevy (MRPG_SCREEN_COPY=1)");
            return;
        }
        let _ = render.remove_systems_in_set(Core3d, cas, ScheduleCleanupPolicy::RemoveSystemsOnly);
        let _ = render.remove_systems_in_set(Core3d, ui_pass, ScheduleCleanupPolicy::RemoveSystemsOnly);
        render.add_systems(RenderStartup, init).add_systems(Render, choose.in_set(RenderSystems::PrepareViews).after(prepare_view_targets)).add_systems(
            Core3d,
            (
                (cas.run_if(not(to_screen)), sharpen_to_screen).after(tonemapping).after(fxaa).after(smaa).in_set(Core3dSystems::PostProcess),
                (ui_pass.run_if(not(to_screen)), ui_to_screen).after(Core3dSystems::PostProcess).before(upscaling),
            ),
        );
        info!("Последний шаг кадра: сразу в окно");
    }
}

/// Камера в этом кадре рисует последние шаги сразу в окно — этим конвейером резкости.
#[derive(Component)]
struct ToScreen(CachedRenderPipelineId);

fn to_screen(view: ViewQuery<Has<ToScreen>>) -> bool {
    view.into_inner()
}

#[derive(Resource)]
struct Sharpen {
    layout: BindGroupLayoutDescriptor,
    sampler: Sampler,
    /// Как у Bevy, без формата картинки.
    pipeline: RenderPipelineDescriptor,
    /// По форматам окна и картинки сцены.
    ready: HashMap<TextureFormat, CachedRenderPipelineId>,
}

fn init(mut commands: Commands, device: Res<RenderDevice>, fullscreen: Res<FullscreenShader>, assets: Res<AssetServer>) {
    let layout = BindGroupLayoutDescriptor::new(
        "sharpen to screen",
        &BindGroupLayoutEntries::sequential(ShaderStages::FRAGMENT, (texture_2d(TextureSampleType::Float { filterable: true }), sampler(SamplerBindingType::Filtering), uniform_buffer::<CasUniform>(true))),
    );
    let pipeline = RenderPipelineDescriptor {
        label: Some("sharpen to screen".into()),
        layout: vec![layout.clone()],
        vertex: fullscreen.to_vertex_state(),
        fragment: Some(FragmentState { shader: assets.load("embedded://bevy_anti_alias/contrast_adaptive_sharpening/robust_contrast_adaptive_sharpening.wesl"), ..default() }),
        ..default()
    };
    commands.insert_resource(Sharpen { layout, sampler: device.create_sampler(&SamplerDescriptor::default()), pipeline, ready: default() });
}

/// Какие камеры рисуют сразу в окно. До очереди рисования: конвейеры интерфейса собираются под формат
/// того, на что он ляжет.
#[allow(clippy::type_complexity)]
fn choose(
    mut commands: Commands,
    sharpen: Option<ResMut<Sharpen>>,
    mut cache: ResMut<PipelineCache>,
    mut cameras: Query<(Entity, &ViewTarget, &mut ExtractedCamera, Has<CasUniform>, Option<&ResolvedCompositingSpace>, Has<ToScreen>)>,
    mut interface: Query<(&mut ExtractedView, &UiViewTarget)>,
) {
    let Some(mut sharpen) = sharpen else { return };
    let mut formats = Vec::new();
    for (camera, target, mut settings, sharpens, space, was) in &mut cameras {
        // Кадр камеры — всё, что будет в окне под интерфейсом: её точки заменяют прежние, а не ложатся
        // поверх чужих.
        let alone = settings.sorted_camera_index_for_target == 0
            && settings.viewport.is_none()
            && matches!(settings.output_mode, CameraOutputMode::Write { blend_state: None, .. })
            && ResolvedCompositingSpace::space(space).is_none();
        let pipeline = target.out_texture_view_format().filter(|_| sharpens && alone).and_then(|format| {
            let sharpen = &mut *sharpen;
            let id = *sharpen.ready.entry(format).or_insert_with(|| {
                let mut pipeline = sharpen.pipeline.clone();
                if let Some(fragment) = &mut pipeline.fragment {
                    fragment.targets = vec![Some(ColorTargetState { format, blend: None, write_mask: ColorWrites::ALL })];
                }
                cache.queue_render_pipeline(pipeline)
            });
            // Шейдер крошечный. Без ожидания первые кадры шли бы ещё через копию, а потом интерфейс
            // мигнул бы: его конвейеры пришлось бы собирать под другой формат.
            cache.block_on_render_pipeline(id);
            cache.get_render_pipeline(id).map(|_| (format, id))
        });
        match pipeline {
            Some((format, id)) => {
                commands.entity(camera).insert(ToScreen(id));
                // Копировать нечего: `upscaling` камеру пропускает.
                settings.output_mode = CameraOutputMode::Skip;
                formats.push((camera, format));
            }
            None if was => {
                commands.entity(camera).remove::<ToScreen>();
            }
            None => {}
        }
    }
    for (mut view, target) in &mut interface {
        if let Some((_, format)) = formats.iter().find(|(camera, _)| *camera == target.0) {
            view.target_format = *format;
        }
    }
}

/// Подчёркивание резкости (`cas` у Bevy), но пишет в окно.
#[allow(clippy::type_complexity)]
fn sharpen_to_screen(
    view: ViewQuery<(&ViewTarget, &ToScreen, &DynamicUniformIndex<CasUniform>)>,
    sharpen: Res<Sharpen>,
    cache: Res<PipelineCache>,
    uniforms: Res<ComponentUniforms<CasUniform>>,
    mut ctx: RenderContext,
    mut group: Local<Option<(BufferId, TextureViewId, BindGroup)>>,
) {
    let (target, ToScreen(pipeline), strength) = view.into_inner();
    let (Some(pipeline), Some(buffer), Some(binding)) = (cache.get_render_pipeline(*pipeline), uniforms.buffer().map(|b| b.id()), uniforms.binding()) else { return };
    let frame = target.main_texture_view();
    if group.as_ref().is_none_or(|(b, view, _)| *b != buffer || *view != frame.id()) {
        let new = ctx.render_device().create_bind_group("sharpen to screen", &cache.get_bind_group_layout(&sharpen.layout), &BindGroupEntries::sequential((frame, &sharpen.sampler, binding)));
        *group = Some((buffer, frame.id(), new));
    }
    let (Some((_, _, group)), Some(mut screen)) = (group.as_ref(), target.out_texture_color_attachment(Some(LinearRgba::BLACK))) else { return };
    screen.ops.load = crate::glow::painted_over();

    let diagnostics = ctx.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let mut pass = ctx.begin_tracked_render_pass(RenderPassDescriptor {
        label: Some("contrast_adaptive_sharpening"),
        color_attachments: &[Some(screen)],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    let span = diagnostics.pass_span(&mut pass, "contrast_adaptive_sharpening");
    pass.set_render_pipeline(pipeline);
    pass.set_bind_group(0, group, &[strength.index()]);
    pass.draw(0..3, 0..1);
    span.end(&mut pass);
}

/// Интерфейс (`ui_pass` у Bevy), но поверх окна.
fn ui_to_screen(
    world: &World,
    view: ViewQuery<(&UiCameraView, &ViewTarget), With<ToScreen>>,
    interface: Query<&ExtractedView>,
    phases: Res<ViewSortedRenderPhases<TransparentUi>>,
    mut ctx: RenderContext,
) {
    let (UiCameraView(interface_view), target) = view.into_inner();
    let Some(phase) = interface.get(*interface_view).ok().and_then(|v| phases.get(&v.retained_view_entity)) else { return };
    if phase.items.is_empty() {
        return;
    }
    let Some(screen) = target.out_texture_color_attachment(None) else { return };

    let diagnostics = ctx.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let mut pass = ctx.begin_tracked_render_pass(RenderPassDescriptor {
        label: Some("ui"),
        color_attachments: &[Some(screen)],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    let span = diagnostics.pass_span(&mut pass, "ui");
    if let Err(e) = phase.render(&mut pass, world, *interface_view) {
        error!("Интерфейс не нарисован: {e:?}");
    }
    span.end(&mut pass);
}

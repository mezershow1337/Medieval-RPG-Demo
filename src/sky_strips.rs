//! Карты неба (облака — `cloud_map.rs`, дальние горы — `mountain_map.rs`) рисуются понемногу, по
//! полоске за кадр. Здесь — сама отрисовка полоски: треугольник во всю картинку карты,
//! обрезанный по полоске, и больше ничего.
//!
//! Раньше полоску рисовала камера Bevy с листом во весь вид. Такая камера каждый кадр очищает
//! свои картинки (цвет и глубину) во всю величину карты, а готовое перекладывает в карту: на
//! RX 580 около полумиллисекунды сверх самих облаков, и столько же картинок в видеопамяти. А
//! процессор на каждую камеру заново обходит сцену.

use bevy::core_pipeline::FullscreenShader;
use bevy::core_pipeline::schedule::camera_driver;
use bevy::ecs::system::{StaticSystemParam, SystemParamItem};
use bevy::prelude::*;
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::material_bind_groups::FallbackBuffer;
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::{
    AsBindGroup, BindGroupLayoutDescriptor, CachedRenderPipelineId, ColorTargetState, ColorWrites, FragmentState, LoadOp, Operations, PipelineCache, RenderPassColorAttachment,
    RenderPassDescriptor, RenderPipelineDescriptor, StoreOp, TextureFormat,
};
use bevy::render::renderer::{RenderContext, RenderDevice, RenderGraph, RenderGraphSystems};
use bevy::render::storage::GpuShaderBuffer;
use bevy::render::texture::GpuImage;
use bevy::render::{Extract, ExtractSchedule, RenderApp, RenderStartup};
use std::marker::PhantomData;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Карта неба: поля — то, что читает её шейдер (группа 0).
pub trait SkyMap: AsBindGroup + Clone + Send + Sync + 'static {
    /// Шейдер точки карты.
    const SHADER: &'static str;
    /// Имя в замерах видеокарты.
    const NAME: &'static str;
    /// Картинка карты.
    const FORMAT: TextureFormat = FORMAT;
}

/// Обычная картинка карты: в неё пишут эти проходы, её же читают небо и вода.
pub const FORMAT: TextureFormat = TextureFormat::Rgba8UnormSrgb;

/// Что нарисовать в этом кадре.
#[derive(Resource, Clone)]
pub struct Strip<M: SkyMap> {
    pub map: M,
    pub image: Handle<Image>,
    /// Точки картинки, которые рисуются в этом кадре; пусто — ничего.
    pub area: URect,
    drawn: Arc<AtomicBool>,
}

impl<M: SkyMap> Strip<M> {
    pub fn new(map: M, image: Handle<Image>) -> Self {
        Strip { map, image, area: URect::default(), drawn: default() }
    }

    /// Видеокарта уже рисует: шейдер собран. До этого полоски пропадают, и начинать карту рано.
    pub fn drawn(&self) -> bool {
        self.drawn.load(Ordering::Relaxed)
    }
}

pub struct SkyStripPlugin<M>(PhantomData<fn() -> M>);

impl<M> Default for SkyStripPlugin<M> {
    fn default() -> Self {
        SkyStripPlugin(PhantomData)
    }
}

impl<M: SkyMap> Plugin for SkyStripPlugin<M> {
    fn build(&self, app: &mut App) {
        let Some(render) = app.get_sub_app_mut(RenderApp) else { return };
        render
            .add_systems(RenderStartup, init::<M>)
            .add_systems(ExtractSchedule, extract::<M>)
            .add_systems(RenderGraph, draw::<M>.in_set(RenderGraphSystems::Render).before(camera_driver));
    }
}

#[derive(Resource)]
struct Pipeline<M> {
    layout: BindGroupLayoutDescriptor,
    id: CachedRenderPipelineId,
    of: PhantomData<fn() -> M>,
}

fn init<M: SkyMap>(mut commands: Commands, device: Res<RenderDevice>, cache: Res<PipelineCache>, screen: Res<FullscreenShader>, assets: Res<AssetServer>) {
    let layout = M::bind_group_layout_descriptor(&device);
    let id = cache.queue_render_pipeline(RenderPipelineDescriptor {
        label: Some(M::NAME.into()),
        layout: vec![layout.clone()],
        vertex: screen.to_vertex_state(),
        fragment: Some(FragmentState {
            shader: assets.load(M::SHADER),
            targets: vec![Some(ColorTargetState { format: M::FORMAT, blend: None, write_mask: ColorWrites::ALL })],
            ..default()
        }),
        ..default()
    });
    commands.insert_resource(Pipeline::<M> { layout, id, of: PhantomData });
}

fn extract<M: SkyMap>(strip: Extract<Option<Res<Strip<M>>>>, mut commands: Commands) {
    if let Some(strip) = strip.as_deref() {
        commands.insert_resource(strip.clone());
    }
}

#[allow(clippy::too_many_arguments)]
fn draw<M: SkyMap>(
    strip: Option<Res<Strip<M>>>,
    pipeline: Option<Res<Pipeline<M>>>,
    cache: Res<PipelineCache>,
    images: Res<RenderAssets<GpuImage>>,
    device: Res<RenderDevice>,
    fallback: Res<FallbackBuffer>,
    buffers: Res<RenderAssets<GpuShaderBuffer>>,
    param: StaticSystemParam<M::Param>,
    mut ctx: RenderContext,
) {
    let (Some(strip), Some(pipeline)) = (strip.filter(|s| !s.area.is_empty()), pipeline) else { return };
    let (Some(target), Some(ready)) = (images.get(&strip.image), cache.get_render_pipeline(pipeline.id)) else { return };
    let mut param: SystemParamItem<M::Param> = param.into_inner();
    // Ошибка — ещё не загружена картинка карты (шум облаков): попробуем в следующем кадре.
    let Ok(group) = strip.map.as_bind_group(&pipeline.layout, &device, &cache, &fallback, &buffers, &mut param) else { return };
    let recorder = ctx.diagnostic_recorder();
    let diagnostics = recorder.as_deref();
    let mut pass = ctx.begin_tracked_render_pass(RenderPassDescriptor {
        label: Some(M::NAME),
        color_attachments: &[Some(RenderPassColorAttachment {
            view: &target.texture_view,
            depth_slice: None,
            resolve_target: None,
            ops: Operations { load: LoadOp::Load, store: StoreOp::Store },
        })],
        ..default()
    });
    let span = diagnostics.pass_span(&mut pass, M::NAME);
    let URect { min, max } = strip.area;
    pass.set_scissor_rect(min.x, min.y, max.x - min.x, max.y - min.y);
    pass.set_render_pipeline(ready);
    pass.set_bind_group(0, &group.bind_group, &[]);
    pass.draw(0..3, 0..1);
    span.end(&mut pass);
    strip.drawn.store(true, Ordering::Relaxed);
}

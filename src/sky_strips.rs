//! Карты неба (облака — `cloud_map.rs`, дальние горы — `mountain_map.rs`, небо для воды —
//! `water_sky.rs`) рисуются понемногу, по полоске за кадр. Здесь — сама отрисовка полоски, и больше
//! ничего.
//!
//! Раньше полоску рисовала камера Bevy с листом во весь вид. Такая камера каждый кадр очищает
//! свои картинки (цвет и глубину) во всю величину карты, а готовое перекладывает в карту: на
//! RX 580 около полумиллисекунды сверх самих облаков, и столько же картинок в видеопамяти. А
//! процессор на каждую камеру заново обходит сцену.
//!
//! Полоску считает вычислительный шейдер, и не отдельно, а пока видеокарта рисует глубину кадра и
//! тени (`passes_overlap` в копии `bevy_render`). Глубина — это вершины и растр, вычислители карты при ней
//! почти свободны; а лучи сквозь облака и по горам долгие, и отдельно от всего видеокарта большую
//! часть времени просто ждала их. Считается полоска в черновик, а в карту переносится потом: купол
//! неба с картой гор рисуется и в глубину, и если писать прямо в карту, видеокарта ждала бы перед
//! глубиной конца расчёта. `MRPG_OVERLAP=0` — полоску рисует, как раньше, треугольник во всю карту,
//! до всех камер.

use crate::depth_pyramid::first_prepass;
use bevy::core_pipeline::mip_generation::experimental::depth::early_downsample_depth;
use bevy::core_pipeline::prepass::node::early_prepass;
use bevy::core_pipeline::schedule::camera_driver;
use bevy::core_pipeline::{Core3d, FullscreenShader};
use bevy::ecs::system::{StaticSystemParam, SystemParamItem};
use bevy::image::ImageSampler;
use bevy::pbr::{EARLY_SHADOW_PASS, all_shared_shadow_passes, per_view_shadow_pass, prepare_early_draws};
use bevy::prelude::*;
use bevy::render::camera::ExtractedCamera;
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::material_bind_groups::FallbackBuffer;
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::binding_types::{texture_storage_2d, uniform_buffer};
use bevy::render::render_resource::{
    AsBindGroup, BindGroup, BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, Buffer, BufferDescriptor, BufferUsages, CachedComputePipelineId, CachedRenderPipelineId,
    ColorTargetState, ColorWrites, ComputePassDescriptor, ComputePipelineDescriptor, Extent3d, FragmentState, LoadOp, Operations, Origin3d, PipelineCache, RenderPassColorAttachment,
    RenderPassDescriptor, RenderPipelineDescriptor, ShaderStages, StorageTextureAccess, StoreOp, TexelCopyTextureInfo, Texture, TextureAspect, TextureDescriptor, TextureDimension, TextureFormat,
    TextureUsages, TextureViewDescriptor,
};
use bevy::render::renderer::{CurrentView, RenderContext, RenderDevice, RenderGraph, RenderGraphSystems, RenderQueue, keep_encoder_open, passes_overlap};
use bevy::render::storage::GpuShaderBuffer;
use bevy::render::texture::GpuImage;
use bevy::render::{Extract, ExtractSchedule, RenderApp, RenderStartup};
use std::marker::PhantomData;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Сторона рабочей группы шейдеров карт: полоска такой ширины занимает видеокарту целиком, а не
/// оставляет часть её дорожек пустыми.
pub const GROUP: u32 = 8;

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

/// Пустая картинка карты. Вычислительный шейдер не пишет в форматы с кодировкой sRGB, поэтому точки
/// лежат в обычном, а читают (и рисуют) её через вид с кодировкой: числа в памяти те же.
pub fn map_image<M: SkyMap>(size: UVec2) -> Image {
    let stored = M::FORMAT.remove_srgb_suffix();
    let mut img = Image::new_target_texture(size.x, size.y, stored, (stored != M::FORMAT).then_some(M::FORMAT));
    img.texture_descriptor.usage |= TextureUsages::STORAGE_BINDING;
    if let Some(view) = &mut img.texture_view_descriptor {
        view.usage = Some(TextureUsages::TEXTURE_BINDING | TextureUsages::RENDER_ATTACHMENT);
    }
    img.sampler = ImageSampler::linear();
    img
}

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
        render.add_systems(RenderStartup, init::<M>).add_systems(ExtractSchedule, extract::<M>);
        if passes_overlap() {
            render
                .add_systems(
                    Core3d,
                    (
                        compute::<M>.after(prepare_early_draws).before(early_prepass).before(first_prepass).before(all_shared_shadow_passes).before(per_view_shadow_pass::<EARLY_SHADOW_PASS>).before(release_encoder),
                        put::<M>.after(release_encoder).before(early_downsample_depth),
                    )
                        .run_if(camera_view),
                )
                // Без камеры мира (меню, загрузка) полоска не должна пропасть: в карте осталась бы дыра.
                .add_systems(RenderGraph, (compute::<M>, put::<M>).chain().in_set(RenderGraphSystems::Render).after(camera_driver));
            if !render.world().contains_resource::<Released>() {
                render.init_resource::<Released>().add_systems(Core3d, release_encoder.after(early_prepass).after(first_prepass).after(all_shared_shadow_passes).after(per_view_shadow_pass::<EARLY_SHADOW_PASS>));
            }
        } else {
            render.add_systems(RenderGraph, draw::<M>.in_set(RenderGraphSystems::Render).before(camera_driver));
        }
    }
}

/// [`release_encoder`] уже в расписании: он один на все карты.
#[derive(Resource, Default)]
struct Released;

/// Полоски, глубина и тени записаны — список команд можно снова делить.
fn release_encoder() {
    keep_encoder_open(false);
}

/// Рисуется ли сейчас вид камеры (а не грань тени факела).
fn camera_view(view: Res<CurrentView>, cameras: Query<(), With<ExtractedCamera>>) -> bool {
    cameras.contains(view.entity())
}

#[derive(Resource)]
struct Pipeline<M> {
    layout: BindGroupLayoutDescriptor,
    work: Work,
    of: PhantomData<fn() -> M>,
}

/// Черновик, в который считается полоска: её левый верхний угол — в его углу.
#[derive(Resource)]
struct Draft<M> {
    texture: Option<Texture>,
    /// Место полоски в карте и в черновике, для шейдера.
    strip: Buffer,
    /// Полоска посчитана: в какую карту её перенести и куда.
    ready: Option<(Texture, URect)>,
    of: PhantomData<fn() -> M>,
}

/// Чем рисуется полоска.
enum Work {
    Triangle(CachedRenderPipelineId),
    /// Группа 1 — картинка карты и сама полоска.
    Compute(CachedComputePipelineId, BindGroupLayoutDescriptor),
}

fn init<M: SkyMap>(mut commands: Commands, device: Res<RenderDevice>, cache: Res<PipelineCache>, screen: Res<FullscreenShader>, assets: Res<AssetServer>) {
    let mut layout = M::bind_group_layout_descriptor(&device);
    let work = if passes_overlap() {
        for entry in &mut layout.entries {
            entry.visibility = ShaderStages::COMPUTE;
        }
        let out = BindGroupLayoutDescriptor::new(
            "sky strip",
            &BindGroupLayoutEntries::sequential(ShaderStages::COMPUTE, (texture_storage_2d(M::FORMAT.remove_srgb_suffix(), StorageTextureAccess::WriteOnly), uniform_buffer::<UVec4>(false))),
        );
        let id = cache.queue_compute_pipeline(ComputePipelineDescriptor {
            label: Some(M::NAME.into()),
            layout: vec![layout.clone(), out.clone()],
            shader: assets.load(M::SHADER),
            entry_point: Some("compute".into()),
            ..default()
        });
        let strip = device.create_buffer(&BufferDescriptor { label: Some("sky strip"), size: size_of::<UVec4>() as u64, usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST, mapped_at_creation: false });
        commands.insert_resource(Draft::<M> { texture: None, strip, ready: None, of: PhantomData });
        Work::Compute(id, out)
    } else {
        Work::Triangle(cache.queue_render_pipeline(RenderPipelineDescriptor {
            label: Some(M::NAME.into()),
            layout: vec![layout.clone()],
            vertex: screen.to_vertex_state(),
            fragment: Some(FragmentState {
                shader: assets.load(M::SHADER),
                targets: vec![Some(ColorTargetState { format: M::FORMAT, blend: None, write_mask: ColorWrites::ALL })],
                ..default()
            }),
            ..default()
        }))
    };
    commands.insert_resource(Pipeline::<M> { layout, work, of: PhantomData });
}

fn extract<M: SkyMap>(strip: Extract<Option<Res<Strip<M>>>>, mut commands: Commands) {
    if let Some(strip) = strip.as_deref() {
        commands.insert_resource(strip.clone());
    }
}

/// Группа 0: то, что читает шейдер карты. `None` — ещё не загружена её картинка (шум облаков):
/// попробуем в следующем кадре.
#[derive(bevy::ecs::system::SystemParam)]
struct Paint<'w, 's, M: SkyMap> {
    cache: Res<'w, PipelineCache>,
    device: Res<'w, RenderDevice>,
    fallback: Res<'w, FallbackBuffer>,
    buffers: Res<'w, RenderAssets<GpuShaderBuffer>>,
    param: StaticSystemParam<'w, 's, <M as AsBindGroup>::Param>,
}

impl<M: SkyMap> Paint<'_, '_, M> {
    fn group(self, map: &M, layout: &BindGroupLayoutDescriptor) -> Option<BindGroup> {
        let mut param: SystemParamItem<<M as AsBindGroup>::Param> = self.param.into_inner();
        Some(map.as_bind_group(layout, &self.device, &self.cache, &self.fallback, &self.buffers, &mut param).ok()?.bind_group)
    }
}

/// Полоска вычислительным шейдером. Берётся она один раз за кадр: у первой камеры мира.
fn compute<M: SkyMap>(
    strip: Option<ResMut<Strip<M>>>,
    pipeline: Option<Res<Pipeline<M>>>,
    draft: Option<ResMut<Draft<M>>>,
    images: Res<RenderAssets<GpuImage>>,
    queue: Res<RenderQueue>,
    paint: Paint<M>,
    mut ctx: RenderContext,
) {
    let (Some(mut strip), Some(pipeline), Some(mut draft)) = (strip.filter(|s| !s.area.is_empty()), pipeline, draft) else { return };
    let Work::Compute(id, out) = &pipeline.work else { return };
    let cache = Res::clone(&paint.cache);
    let device = paint.device.clone();
    let (Some(target), Some(ready)) = (images.get(&strip.image), cache.get_compute_pipeline(*id)) else { return };
    let Some(group) = paint.group(&strip.map, &pipeline.layout) else { return };
    let (area, format) = (strip.area, M::FORMAT.remove_srgb_suffix());
    let map = &target.texture;
    // Всю карту разом рисуют редко (вход в игру, прыжок времени): она идёт прямо на место.
    let whole = area.size() == UVec2::new(map.width(), map.height());
    let to = if whole {
        map.create_view(&TextureViewDescriptor { format: Some(format), usage: Some(TextureUsages::STORAGE_BINDING), ..default() })
    } else {
        let need = draft_size(draft.texture.as_ref().map(|t| UVec2::new(t.width(), t.height())), area.size());
        if draft.texture.as_ref().is_none_or(|t| UVec2::new(t.width(), t.height()) != need) {
            draft.texture = Some(device.create_texture(&TextureDescriptor {
                label: Some("sky strip draft"),
                size: Extent3d { width: need.x, height: need.y, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: TextureDimension::D2,
                format,
                usage: TextureUsages::STORAGE_BINDING | TextureUsages::COPY_SRC,
                view_formats: &[],
            }));
        }
        draft.ready = Some((map.clone(), area));
        draft.texture.as_ref().unwrap().create_view(&TextureViewDescriptor::default())
    };
    let place = if whole { area.min } else { UVec2::ZERO };
    let place = [area.min.x, area.min.y, place.x, place.y].map(u32::to_ne_bytes).concat();
    queue.write_buffer(&draft.strip, 0, &place);
    let to = device.create_bind_group("sky strip", &cache.get_bind_group_layout(out), &BindGroupEntries::sequential((&to, draft.strip.as_entire_binding())));
    // Глубина кадра и тени должны попасть в тот же список команд: между списками видеокарта ждёт.
    keep_encoder_open(true);
    let recorder = ctx.diagnostic_recorder();
    let diagnostics = recorder.as_deref();
    let mut pass = ctx.command_encoder().begin_compute_pass(&ComputePassDescriptor { label: Some(M::NAME), timestamp_writes: None });
    let span = diagnostics.pass_span(&mut pass, M::NAME);
    pass.set_pipeline(ready);
    pass.set_bind_group(0, &group, &[]);
    pass.set_bind_group(1, &to, &[]);
    pass.dispatch_workgroups(area.width().div_ceil(GROUP), area.height().div_ceil(GROUP), 1);
    span.end(&mut pass);
    strip.drawn.store(true, Ordering::Relaxed);
    strip.area = URect::default();
}

/// Сторона черновика: не меньше полоски и того, что уже есть, целыми рабочими группами. Полоски от
/// кадра к кадру чуть разные, и черновик под каждую заново не заводится.
fn draft_size(now: Option<UVec2>, strip: UVec2) -> UVec2 {
    let fits = |x: u32| x.next_multiple_of(GROUP);
    now.unwrap_or_default().max(UVec2::new(fits(strip.x), fits(strip.y)))
}

/// Готовая полоска — из черновика в карту.
fn put<M: SkyMap>(draft: Option<ResMut<Draft<M>>>, mut ctx: RenderContext) {
    let Some(mut draft) = draft else { return };
    let Some((map, area)) = draft.ready.take() else { return };
    let Some(from) = &draft.texture else { return };
    fn part(texture: &Texture, at: UVec2) -> TexelCopyTextureInfo<'_> {
        TexelCopyTextureInfo { texture, mip_level: 0, origin: Origin3d { x: at.x, y: at.y, z: 0 }, aspect: TextureAspect::All }
    }
    ctx.command_encoder().copy_texture_to_texture(part(from, UVec2::ZERO), part(&map, area.min), Extent3d { width: area.width(), height: area.height(), depth_or_array_layers: 1 });
}

/// Полоска треугольником во всю карту, обрезанным по ней (`MRPG_OVERLAP=0`).
fn draw<M: SkyMap>(strip: Option<Res<Strip<M>>>, pipeline: Option<Res<Pipeline<M>>>, images: Res<RenderAssets<GpuImage>>, paint: Paint<M>, mut ctx: RenderContext) {
    let (Some(strip), Some(pipeline)) = (strip.filter(|s| !s.area.is_empty()), pipeline) else { return };
    let Work::Triangle(id) = &pipeline.work else { return };
    let cache = Res::clone(&paint.cache);
    let (Some(target), Some(ready)) = (images.get(&strip.image), cache.get_render_pipeline(*id)) else { return };
    let Some(group) = paint.group(&strip.map, &pipeline.layout) else { return };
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
    pass.set_bind_group(0, &group, &[]);
    pass.draw(0..3, 0..1);
    span.end(&mut pass);
    strip.drawn.store(true, Ordering::Relaxed);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draft_holds_the_strip_and_does_not_shrink() {
        let first = draft_size(None, UVec2::new(2048, 13));
        assert_eq!(first, UVec2::new(2048, 16));
        assert_eq!(draft_size(Some(first), UVec2::new(2048, 8)), first);
        assert_eq!(draft_size(Some(first), UVec2::new(2048, 40)), UVec2::new(2048, 40));
    }
}

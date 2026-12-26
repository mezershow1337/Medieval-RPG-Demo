//! Копия кадра для моря — только когда море видно, и вода с прозрачным одним проходом.
//!
//! Вода преломляет дно и отражает город: для этого Bevy перед ней копирует весь нарисованный кадр.
//! Сетка моря ходит за камерой и стоит в кадре всегда, так что копия делалась и на улице, откуда
//! моря не видно ни точкой: на RX 580 во весь экран это около половины миллисекунды.
//!
//! Видно ли море, знает только видеокарта, она и решает: по готовой глубине кадра проверяется каждая
//! точка экрана, проходит ли луч до неё ниже гребней волн (`shaders/sea_seen.wesl`). Если нет ни
//! одной, команда рисования копии остаётся с нулём вершин. Ошибиться можно только в одну сторону:
//! скопировать зря. Чужих мешей это не касается: если на экран просвечивает что-то кроме моря, кадр
//! копируется всегда.
//!
//! Вода и прозрачное (дым, стекло, огонь) у Bevy — два прохода подряд в один и тот же кадр, и между
//! ними видеокарта ждёт. Здесь это один проход: порядок рисования тот же.
//!
//! `MRPG_SEA_PASS=0` — как у Bevy (для замеров «до/после»).

use crate::graphics::sky_dome_radius;
use crate::settings::Settings;
use crate::water::{SeaLevel, SeaSurface, WAVES, wave_amp};
use bevy::asset::{embedded_asset, load_embedded_asset};
use bevy::camera::{MainPassResolutionOverride, Viewport};
use bevy::core_pipeline::core_3d::{Transparent3d, main_opaque_pass_3d, main_transparent_pass_3d};
use bevy::core_pipeline::oit::OrderIndependentTransparencySettings;
use bevy::core_pipeline::prepass::ViewPrepassTextures;
use bevy::core_pipeline::prepass::node::late_prepass;
use bevy::core_pipeline::{Core3d, Core3dSystems, FullscreenShader};
use bevy::ecs::schedule::ScheduleCleanupPolicy;
use bevy::image::ToExtents;
use bevy::pbr::{ScreenSpaceTransmission, Transmissive3d, ViewTransmissionTexture, main_build_indirect_parameters, main_transmissive_pass_3d, prepare_main_draws};
use bevy::prelude::*;
use bevy::render::camera::{ExtractedCamera, TemporalJitter};
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::render_phase::ViewSortedRenderPhases;
use bevy::render::render_resource::binding_types::{storage_buffer_sized, texture_2d, texture_depth_2d, uniform_buffer_sized};
use bevy::render::render_resource::{
    BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, Buffer, BufferDescriptor, BufferUsages, CachedComputePipelineId, CachedRenderPipelineId, ColorTargetState, ColorWrites,
    ComputePassDescriptor, ComputePipelineDescriptor, FragmentState, LoadOp, Operations, PipelineCache, RenderPassColorAttachment, RenderPassDescriptor, RenderPipelineDescriptor, ShaderStages, StoreOp,
    TextureFormat, TextureSampleType,
};
use bevy::render::renderer::{CurrentView, RenderContext, RenderDevice, RenderQueue, ViewQuery};
use bevy::render::sync_world::MainEntity;
use bevy::render::view::{ExtractedView, ViewDepthStencilTexture, ViewTarget};
use bevy::render::{Extract, ExtractSchedule, Render, RenderApp, RenderStartup, RenderSystems};

pub struct SeaPassPlugin;

impl Plugin for SeaPassPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "shaders/sea_seen.wesl");
    }

    // В `finish`: системы Bevy к этому времени точно добавлены.
    fn finish(&self, app: &mut App) {
        if std::env::var("MRPG_SEA_PASS").is_ok_and(|v| v.trim() == "0") {
            info!("Море: копия кадра всегда, как у Bevy (MRPG_SEA_PASS=0)");
            return;
        }
        let Some(render) = app.get_sub_app_mut(RenderApp) else { return };
        let sea = render.remove_systems_in_set(Core3d, main_transmissive_pass_3d, ScheduleCleanupPolicy::RemoveSystemsOnly);
        let transparent = render.remove_systems_in_set(Core3d, main_transparent_pass_3d, ScheduleCleanupPolicy::RemoveSystemsOnly);
        let (Ok(1), Ok(1)) = (&sea, &transparent) else {
            // Половина проходов пропала бы: лучше сразу увидеть, чем искать, куда делись вода и дым.
            panic!("проходы воды и прозрачного у Bevy не те, что ждали: {sea:?}, {transparent:?}");
        };
        render
            .add_systems(RenderStartup, init)
            .add_systems(ExtractSchedule, extract)
            .add_systems(Render, next_frame.in_set(RenderSystems::PrepareResources))
            .add_systems(
                Core3d,
                (
                    // Рядом с последними расчётами перед раскраской: лишнего ожидания она не добавляет.
                    look_for_sea.after(late_prepass).after(main_build_indirect_parameters).before(prepare_main_draws).before(Core3dSystems::MainPass),
                    (
                        (main_transmissive_pass_3d, main_transparent_pass_3d).chain().run_if(not(one_pass)),
                        sea_and_transparent.run_if(one_pass),
                    )
                        .after(main_opaque_pass_3d)
                        .in_set(Core3dSystems::MainPass),
                ),
            );
    }
}

/// Море в мире рендера.
#[derive(Resource)]
struct Sea {
    entity: MainEntity,
    /// Выше этого вода не поднимается, м.
    top: f32,
    /// Радиус купола неба, м.
    dome: f32,
}

fn extract(sea: Extract<Query<Entity, With<SeaSurface>>>, level: Extract<Option<Res<SeaLevel>>>, settings: Extract<Option<Res<Settings>>>, mut commands: Commands) {
    match (sea.single(), level.as_deref(), settings.as_deref()) {
        (Ok(entity), Some(level), Some(settings)) => {
            commands.insert_resource(Sea { entity: entity.into(), top: level.0 + highest_wave(wave_amp()), dome: sky_dome_radius(settings) });
        }
        _ => commands.remove_resource::<Sea>(),
    }
}

/// Насколько гребни поднимаются над уровнем моря: все волны сошлись, и чуть сверху.
fn highest_wave(amp: f32) -> f32 {
    WAVES.iter().map(|w| w[3]).sum::<f32>() * amp + 0.05
}

/// Как `Look` в `shaders/sea_seen.wesl`.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Look {
    below: Vec4,
    far: Vec4,
    size: UVec2,
}

impl Look {
    fn bytes(&self) -> [u8; 48] {
        let mut out = [0; 48];
        let words = self.below.to_array().into_iter().chain(self.far.to_array()).map(f32::to_bits).chain([self.size.x, self.size.y, 0, 0]);
        for (to, word) in out.chunks_exact_mut(4).zip(words) {
            to.copy_from_slice(&word.to_ne_bytes());
        }
        out
    }
}

/// Что проверять в каждой точке. `None` — камера у самой воды или под ней, либо это не
/// перспектива: тогда море считается видным.
fn look(world_from_view: Mat4, clip_from_view: Mat4, size: UVec2, top: f32, dome: f32) -> Option<Look> {
    // Ближняя плоскость стоит в стороне от глаза: у самых гребней она уже под водой.
    if world_from_view.w_axis.y < top + 0.5 || clip_from_view.w_axis.w == 1.0 {
        return None;
    }
    // Место точки — первые три строки этой матрицы на вектор точки, делённые на четвёртую; она у
    // всего, что видно, больше нуля (у бесконечно далёкого — ноль, и остаётся направление луча).
    let rows = (world_from_view * clip_from_view.inverse()).transpose();
    let near = clip_from_view.w_axis.z;
    let near_by_dome = near / (dome * 0.999);
    let side = |scale: f32| (near_by_dome / scale).powi(2);
    Some(Look { below: rows.y_axis - rows.w_axis * top, far: Vec4::new(side(clip_from_view.x_axis.x), side(clip_from_view.y_axis.y), near_by_dome * near_by_dome, 0.0), size })
}

#[derive(Resource)]
struct SeaSeen {
    layout: BindGroupLayoutDescriptor,
    pipeline: CachedComputePipelineId,
    copy_layout: BindGroupLayoutDescriptor,
    copy: CachedRenderPipelineId,
    look: Buffer,
    /// Команда рисования копии: ноль вершин или три.
    draw: Buffer,
    /// Вид, для которого в этом кадре проверено, видно ли море.
    view: Option<Entity>,
}

fn init(mut commands: Commands, device: Res<RenderDevice>, cache: Res<PipelineCache>, screen: Res<FullscreenShader>, assets: Res<AssetServer>) {
    let shader = load_embedded_asset!(assets.as_ref(), "shaders/sea_seen.wesl");
    let layout = BindGroupLayoutDescriptor::new(
        "sea seen",
        &BindGroupLayoutEntries::sequential(ShaderStages::COMPUTE, (uniform_buffer_sized(false, None), texture_depth_2d(), storage_buffer_sized(false, None))),
    );
    let pipeline = cache.queue_compute_pipeline(ComputePipelineDescriptor { label: Some("sea seen".into()), layout: vec![layout.clone()], shader: shader.clone(), entry_point: Some("seen".into()), ..default() });
    let copy_layout = BindGroupLayoutDescriptor::new("sea copy", &BindGroupLayoutEntries::single(ShaderStages::FRAGMENT, texture_2d(TextureSampleType::Float { filterable: false })));
    let copy = cache.queue_render_pipeline(RenderPipelineDescriptor {
        label: Some("sea copy".into()),
        layout: vec![copy_layout.clone()],
        vertex: screen.to_vertex_state(),
        fragment: Some(FragmentState {
            shader,
            entry_point: Some("copy".into()),
            targets: vec![Some(ColorTargetState { format: SCENE, blend: None, write_mask: ColorWrites::ALL })],
            ..default()
        }),
        ..default()
    });
    let buffer = |label, size, usage| device.create_buffer(&BufferDescriptor { label: Some(label), size, usage: usage | BufferUsages::COPY_DST, mapped_at_creation: false });
    commands.insert_resource(SeaSeen {
        layout,
        pipeline,
        copy_layout,
        copy,
        look: buffer("sea look", 48, BufferUsages::UNIFORM),
        draw: buffer("sea copy draw", 16, BufferUsages::STORAGE | BufferUsages::INDIRECT),
        view: None,
    });
}

/// Картинка кадра до перевода в цвета экрана.
const SCENE: TextureFormat = TextureFormat::Rgba16Float;

fn next_frame(seen: Option<ResMut<SeaSeen>>) {
    if let Some(mut seen) = seen {
        seen.view = None;
    }
}

/// Видно ли море этой камере. Хватает одной камеры за кадр: у остальных кадр копируется всегда.
#[allow(clippy::type_complexity)]
fn look_for_sea(
    view: ViewQuery<(&ExtractedCamera, &ExtractedView, &ViewPrepassTextures, &ViewTransmissionTexture, Option<&TemporalJitter>, Option<&MainPassResolutionOverride>)>,
    seen: Option<ResMut<SeaSeen>>,
    sea: Option<Res<Sea>>,
    phases: Res<ViewSortedRenderPhases<Transmissive3d>>,
    cache: Res<PipelineCache>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    mut ctx: RenderContext,
) {
    let entity = view.entity();
    let (camera, view, prepass, copy, jitter, resolution) = view.into_inner();
    let (Some(mut seen), Some(sea)) = (seen.filter(|s| s.view.is_none()), sea) else { return };
    let Some(phase) = phases.get(&view.retained_view_entity) else { return };
    let only_sea = phase.items.len() == 1 && phase.items.values().all(|item| item.entity.1 == sea.entity);
    let (Some(size), Some(depth)) = (camera.physical_target_size, prepass.depth_only_view()) else { return };
    if !only_sea || camera.viewport.is_some() || resolution.is_some() || copy.texture.format() != SCENE || size != UVec2::new(prepass.size.width, prepass.size.height) {
        return;
    }
    let (Some(pipeline), Some(_)) = (cache.get_compute_pipeline(seen.pipeline), cache.get_render_pipeline(seen.copy)) else { return };
    let mut clip_from_view = view.clip_from_view;
    if let Some(jitter) = jitter {
        jitter.jitter_projection(&mut clip_from_view, size.as_vec2());
    }
    let look = look(view.world_from_view.to_matrix(), clip_from_view, size, sea.top, sea.dome);
    let draw = [if look.is_none() { 3u32 } else { 0 }, 1, 0, 0].map(u32::to_ne_bytes).concat();
    queue.write_buffer(&seen.draw, 0, &draw);
    seen.view = Some(entity);
    let Some(look) = look else { return };
    queue.write_buffer(&seen.look, 0, &look.bytes());
    let group = device.create_bind_group("sea seen", &cache.get_bind_group_layout(&seen.layout), &BindGroupEntries::sequential((seen.look.as_entire_binding(), depth, seen.draw.as_entire_binding())));
    let recorder = ctx.diagnostic_recorder();
    let diagnostics = recorder.as_deref();
    let mut pass = ctx.command_encoder().begin_compute_pass(&ComputePassDescriptor { label: Some("sea seen"), timestamp_writes: None });
    let span = diagnostics.pass_span(&mut pass, "sea_seen");
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, &group, &[]);
    pass.dispatch_workgroups(size.x.div_ceil(8), size.y.div_ceil(8), 1);
    span.end(&mut pass);
}

/// Одного прохода на воду и прозрачное хватает: копия кадра нужна одна, и слоёв прозрачного,
/// которые складываются отдельно, у камеры нет.
fn one_pass(view: Res<CurrentView>, views: Query<Option<&ScreenSpaceTransmission>, Without<OrderIndependentTransparencySettings>>) -> bool {
    views.get(view.entity()).is_ok_and(|transmission| transmission.is_none_or(|t| t.steps == 1))
}

/// Копия кадра (если море видно), вода и всё прозрачное.
#[allow(clippy::type_complexity)]
fn sea_and_transparent(
    world: &World,
    view: ViewQuery<(&ExtractedCamera, &ExtractedView, &ViewTarget, Option<&ViewTransmissionTexture>, &ViewDepthStencilTexture, Option<&MainPassResolutionOverride>)>,
    transmissive: Res<ViewSortedRenderPhases<Transmissive3d>>,
    transparent: Res<ViewSortedRenderPhases<Transparent3d>>,
    seen: Option<Res<SeaSeen>>,
    cache: Res<PipelineCache>,
    device: Res<RenderDevice>,
    mut ctx: RenderContext,
) {
    let entity = view.entity();
    let (camera, view, target, copy, depth, resolution) = view.into_inner();
    let water = transmissive.get(&view.retained_view_entity).filter(|p| !p.items.is_empty() && copy.is_some());
    let transparent = transparent.get(&view.retained_view_entity).filter(|p| !p.items.is_empty());
    if water.is_none() && transparent.is_none() {
        return;
    }
    let recorder = ctx.diagnostic_recorder();
    let diagnostics = recorder.as_deref();
    if let (Some(_), Some(copy), Some(size)) = (water, copy, camera.physical_target_size) {
        let seen = seen.filter(|s| s.view == Some(entity));
        if let Some((seen, pipeline)) = seen.as_ref().and_then(|s| Some((s, cache.get_render_pipeline(s.copy)?))) {
            let group = device.create_bind_group("sea copy", &cache.get_bind_group_layout(&seen.copy_layout), &BindGroupEntries::single(target.main_texture_view()));
            let mut pass = ctx.begin_tracked_render_pass(RenderPassDescriptor {
                label: Some("sea copy"),
                color_attachments: &[Some(RenderPassColorAttachment { view: &copy.view, depth_slice: None, resolve_target: None, ops: Operations { load: LoadOp::Load, store: StoreOp::Store } })],
                ..default()
            });
            let span = diagnostics.pass_span(&mut pass, "sea_copy");
            pass.set_render_pipeline(pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.draw_indirect(&seen.draw, 0);
            span.end(&mut pass);
        } else {
            ctx.command_encoder().copy_texture_to_texture(target.main_texture().as_image_copy(), copy.texture.as_image_copy(), size.to_extents());
        }
    }
    let mut pass = ctx.begin_tracked_render_pass(RenderPassDescriptor {
        label: Some("sea and transparent"),
        color_attachments: &[Some(target.get_color_attachment())],
        depth_stencil_attachment: Some(depth.get_attachment(StoreOp::Store)),
        ..default()
    });
    if let Some(viewport) = Viewport::from_viewport_and_override(camera.viewport.as_ref(), resolution) {
        pass.set_camera_viewport(&viewport);
    }
    if let Some(water) = water {
        let span = diagnostics.pass_span(&mut pass, "main_transmissive_pass_3d");
        if let Err(e) = water.render(&mut pass, world, entity) {
            error!("Вода: {e:?}");
        }
        span.end(&mut pass);
    }
    if let Some(transparent) = transparent {
        let span = diagnostics.pass_span(&mut pass, "main_transparent_pass_3d");
        if let Err(e) = transparent.render(&mut pass, world, entity) {
            error!("Прозрачное: {e:?}");
        }
        span.end(&mut pass);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: UVec2 = UVec2::new(1920, 1080);
    const DOME: f32 = 1500.0;

    /// То же, что считает шейдер в точке экрана с такой глубиной.
    fn seen(look: &Look, ndc: Vec3) -> bool {
        let at = ndc.truncate();
        let far = ndc.z * ndc.z <= look.far.xyz().dot((at * at).extend(1.0));
        look.below.dot(Vec4::new(at.x, at.y, if far { 0.0 } else { ndc.z }, 1.0)) < 0.0
    }

    /// Камера над городом: смотрит вбок и немного вниз.
    fn camera(eye: Vec3) -> (Mat4, Mat4) {
        let view = Transform::from_translation(eye).looking_to(Vec3::new(0.7, -0.2, -0.6), Vec3::Y);
        (view.to_matrix(), bevy::math::proj::perspective_infinite_reverse(80f32.to_radians(), 16.0 / 9.0, 0.1))
    }

    fn project((world_from_view, clip_from_view): (Mat4, Mat4), p: Vec3) -> Vec3 {
        (clip_from_view * world_from_view.inverse()).project_point3(p)
    }

    #[test]
    fn sea_is_seen_only_through_points_below_the_waves() {
        let eye = Vec3::new(40.0, 2.0, -15.0);
        let view = camera(eye);
        let top = -25.4;
        let look = look(view.0, view.1, SIZE, top, DOME).unwrap();
        for (x, z) in [(60.0, -30.0), (150.0, -90.0), (500.0, -500.0), (900.0, -700.0)] {
            // Дно, берег под водой, гребень волны — видно; мостовая, крыша, берег над водой — нет.
            for (y, want) in [(-40.0, true), (top - 0.1, true), (top + 0.1, false), (0.0, false), (9.0, false)] {
                assert_eq!(seen(&look, project(view, Vec3::new(x, y, z))), want, "точка {x} {y} {z}");
            }
        }
    }

    #[test]
    fn far_away_any_ray_going_down_reaches_the_sea() {
        let eye = Vec3::new(40.0, 2.0, -15.0);
        let view = camera(eye);
        let look = look(view.0, view.1, SIZE, -25.4, DOME).unwrap();
        for (x, z) in [(0.7, -0.6), (0.95, -0.1), (0.35, -0.9)] {
            let ray = |y: f32| Vec3::new(x, y, z).normalize();
            for (d, y, want) in [
                // Перед куполом глубина настоящая: склон на полкилометра дальше, но выше волн.
                (DOME * 0.99, -0.01, false),
                // За куполом — нет, и луч вниз где-то там уходит в море; вверх — в небо.
                (DOME * 1.001, -0.01, true),
                (DOME * 1.004, -0.01, true),
                (DOME * 1.001, 0.01, false),
            ] {
                assert_eq!(seen(&look, project(view, eye + ray(y) * d)), want, "луч {x} {y} {z} на {d} м");
            }
            // Пустое небо: глубина ноль.
            for (y, want) in [(-0.01, true), (0.01, false)] {
                assert_eq!(seen(&look, project(view, eye + ray(y) * 100.0).with_z(0.0)), want);
            }
        }
    }

    #[test]
    fn near_the_water_the_sea_counts_as_seen() {
        let (world_from_view, clip_from_view) = camera(Vec3::new(300.0, -25.2, 450.0));
        assert_eq!(look(world_from_view, clip_from_view, SIZE, -25.4, DOME), None);
    }

    #[test]
    fn waves_stay_below_the_highest_wave() {
        for amp in [0.5, 1.0, 1.9] {
            let top = highest_wave(amp);
            let highest = (0..4000).map(|i| crate::water::wave_height(i as f32 * 1.37, i as f32 * -2.11, i as f32 * 0.173, amp)).fold(0.0, f32::max);
            assert!(highest < top && highest > top * 0.5, "{highest} из {top}");
        }
    }
}

//! Отсев закрытых мешей (occlusion culling): без лишней пирамиды глубины.
//!
//! Bevy отсеивает закрытое в два прохода. Ранний проход рисует то, что не закрыто по глубине
//! прошлого кадра; по его глубине строится пирамида (мипы с самой дальней глубиной), и поздний
//! проход дорисовывает то, что по ней оказалось видно. А потом пирамида строится второй раз — по
//! окончательной глубине, для следующего кадра: у камеры и у каждой карты теней солнца. На RX 580
//! это около 1 мс кадра.
//!
//! Без второго построения следующий кадр берёт первую пирамиду — глубину раннего прохода. В ней
//! нет только того, что дорисовал поздний проход (обычно это несколько мешей, вышедших из-за
//! угла), то есть местами она дальше настоящей: отсев выходит чуть слабее, но видимое не
//! пропадает никогда. Картинка та же.
//!
//! `MRPG_LATE_PYRAMID=1` — строить, как у Bevy (для замеров «до/после»).
//!
//! Ещё Bevy после каждого из двух проходов копирует глубину кадра (её читают вода и затенение углов)
//! и закрашивает движение неба. Первый раз — зря: поздний проход делает то же самое заново. Ранний
//! здесь обходится без этого ([`first_prepass`]).

use bevy::camera::{MainPassResolutionOverride, Viewport};
use bevy::core_pipeline::mip_generation::experimental::depth::{early_downsample_depth, late_downsample_depth};
use bevy::core_pipeline::prepass::node::early_prepass;
use bevy::core_pipeline::prepass::{AlphaMask3dPrepass, Opaque3dPrepass, ViewPrepassTextures};
use bevy::core_pipeline::{Core3d, Core3dSystems};
use bevy::ecs::schedule::ScheduleCleanupPolicy;
use bevy::pbr::prepare_early_draws;
use bevy::prelude::*;
use bevy::render::RenderApp;
use bevy::render::camera::ExtractedCamera;
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::occlusion_culling::OcclusionCulling;
use bevy::render::render_phase::ViewBinnedRenderPhases;
use bevy::render::render_resource::{RenderPassDescriptor, StoreOp};
use bevy::render::renderer::{CurrentView, RenderContext, ViewQuery, passes_overlap};
use bevy::render::view::{ExtractedView, NoIndirectDrawing, ViewDepthStencilTexture};

pub struct DepthPyramidPlugin;

impl Plugin for DepthPyramidPlugin {
    fn build(&self, _app: &mut App) {}

    // В `finish`: системы Bevy к этому времени точно добавлены.
    fn finish(&self, app: &mut App) {
        if passes_overlap()
            && let Some(render) = app.get_sub_app_mut(RenderApp)
        {
            match render.remove_systems_in_set(Core3d, early_prepass, ScheduleCleanupPolicy::RemoveSystemsOnly) {
                Ok(n) if n > 0 => {
                    render.add_systems(
                        Core3d,
                        (early_prepass.run_if(not(late_follows)), first_prepass.run_if(late_follows))
                            .after(prepare_early_draws)
                            .before(early_downsample_depth)
                            .in_set(Core3dSystems::Prepass),
                    );
                }
                other => warn!("Глубина кадра: ранний проход Bevy не заменить ({other:?}), остаётся он"),
            }
        }
        if std::env::var("MRPG_LATE_PYRAMID").is_ok_and(|v| v.trim() == "1") {
            info!("Пирамида глубины: дважды за кадр, как у Bevy (MRPG_LATE_PYRAMID=1)");
            return;
        }
        let Some(render) = app.get_sub_app_mut(RenderApp) else { return };
        match render.remove_systems_in_set(Core3d, late_downsample_depth, ScheduleCleanupPolicy::RemoveSystemsOnly) {
            Ok(n) if n > 0 => info!("Пирамида глубины: один раз за кадр"),
            other => warn!("Пирамида глубины: позднее построение Bevy не убрать ({other:?})"),
        }
    }
}

/// За ранним проходом глубины этой камеры пойдёт поздний.
fn late_follows(view: Res<CurrentView>, views: Query<(), (With<OcclusionCulling>, Without<NoIndirectDrawing>)>) -> bool {
    views.contains(view.entity())
}

/// Ранний проход глубины: те же меши, что у Bevy, без копии глубины и движения неба.
pub fn first_prepass(
    world: &World,
    view: ViewQuery<(&ExtractedCamera, &ExtractedView, &ViewDepthStencilTexture, &ViewPrepassTextures, Option<&MainPassResolutionOverride>)>,
    opaque: Res<ViewBinnedRenderPhases<Opaque3dPrepass>>,
    alpha_mask: Res<ViewBinnedRenderPhases<AlphaMask3dPrepass>>,
    mut ctx: RenderContext,
) {
    let entity = view.entity();
    let (camera, view, depth, textures, resolution) = view.into_inner();
    let (Some(opaque), Some(alpha_mask)) = (opaque.get(&view.retained_view_entity), alpha_mask.get(&view.retained_view_entity)) else { return };
    let recorder = ctx.diagnostic_recorder();
    let diagnostics = recorder.as_deref();
    let mut colors = vec![textures.normal.as_ref().map(|t| t.get_attachment()), textures.motion_vectors.as_ref().map(|t| t.get_attachment()), None, None];
    if colors.iter().all(Option::is_none) {
        colors.clear();
    }
    let mut pass = ctx.begin_tracked_render_pass(RenderPassDescriptor {
        label: Some("early prepass"),
        color_attachments: &colors,
        depth_stencil_attachment: Some(depth.get_attachment(StoreOp::Store)),
        ..default()
    });
    let span = diagnostics.pass_span(&mut pass, "early prepass");
    if let Some(viewport) = Viewport::from_viewport_and_override(camera.viewport.as_ref(), resolution) {
        pass.set_camera_viewport(&viewport);
    }
    if let Err(e) = opaque.render(&mut pass, world, entity).and(alpha_mask.render(&mut pass, world, entity)) {
        error!("Глубина кадра, ранний проход: {e:?}");
    }
    span.end(&mut pass);
}

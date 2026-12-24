//! Видимость мешей для камер и для теней точечных светов (факелы, огонь кузни): то же, что
//! системы Bevy `check_visibility_cpu_culling` и `check_point_light_mesh_visibility`, и с тем же
//! результатом, только дешевле для процессора.
//!
//! 1. Bevy проходит все сущности сцены (их больше 100 тыс.) отдельно для каждой включённой
//!    камеры: 3D-камеры, полос облаков, панорамы гор, интерфейса. Здесь проход один: сущность
//!    читается из памяти один раз и сразу проверяется для всех камер.
//! 2. Дальность видимости (ступени LOD) Bevy сначала раскладывает по таблице
//!    `VisibleEntityRanges`: отдельный проход по всем мешам со ступенями для каждой камеры и
//!    заполнение таблицы на десятки тысяч строк в одном потоке. Потом каждый меш ищется в ней для
//!    каждой камеры и каждого света. Здесь дальность считается на месте той же формулой
//!    ([`in_range`]), так что таблица и её проход не нужны (тени солнца тоже считают её на месте).
//!
//! 3. Факел с тенью рисует их шестью видами, по одному на грань куба. Когда он гаснет или уходит из
//!    виду, Bevy убирает из рендера сам свет, а виды оставляет: каждый кадр они проходят всю цепочку
//!    отсева впустую и копятся, пока игрок ходит. Здесь они удаляются ([`drop_stale_lamps`]).
//! 4. Меш с `NoFrustumCulling` Bevy рисует в каждую грань каждого факела и в каждый каскад солнца.
//!    У участков дальней земли этот признак нужен только камере (`far_terrain.rs`), и свет
//!    проверяет их рамку, как у всех: иначе в грань факела под крышей шли горы целиком.
//!
//! 5. Небо — сфера вокруг камеры чуть ближе дальности прорисовки, и всё, что целиком за ней, не
//!    видно ни точкой. Дальней плоскостью кадра Bevy не отсекает, и земля всей карты, сёла и леса
//!    за сферой каждый кадр шли в списки камеры. Здесь они отпадают ([`Dome`]). Дальняя земля и
//!    море рисуются перед сферой, сколько бы до них ни было, — у них `NoFrustumCulling`.
//!
//! 6. Расписание кадра (`Core3d`) Bevy проходит заново для каждого вида: для камеры и для каждой из
//!    шести граней каждого факела. Почти все его системы там пустые или только записывают команды
//!    одну за другой, а раздача каждой по потокам стоила больше их самих. Здесь оно идёт в одном
//!    потоке; дорогая часть (перевод команд для видеокарты) всё так же идёт в пуле.
//!
//! 7. Каждая система рендера писала команды в свой список, и таких выходило больше пятидесяти за
//!    кадр. К каждому wgpu ведёт учёт всех буферов и текстур, которые в нём встретились, а с общим
//!    набором текстур материалов это все текстуры сцены. Здесь списков четыре, поровну по работе
//!    ([`open_encoder`]); команды и их порядок те же. `MRPG_ENCODERS=bevy` — как у Bevy.
//!
//! `MRPG_VIEWS=bevy` — системы Bevy как есть (для замеров «до/после»).
//! `MRPG_VIEWS_CHECK=1` — таблица Bevy остаётся, и каждая проверка дальности здесь и в тенях
//! солнца сверяется с ней; расхождения (их быть не должно) — в журнал.

use crate::far_terrain::FarChunk;
use crate::person_shadow::ShadowStep;
use crate::shadow_reach::{self, lamp_views};
use bevy::camera::primitives::{Aabb, CUBE_MAP_FACES, CubemapFrusta, Frustum, Sphere};
use bevy::camera::visibility::{
    CubemapVisibleEntities, NoCpuCulling, NoFrustumCulling, RenderLayers, SetViewVisibility, VisibilityClass, VisibilityRange, VisibilitySystems, VisibleEntities,
    VisibleEntityRanges, VisibleMeshEntities,
};
use bevy::camera::{RenderTarget, ShadowLodOrigin};
use bevy::core_pipeline::schedule::{RootNonCameraView, camera_driver};
use bevy::core_pipeline::{Core2d, Core3d};
use bevy::ecs::schedule::{ScheduleCleanupPolicy, ScheduleLabel, SingleThreadedExecutor};
use bevy::light::cluster::ClusterVisibilityClass;
use bevy::light::{NotShadowCaster, SimulationLightSystems};
use bevy::math::Vec3A;
use bevy::pbr::{ExtractedPointLight, PointAndSpotLightViewEntities};
use bevy::platform::collections::HashSet;
use bevy::prelude::*;
use bevy::render::camera::ExtractedCamera;
use bevy::render::renderer::{PendingCommandBuffers, RenderGraph, RenderGraphSystems, share_encoder, stop_sharing_encoder};
use bevy::render::{Render, RenderApp, RenderSystems};
use bevy::transform::TransformSystems;
use bevy::utils::{Parallel, TypeIdHashMap};
use std::any::TypeId;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

pub struct FastViewsPlugin;

/// Сверять дальность с таблицей Bevy (`MRPG_VIEWS_CHECK=1`).
#[derive(Resource, Clone, Copy)]
pub struct RangeCheck;

impl Plugin for FastViewsPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, mark_shadow_origin);
    }

    // В `finish`: системы Bevy к этому времени точно добавлены.
    fn finish(&self, app: &mut App) {
        let env = |k: &str, v: &str| std::env::var(k).is_ok_and(|x| x.trim() == v);
        if env("MRPG_VIEWS", "bevy") {
            info!("Видимость: проверки Bevy для камер и точечных светов (MRPG_VIEWS=bevy)");
            return;
        }
        let check = env("MRPG_VIEWS_CHECK", "1");
        if check {
            app.insert_resource(RangeCheck);
        }
        let replaced = |name: &str, n: Result<usize, _>| match n {
            Ok(n) if n > 0 => true,
            other => {
                warn!("Видимость: систему Bevy {name} не заменить ({other:?}), остаётся она");
                false
            }
        };
        let n = app.remove_systems_in_set(PostUpdate, bevy::camera::visibility::check_visibility_cpu_culling, ScheduleCleanupPolicy::RemoveSystemsOnly);
        let views = replaced("check_visibility_cpu_culling", n);
        if views {
            let system = check_views.in_set(VisibilitySystems::CheckVisibility);
            if check {
                app.add_systems(PostUpdate, system.after(bevy::camera::visibility::check_visibility_ranges));
            } else {
                app.add_systems(PostUpdate, system);
            }
        }
        let n = app.remove_systems_in_set(PostUpdate, bevy::light::check_point_light_mesh_visibility, ScheduleCleanupPolicy::RemoveSystemsOnly);
        let lights = replaced("check_point_light_mesh_visibility", n);
        if lights {
            // Порядок — как у системы Bevy.
            app.add_systems(
                PostUpdate,
                check_point_lights
                    .in_set(SimulationLightSystems::CheckLightVisibility)
                    .after(VisibilitySystems::CalculateBounds)
                    .after(TransformSystems::Propagate)
                    .after(SimulationLightSystems::UpdateLightFrusta)
                    .after(VisibilitySystems::CheckVisibility)
                    .before(VisibilitySystems::MarkNewlyHiddenEntitiesInvisible),
            );
        }
        // Таблица дальности больше никому не нужна, если и тени солнца считают дальность на месте
        // (`MRPG_CASCADES=bevy` — проверка Bevy, она читает таблицу).
        let table = check || !views || !lights || env("MRPG_CASCADES", "bevy");
        if !table {
            let n = app.remove_systems_in_set(PostUpdate, bevy::camera::visibility::check_visibility_ranges, ScheduleCleanupPolicy::RemoveSystemsOnly);
            replaced("check_visibility_ranges", n);
        }
        if let Some(render) = app.get_sub_app_mut(RenderApp) {
            for label in [Core3d.intern(), Core2d.intern()] {
                render.edit_schedule(label, |schedule| {
                    schedule.set_executor(SingleThreadedExecutor::new());
                });
            }
            render.add_systems(Render, drop_stale_lamps.after(RenderSystems::ExtractCommands).before(RenderSystems::CreateViews));
            if !env("MRPG_ENCODERS", "bevy") {
                render.init_resource::<RecordingTime>();
                render.add_systems(RenderGraph, (open_encoder.before(camera_driver), close_encoder.after(camera_driver)).in_set(RenderGraphSystems::Render));
            }
        }
        info!(
            "Видимость: камеры {}, точечные светы {}, таблица дальности Bevy {}",
            if views { "за один проход" } else { "как у Bevy" },
            if lights { "с дальностью на месте" } else { "как у Bevy" },
            if check { "сверяется" } else if table { "оставлена" } else { "не нужна" }
        );
    }
}

/// До какого расстояния люди и мелочь бросают тень, Bevy считает от камеры с отметкой
/// `ShadowLodOrigin`, а без неё — от любой камеры окна, пусть и выключенной. В обходе для снимков это
/// камера игрока, который стоит где-то в другом месте, а когда сцена рисуется в картинку другого
/// размера — камера интерфейса, она в начале координат: люди рядом с камерой оставались без теней.
/// Отмечаем ту камеру, которая рисует мир.
fn mark_shadow_origin(mut commands: Commands, cams: Query<(Entity, &Camera, Has<ShadowLodOrigin>), With<Camera3d>>) {
    for (camera, settings, marked) in &cams {
        match (settings.is_active, marked) {
            (true, false) => drop(commands.entity(camera).insert(ShadowLodOrigin)),
            (false, true) => drop(commands.entity(camera).remove::<ShadowLodOrigin>()),
            _ => {}
        }
    }
}

/// Сколько системы рендера писали команды в прошлом кадре: по этому времени команды делятся на
/// равные куски, чтобы потоки готовили их для видеокарты вместе.
#[derive(Resource, Default)]
struct RecordingTime(Duration);

/// На время прохода камер системы рендера пишут команды в несколько общих списков (`share_encoder`
/// в копии `bevy_render`). Годится, только если все расписания камер и светов идут в этом потоке.
fn open_encoder(world: &mut World, cameras: &mut QueryState<&ExtractedCamera>, lights: &mut QueryState<&RootNonCameraView>) {
    let one_thread = [Core3d.intern(), Core2d.intern()];
    if cameras.iter(world).all(|camera| one_thread.contains(&camera.schedule)) && lights.iter(world).all(|view| one_thread.contains(&view.0)) {
        share_encoder(world.resource::<RecordingTime>().0);
    }
}

/// `&mut World` не для доступа: такие системы идут в потоке самого расписания, там же, где камеры.
fn close_encoder(world: &mut World) {
    let spent = stop_sharing_encoder(&mut world.resource_mut::<PendingCommandBuffers>());
    world.resource_mut::<RecordingTime>().0 = spent;
}

/// Виды граней у светов, которых в рендере больше нет. С удалением компонента Bevy удаляет и сами
/// виды, а когда свет снова виден, заводит новые.
fn drop_stale_lamps(stale: Query<(Entity, &PointAndSpotLightViewEntities), Without<ExtractedPointLight>>, mut commands: Commands) {
    for (light, views) in &stale {
        if !views.is_empty() {
            commands.entity(light).remove::<PointAndSpotLightViewEntities>();
        }
    }
}

/// Видна ли ступень LOD с точки `view`: ровно как `check_visibility_ranges` у Bevy — расстояние
/// до центра рамки меша (`use_aabb`) или до его начала координат.
#[inline]
pub fn in_range(range: &VisibilityRange, aabb: Option<&Aabb>, transform: &GlobalTransform, view: Vec3A) -> bool {
    let model = match (range.use_aabb, aabb) {
        (true, Some(aabb)) => transform.affine().transform_point3a(aabb.center),
        _ => transform.translation_vec3a(),
    };
    range.is_visible_at_all((view - model).length())
}

/// Включённая камера на этот кадр.
struct View {
    entity: Entity,
    frustum: Frustum,
    mask: RenderLayers,
    no_cpu_culling: bool,
    /// Откуда меряется дальность LOD (у Bevy камера без положения в таблицу не попадает, и меши
    /// со ступенями для неё не видны).
    at: Option<Vec3A>,
    /// Сфера неба вокруг камеры.
    dome: Option<Dome>,
}

/// Сфера неба: она непрозрачна и пишет глубину, так что изнутри за ней ничего не видно.
#[derive(Clone, Copy)]
struct Dome {
    center: Vec3A,
    radius: f32,
}

impl Dome {
    /// Сфера, внутри которой глаз `eye` (с запасом на грани сетки: они ближе её радиуса).
    fn around(self, eye: Vec3A) -> bool {
        self.center.distance(eye) < self.radius * 0.95
    }

    /// Шар целиком снаружи.
    fn hides(&self, s: &Sphere) -> bool {
        self.center.distance_squared(s.center) > (self.radius + s.radius).powi(2)
    }
}

/// Расхождения дальности с таблицей Bevy за кадр (только при `MRPG_VIEWS_CHECK=1`).
fn report(what: &str, wrong: usize) {
    if wrong > 0 {
        warn!("Видимость ({what}): дальность LOD на месте разошлась с таблицей Bevy у {wrong} мешей");
    }
}

#[allow(clippy::type_complexity)]
fn check_views(
    mut thread_queues: Local<Parallel<Vec<TypeIdHashMap<Vec<Entity>>>>>,
    mut active: Local<Vec<View>>,
    mut view_query: Query<(Entity, &mut VisibleEntities, &Frustum, Option<&RenderLayers>, &Camera, Has<NoCpuCulling>, Option<&GlobalTransform>)>,
    mut visible_aabb_query: Query<
        (
            Entity,
            &InheritedVisibility,
            &mut ViewVisibility,
            Option<&VisibilityClass>,
            Option<&RenderLayers>,
            Option<&Aabb>,
            Option<&Sphere>,
            &GlobalTransform,
            Has<NoFrustumCulling>,
            Option<&VisibilityRange>,
        ),
        // Фигуры, что отбрасывают тени людей (`person_shadow`), камере не видны.
        (Without<NoCpuCulling>, Without<ShadowStep>),
    >,
    domes: Query<(&GlobalTransform, &InheritedVisibility, Option<&RenderLayers>), With<crate::graphics::SkyDome>>,
    check: Option<Res<RangeCheck>>,
    table: Option<Res<VisibleEntityRanges>>,
) {
    active.clear();
    for (entity, _, frustum, mask, camera, no_cpu_culling, transform) in &view_query {
        if camera.is_active {
            let mask = mask.cloned().unwrap_or_default();
            let at = transform.map(GlobalTransform::translation_vec3a);
            let dome = domes
                .iter()
                .filter(|(_, shown, layers)| shown.get() && mask.intersects(layers.unwrap_or_default()))
                .map(|(t, ..)| Dome { center: t.translation_vec3a(), radius: crate::graphics::SKY_RADIUS * t.scale().max_element() })
                .find(|d| at.is_some_and(|eye| d.around(eye)));
            active.push(View { entity, frustum: *frustum, mask, no_cpu_culling, at, dome });
        }
    }
    if active.is_empty() {
        return;
    }
    let table = table.as_deref().filter(|_| check.is_some());
    let wrong = AtomicUsize::new(0);
    let views = &active[..];
    visible_aabb_query.par_iter_mut().for_each_init(
        || {
            let mut queues = thread_queues.borrow_local_mut();
            if queues.len() < views.len() {
                queues.resize_with(views.len(), Default::default);
            }
            queues
        },
        |queues, (entity, inherited, mut view_visibility, class, mask, aabb, sphere, transform, no_frustum_culling, range)| {
            // Скрытые — пропускаем: `ViewVisibility` уже сброшена в `reset_view_visibility`.
            if !inherited.get() {
                return;
            }
            let entity_mask = mask.unwrap_or_default();
            // Рамка в мире — одна на все камеры, считается при первой нужде.
            let mut world: Option<(bevy::math::Affine3A, Sphere)> = None;
            let mut visible = false;
            for (view, queue) in views.iter().zip(queues.iter_mut()) {
                if !view.mask.intersects(entity_mask) {
                    continue;
                }
                if let Some(range) = range {
                    let ok = view.at.is_some_and(|at| in_range(range, aabb, transform, at));
                    if let Some(table) = table
                        && ok != table.entity_is_in_range_of_view(entity, view.entity)
                    {
                        wrong.fetch_add(1, Ordering::Relaxed);
                    }
                    if !ok {
                        continue;
                    }
                }
                // Рамка или шар — отсечение по пирамиде камеры, как у Bevy: сначала дешёвый шар,
                // потом коробка.
                if !no_frustum_culling && !view.no_cpu_culling {
                    if let Some(model_aabb) = aabb {
                        let (world_from_local, model_sphere) = world.get_or_insert_with(|| {
                            let world_from_local = transform.affine();
                            let model_sphere = Sphere { center: world_from_local.transform_point3a(model_aabb.center), radius: transform.radius_vec3a(model_aabb.half_extents) };
                            (world_from_local, model_sphere)
                        });
                        if view.dome.is_some_and(|d| d.hides(model_sphere))
                            || !view.frustum.intersects_sphere(model_sphere, false)
                            || !view.frustum.intersects_obb(model_aabb, world_from_local, true, false)
                        {
                            continue;
                        }
                    } else if let Some(model_sphere) = sphere
                        && (view.dome.is_some_and(|d| d.hides(model_sphere)) || !view.frustum.intersects_sphere(model_sphere, false))
                    {
                        continue;
                    }
                }
                visible = true;
                // Класс может отсутствовать (рамки-гизмо без отрисовки) — тогда только видимость.
                if let Some(class) = class {
                    for id in class.iter() {
                        queue.entry(*id).or_default().push(entity);
                    }
                }
            }
            if visible {
                view_visibility.set_visible();
            }
        },
    );
    for (index, view) in active.iter().enumerate() {
        let Ok((_, mut visible_entities, ..)) = view_query.get_mut(view.entity) else { continue };
        visible_entities.clear_all();
        for queues in thread_queues.iter_mut() {
            let Some(classes) = queues.get_mut(index) else { continue };
            for (class, entities) in classes.iter_mut() {
                visible_entities.get_mut(*class).append(entities);
            }
        }
        // Списки должны быть отсортированы: по ним рендер находит появившиеся и пропавшие.
        for list in visible_entities.entities.values_mut() {
            list.sort_unstable();
        }
    }
    report("камеры", wrong.into_inner());
}

/// Тени точечных и прожекторных светов: как `check_point_light_mesh_visibility` у Bevy, только
/// дальность LOD — на месте, от той же точки (`get_shadow_lod_origin`), а в грани куба идут только
/// меши, чья тень доходит до кадра (`shadow_reach`): за спиной у камеры огонь тени не рисует.
#[allow(clippy::type_complexity)]
fn check_point_lights(
    visible_point_lights: Query<&VisibleEntities>,
    mut point_lights: Query<(&PointLight, &GlobalTransform, &CubemapFrusta, &mut CubemapVisibleEntities, Option<&RenderLayers>)>,
    mut spot_lights: Query<(&SpotLight, &GlobalTransform, &Frustum, &mut VisibleMeshEntities, Option<&RenderLayers>)>,
    mut casters: Query<
        (Entity, &InheritedVisibility, &mut ViewVisibility, Option<&RenderLayers>, Option<&Aabb>, Option<&GlobalTransform>, Option<&VisibilityRange>, Has<NoFrustumCulling>, Has<FarChunk>, Option<&ShadowStep>),
        (Without<NotShadowCaster>, Without<DirectionalLight>, Without<NoCpuCulling>, With<Mesh3d>),
    >,
    mut camera_query: Query<(Entity, &RenderTarget), With<Camera>>,
    mut origin_query: Query<Entity, With<ShadowLodOrigin>>,
    mut light_query: Query<Entity, Or<(With<PointLight>, With<SpotLight>)>>,
    positions: Query<&GlobalTransform>,
    views: Query<(&Camera, &Frustum, &GlobalTransform, Option<&RenderLayers>), With<Camera3d>>,
    check: Option<Res<RangeCheck>>,
    table: Option<Res<VisibleEntityRanges>>,
    mut cube_queue: Local<Parallel<[Vec<Entity>; 6]>>,
    mut spot_queue: Local<Parallel<Vec<Entity>>>,
    mut checked: Local<HashSet<Entity>>,
) {
    checked.clear();
    let origin = bevy::light::get_shadow_lod_origin(camera_query.transmute_lens_filtered(), origin_query.transmute_lens_filtered(), light_query.transmute_lens_filtered());
    // У Bevy меш со ступенями виден свету, только если точка отсчёта LOD есть и он в её дальности.
    let at = origin.and_then(|o| positions.get(o).ok()).map(GlobalTransform::translation_vec3a);
    let table = table.as_deref().filter(|_| check.is_some());
    let wrong = AtomicUsize::new(0);
    let ranged_ok = |entity: Entity, range: &VisibilityRange, aabb: Option<&Aabb>, transform: Option<&GlobalTransform>| -> bool {
        let ok = match (at, transform) {
            (Some(at), Some(transform)) => in_range(range, aabb, transform, at),
            _ => false,
        };
        if let (Some(table), Some(o)) = (table, origin)
            && ok != table.entity_is_in_range_of_view(entity, o)
        {
            wrong.fetch_add(1, Ordering::Relaxed);
        }
        ok
    };
    for visible_lights in &visible_point_lights {
        for &light_entity in visible_lights.get(TypeId::of::<ClusterVisibilityClass>()) {
            if !checked.insert(light_entity) {
                continue;
            }
            if let Ok((light, transform, cubemap_frusta, mut cubemap_visible, light_mask)) = point_lights.get_mut(light_entity) {
                // Без теней — и списков нет.
                if !light.shadow_maps_enabled {
                    continue;
                }
                let view_mask = light_mask.unwrap_or_default();
                let light_sphere = Sphere { center: Vec3A::from(transform.translation()), radius: light.range };
                let reach = shadow_reach::enabled().then(|| lamp_views(views.iter(), view_mask, light_sphere.center, light.range));
                // Грани, под которыми в кадре ничего не видно, пустые.
                let faces: [bool; 6] =
                    std::array::from_fn(|i| reach.as_ref().is_none_or(|views| views.iter().any(|v| !v.face_misses(Vec3A::from(CUBE_MAP_FACES[i].target)))));
                casters.par_iter_mut().for_each_init(
                    || cube_queue.borrow_local_mut(),
                    |queues, (entity, inherited, mut view_visibility, mask, aabb, transform, range, no_frustum_culling, far, step)| {
                        // Краем кадра дальняя земля не режется только для камеры (`FarChunk`).
                        let no_frustum_culling = no_frustum_culling && !far;
                        if !inherited.get() || !view_mask.intersects(mask.unwrap_or_default()) {
                            return;
                        }
                        // Огонь близко: из ступеней фигуры человека ему нужна самая точная.
                        if step.is_some_and(|s| s.0 != 0) {
                            return;
                        }
                        if let Some(range) = range
                            && !ranged_ok(entity, range, aabb, transform)
                        {
                            return;
                        }
                        if let (Some(aabb), Some(transform)) = (aabb, transform) {
                            let model_to_world = transform.affine();
                            // Шар света — дешёвая проверка до шести граней куба.
                            if !no_frustum_culling && !light_sphere.intersects_obb(aabb, &model_to_world) {
                                return;
                            }
                            if let Some(views) = &reach
                                && !no_frustum_culling
                                && views.iter().all(|v| v.misses(aabb, &model_to_world))
                            {
                                return;
                            }
                            for ((frustum, list), &seen) in cubemap_frusta.iter().zip(queues.iter_mut()).zip(&faces) {
                                if no_frustum_culling || (seen && frustum.intersects_obb(aabb, &model_to_world, true, true)) {
                                    view_visibility.set_visible();
                                    list.push(entity);
                                }
                            }
                        } else {
                            view_visibility.set_visible();
                            for list in queues.iter_mut() {
                                list.push(entity);
                            }
                        }
                    },
                );
                for (face, dest) in cubemap_visible.iter_mut().enumerate() {
                    dest.entities.clear();
                    for queues in cube_queue.iter_mut() {
                        dest.entities.append(&mut queues[face]);
                    }
                    dest.shrink();
                    dest.entities.sort_unstable();
                }
            }
            if let Ok((light, transform, frustum, mut visible, light_mask)) = spot_lights.get_mut(light_entity) {
                if !light.shadow_maps_enabled {
                    continue;
                }
                let view_mask = light_mask.unwrap_or_default();
                let light_sphere = Sphere { center: Vec3A::from(transform.translation()), radius: light.range };
                casters.par_iter_mut().for_each_init(
                    || spot_queue.borrow_local_mut(),
                    |queue, (entity, inherited, mut view_visibility, mask, aabb, transform, range, no_frustum_culling, far, step)| {
                        let no_frustum_culling = no_frustum_culling && !far;
                        if !inherited.get() || !view_mask.intersects(mask.unwrap_or_default()) {
                            return;
                        }
                        // Огонь близко: из ступеней фигуры человека ему нужна самая точная.
                        if step.is_some_and(|s| s.0 != 0) {
                            return;
                        }
                        if let Some(range) = range
                            && !ranged_ok(entity, range, aabb, transform)
                        {
                            return;
                        }
                        if let (Some(aabb), Some(transform)) = (aabb, transform) {
                            let model_to_world = transform.affine();
                            if !no_frustum_culling && !light_sphere.intersects_obb(aabb, &model_to_world) {
                                return;
                            }
                            if no_frustum_culling || frustum.intersects_obb(aabb, &model_to_world, true, true) {
                                view_visibility.set_visible();
                                queue.push(entity);
                            }
                        } else {
                            view_visibility.set_visible();
                            queue.push(entity);
                        }
                    },
                );
                visible.entities.clear();
                for queue in spot_queue.iter_mut() {
                    visible.entities.append(queue);
                }
                visible.shrink();
                visible.entities.sort_unstable();
            }
        }
    }
    report("точечные светы", wrong.into_inner());
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Дальность теней считается от камеры, которая рисует мир, а не от выключенной.
    #[test]
    fn shadow_range_starts_at_drawing_camera() {
        let mut app = App::new();
        app.add_systems(Update, mark_shadow_origin);
        let mut camera = |is_active| app.world_mut().spawn((Camera3d::default(), Camera { is_active, ..default() })).id();
        let (first, second, muted) = (camera(true), camera(false), camera(false));
        app.update();
        let marked = |app: &App| [first, second, muted].map(|c| app.world().entity(c).contains::<ShadowLodOrigin>());
        assert_eq!(marked(&app), [true, false, false]);
        for (c, on) in [(first, false), (second, true)] {
            app.world_mut().get_mut::<Camera>(c).unwrap().is_active = on;
        }
        app.update();
        assert_eq!(marked(&app), [false, true, false]);
    }
}

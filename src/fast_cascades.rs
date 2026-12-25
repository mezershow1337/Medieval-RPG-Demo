//! Тени солнца: какие меши попадают в каскады теней. Делает то же, что
//! `bevy::light::check_dir_light_mesh_visibility`, и с тем же результатом, только быстрее.
//!
//! Bevy проверяет каждый меш по каждому каскаду (на высоких их 4) — десятки тысяч мешей за
//! кадр, на ПК (4 ядра) это 5–8 мс процессора. Каскады одного солнца — коробки с одними и
//! теми же направлениями граней (бока, верх, низ, дальняя грань), поэтому сначала меш
//! проверяется по общей коробке всех каскадов: снаружи неё — значит, снаружи каждого каскада,
//! и четыре проверки не нужны. Внутри — ровно та же проверка Bevy по каждому каскаду, так что
//! списки теней те же, что были. А каскады 2D-камер (облака, панорама гор, интерфейс) Bevy
//! строит, но теней для них не рисует — их не проверяем вовсе.
//!
//! Потом — ещё проверка, которой у Bevy нет: дойдёт ли тень меша до своего куска кадра
//! (`shadow_reach`). Коробка каскада намного больше куска кадра внутри неё, и большая часть мешей
//! в ней — сбоку и за спиной; их тени в кадр не попадают, и рисовать их незачем.
//!
//! Дальность ступеней LOD считается на месте той же формулой, что у Bevy (`fast_views::in_range`),
//! без таблицы `VisibleEntityRanges`: так её проход можно не делать вовсе (см. `fast_views`).
//!
//! Утварь и мебель под крышами в карту теней не попадает: ближе к солнцу крыша. Кто закрыт целиком,
//! считает в фоне `level::cover`, и такие меши здесь пропускаются.
//!
//! У людей тень отбрасывает фигура из трёх ступеней (`person_shadow`): в каждый каскад идёт только
//! та, что подходит к его точке карты.
//!
//! `MRPG_CASCADES=bevy` — проверка Bevy как есть (для замеров «до/после»).
//! `MRPG_CASCADE_CHECK=1` — каждый отброшенный общей коробкой меш ещё и проверяется как у Bevy;
//! расхождения (их быть не должно) — в журнал, а меш тогда проверяется по каскадам как обычно.
//! `MRPG_CASCADE_STATS=1` — сколько мешей проверено и чем отброшено, в журнал.

use bevy::camera::primitives::{Aabb, CascadesFrusta, Frustum};
use bevy::camera::visibility::{
    CascadesVisibleEntities, NoCpuCulling, NoFrustumCulling, RenderLayers, SetViewVisibility, VisibilityRange, VisibilitySystems, VisibleEntityRanges,
    VisibleMeshEntities,
};
use bevy::ecs::schedule::ScheduleCleanupPolicy;
use bevy::light::{CascadeShadowConfig, Cascades, NotShadowCaster, SimulationLightSystems};
use bevy::math::{Affine3A, Vec3A, Vec4};
use bevy::prelude::*;
use bevy::transform::TransformSystems;
use bevy::utils::Parallel;
use crate::cascade_turns::Turns;
use crate::far_terrain::FarChunk;
use crate::fast_views::{in_range, RangeCheck};
use crate::level::cover::{InTown, SunCover};
use crate::level::shadow_tiles::{self, InShadowTile};
use crate::person_shadow::{ShadowStep, step_for};
use crate::shadow_reach::{self, SunReach};
use std::ops::DerefMut;
use std::sync::atomic::{AtomicUsize, Ordering};

pub struct FastCascadesPlugin;

impl Plugin for FastCascadesPlugin {
    fn build(&self, _app: &mut App) {}

    // В `finish`: система Bevy к этому времени точно добавлена.
    fn finish(&self, app: &mut App) {
        if std::env::var("MRPG_CASCADES").is_ok_and(|v| v.trim() == "bevy") {
            info!("Тени солнца: проверка каскадов Bevy (MRPG_CASCADES=bevy)");
            return;
        }
        match app.remove_systems_in_set(PostUpdate, bevy::light::check_dir_light_mesh_visibility, ScheduleCleanupPolicy::RemoveSystemsOnly) {
            Ok(n) if n > 0 => {
                // Порядок — как у системы Bevy.
                app.init_resource::<MarkVisible>().add_systems(
                    PostUpdate,
                    check_cascades
                        .in_set(SimulationLightSystems::CheckLightVisibility)
                        .after(VisibilitySystems::CalculateBounds)
                        .after(TransformSystems::Propagate)
                        .after(SimulationLightSystems::UpdateLightFrusta)
                        .after(VisibilitySystems::CheckVisibility)
                        .before(VisibilitySystems::MarkNewlyHiddenEntitiesInvisible),
                );
                info!("Тени солнца: быстрая проверка каскадов вместо проверки Bevy");
            }
            other => warn!("Тени солнца: проверку каскадов Bevy не заменить ({other:?}), остаётся она"),
        }
    }
}

/// Запрос, которым отмечается видимое для тени. Готовый: собрать его заново — перебрать все виды
/// сущностей мира, и Bevy делает это каждый кадр (до 5 % главного потока).
#[derive(Resource)]
struct MarkVisible(QueryState<&'static mut ViewVisibility>);

impl FromWorld for MarkVisible {
    fn from_world(world: &mut World) -> Self {
        MarkVisible(world.query())
    }
}

/// Грани каскада, которые Bevy проверяет у теней: бока, низ, верх и дальняя (ближнюю — нет:
/// тень может отбрасывать и то, что ближе к солнцу, чем каскад).
const PLANES: [usize; 5] = [0, 1, 2, 3, 5];

/// Общая коробка каскадов: у каждой грани направление одно на все каскады, а сдвиг — самый
/// широкий. `None` — направления разные (так не бывает у солнца, но тогда проверяем как Bevy).
fn outer_planes(cascades: &[Frustum]) -> Option<[Vec4; 5]> {
    let first = cascades.first()?;
    let mut out = [Vec4::ZERO; 5];
    for (k, &p) in PLANES.iter().enumerate() {
        let n0 = first.half_spaces[p].normal();
        let mut d = first.half_spaces[p].d();
        for f in &cascades[1..] {
            let h = &f.half_spaces[p];
            if (h.normal() - n0).abs().max_element() > 1e-5 {
                return None;
            }
            d = d.max(h.d());
        }
        // Запас 1 м: расхождение направлений до 1e-5 на координатах в километры — сантиметры.
        out[k] = n0.extend(d + 1.0);
    }
    Some(out)
}

/// Меш целиком за одной из граней общей коробки — та же проверка грани, что у Bevy
/// (`Frustum::intersects_obb`).
#[inline]
fn outside(planes: &[Vec4; 5], aabb: &Aabb, affine: &Affine3A) -> bool {
    let c = affine.transform_point3a(aabb.center).extend(1.0);
    planes.iter().any(|p| {
        let r = aabb.relative_radius(&Vec3A::from_vec4(*p), &affine.matrix3);
        p.dot(c) + r <= 0.0
    })
}

/// Куски кадра, на которые ложатся тени каждого каскада: точка кадра берёт каскад по глубине, а у
/// дальнего края своего каскада — ещё и следующий. `margin` — запас каскада, который прослужит два
/// кадра (`cascade_turns`).
fn cascade_reach(
    frustum: &Frustum,
    camera: &GlobalTransform,
    sun: &GlobalTransform,
    config: &CascadeShadowConfig,
    cascades: &[bevy::light::cascade::Cascade],
    margin: impl Fn(usize) -> f32,
) -> Vec<SunReach> {
    let to = Vec3A::from(*sun.forward());
    let mut near = 0.0;
    config
        .bounds
        .iter()
        .zip(cascades)
        .enumerate()
        .map(|(i, (&far, cascade))| {
            // Карта читается рядом с точкой: сдвиг по нормали и размытие края — несколько точек карты.
            let reach = SunReach::new(frustum, camera, (near, far), to, 0.3 + 8.0 * cascade.texel_size + margin(i));
            near = far * (1.0 - config.overlap_proportion);
            reach
        })
        .collect()
}

#[allow(clippy::type_complexity)]
fn check_cascades(
    mut commands: Commands,
    mut lights: Query<
        (Entity, &DirectionalLight, &CascadesFrusta, &mut CascadesVisibleEntities, Option<&RenderLayers>, &ViewVisibility, &GlobalTransform, &CascadeShadowConfig, &Cascades),
        Without<SpotLight>,
    >,
    turns: Res<Turns>,
    casters: Query<
        (Entity, &InheritedVisibility, Option<&RenderLayers>, Option<&Aabb>, Option<&GlobalTransform>, Option<&VisibilityRange>, Has<NoFrustumCulling>, Has<FarChunk>, Option<&ShadowStep>, Has<InShadowTile>, Option<&InTown>),
        (Without<NotShadowCaster>, Without<DirectionalLight>, Without<NoCpuCulling>, With<Mesh3d>),
    >,
    cover: Option<Res<SunCover>>,
    check: Option<Res<RangeCheck>>,
    table: Option<Res<VisibleEntityRanges>>,
    cams3d: Query<(&GlobalTransform, &Frustum), With<Camera3d>>,
    mut defer_queue: Local<Parallel<Vec<Entity>>>,
    mut view_queue: Local<Parallel<Vec<Vec<Entity>>>>,
    mut flags: Local<Option<(bool, bool)>>,
    mut frame: Local<(u64, [usize; 5])>,
) {
    // `MRPG_CASCADE_STATS=1`: раз в 300 кадров — сколько мешей проверено, отброшено общей
    // коробкой, дальностью, и сколько попало хоть в один каскад.
    let (verify, stats) = *flags.get_or_insert_with(|| {
        let on = |k: &str| std::env::var(k).is_ok_and(|v| v.trim() == "1");
        (on("MRPG_CASCADE_CHECK"), on("MRPG_CASCADE_STATS"))
    });
    let counts: [AtomicUsize; 5] = Default::default();
    // `MRPG_VIEWS_CHECK=1`: дальность на месте сверяется с таблицей Bevy.
    let table = table.as_deref().filter(|_| check.is_some());
    let wrong_ranges = AtomicUsize::new(0);
    let wrong = AtomicUsize::new(0);
    for (light_entity, light, frusta, mut visible, light_mask, light_visible, sun, config, matrices) in &mut lights {
        // Списки по камерам — как у Bevy: лишние камеры долой, новые — пустыми списками.
        let mut gone = Vec::new();
        for (view, lists) in &mut visible.entities {
            match frusta.frusta.get(view) {
                Some(cascades) => lists.resize(cascades.len(), Default::default()),
                None => gone.push(*view),
            }
        }
        for (view, cascades) in &frusta.frusta {
            visible.entities.entry(*view).or_insert_with(|| vec![VisibleMeshEntities::default(); cascades.len()]);
        }
        for v in gone {
            visible.entities.remove(&v);
        }
        if !light.shadow_maps_enabled || !light_visible.get() {
            visible.entities.clear();
            continue;
        }
        let view_mask = light_mask.unwrap_or_default();
        let hidden = cover.as_ref().and_then(|c| c.hidden(*sun.back()));
        for (view, cascades) in &frusta.frusta {
            // Каскады Bevy строит для каждой включённой камеры, и для 2D тоже (полосы облаков,
            // панорама гор, интерфейс), а тени рисует только для 3D (`prepare_lights`). Проверять
            // десятки тысяч мешей для теней, которые никто не нарисует, незачем.
            let Ok((camera, camera_frustum)) = cams3d.get(*view) else {
                for list in visible.entities.get_mut(view).into_iter().flatten() {
                    list.entities.clear();
                }
                continue;
            };
            let at = camera.translation_vec3a();
            let outer = outer_planes(cascades);
            let reach = match matrices.cascades.get(view) {
                Some(m) if shadow_reach::enabled() && m.len() == cascades.len() && config.bounds.len() == cascades.len() => {
                    cascade_reach(camera_frustum, camera, sun, config, m, |i| turns.margin(light_entity, *view, i))
                }
                _ => vec![SunReach::default(); cascades.len()],
            };
            let texel = |i: usize| matrices.cascades.get(view).and_then(|m| m.get(i)).map_or(0.0, |c| c.texel_size);
            let steps: Vec<ShadowStep> = (0..cascades.len()).map(|i| step_for(texel(i))).collect();
            // В самую дальнюю карту город рисуется плитками, а не своими мешами.
            let tiled = cascades.len().checked_sub(1).filter(|&last| last > 0 && shadow_tiles::fit(texel(last)));
            for q in view_queue.iter_mut() {
                q.resize(cascades.len(), Vec::default());
            }
            casters.par_iter().for_each_init(
                || {
                    let mut lists = view_queue.borrow_local_mut();
                    lists.resize(cascades.len(), Vec::default());
                    (defer_queue.borrow_local_mut(), lists)
                },
                |(defer, lists), (entity, inherited, mask, aabb, transform, range, no_frustum, far, step, in_tile, town)| {
                    // Краем кадра дальняя земля не режется только для камеры (`FarChunk`).
                    let no_frustum = no_frustum && !far;
                    if !inherited.get() || !view_mask.intersects(mask.unwrap_or_default()) {
                        return;
                    }
                    if stats {
                        counts[0].fetch_add(1, Ordering::Relaxed);
                    }
                    if let (Some(hidden), Some(town)) = (hidden, town)
                        && hidden[town.0 as usize]
                    {
                        if stats {
                            counts[4].fetch_add(1, Ordering::Relaxed);
                        }
                        return;
                    }
                    // Общая коробка — раньше дальности: условия независимы, а коробка отбрасывает
                    // больше.
                    let affine = match (aabb, transform) {
                        (Some(aabb), Some(transform)) => {
                            let affine = transform.affine();
                            if !no_frustum
                                && let Some(outer) = &outer
                                && outside(outer, aabb, &affine)
                            {
                                if !verify || !cascades.iter().any(|f| f.intersects_obb(aabb, &affine, false, true)) {
                                    if stats {
                                        counts[1].fetch_add(1, Ordering::Relaxed);
                                    }
                                    return;
                                }
                                wrong.fetch_add(1, Ordering::Relaxed);
                            }
                            Some(affine)
                        }
                        _ => None,
                    };
                    if let Some(range) = range {
                        // У Bevy меш со ступенями без положения в таблицу не попадает — не виден.
                        let ok = transform.is_some_and(|t| in_range(range, aabb, t, at));
                        if let Some(table) = table
                            && ok != table.entity_is_in_range_of_view(entity, *view)
                        {
                            wrong_ranges.fetch_add(1, Ordering::Relaxed);
                        }
                        if !ok {
                            if stats {
                                counts[2].fetch_add(1, Ordering::Relaxed);
                            }
                            return;
                        }
                    }
                    let (Some(aabb), Some(affine)) = (aabb, affine) else {
                        defer.push(entity);
                        for list in lists.iter_mut() {
                            list.push(entity);
                        }
                        return;
                    };
                    let mut any = false;
                    for (i, (((f, reach), of), list)) in cascades.iter().zip(&reach).zip(&steps).zip(lists.iter_mut()).enumerate() {
                        let wanted = match step {
                            Some(&ShadowStep::TILE) => tiled == Some(i),
                            Some(step) => step == of,
                            None => !in_tile || tiled != Some(i),
                        };
                        if !wanted {
                            continue;
                        }
                        if !no_frustum && (reach.misses(aabb, &affine) || !f.intersects_obb(aabb, &affine, false, true)) {
                            continue;
                        }
                        any = true;
                        list.push(entity);
                    }
                    if any {
                        defer.push(entity);
                        if stats {
                            counts[3].fetch_add(1, Ordering::Relaxed);
                        }
                    }
                },
            );
            for (i, dest) in visible.entities.get_mut(view).unwrap().iter_mut().enumerate() {
                dest.entities.clear();
                for q in view_queue.iter_mut() {
                    dest.entities.append(&mut q[i]);
                }
                dest.shrink();
                dest.entities.sort_unstable();
            }
        }
    }
    if stats {
        frame.0 += 1;
        for (a, b) in frame.1.iter_mut().zip(counts.iter()) {
            *a += b.load(Ordering::Relaxed);
        }
        if matches!(frame.0, 5 | 20 | 60) || frame.0 % 300 == 0 {
            let n = frame.0 as usize;
            info!("Тени солнца за кадр: проверено {}, закрыто крышами {}, вне общей коробки {}, вне дальности {}, в каскадах {}", frame.1[0] / n, frame.1[4] / n, frame.1[1] / n, frame.1[2] / n, frame.1[3] / n);
        }
    }
    let wrong_ranges = wrong_ranges.into_inner();
    if wrong_ranges > 0 {
        warn!("Тени солнца: дальность LOD на месте разошлась с таблицей Bevy у {wrong_ranges} мешей");
    }
    let wrong = wrong.into_inner();
    if wrong > 0 {
        warn!("Тени солнца: общая коробка каскадов отбросила {wrong} мешей, которые видит каскад");
    }
    // Видимость для тени — отложенно, как у Bevy (параллельно с проверкой точечных светов).
    let mut defer = std::mem::take(defer_queue.deref_mut());
    commands.queue(move |world: &mut World| {
        world.resource_scope(|world, mut query: Mut<MarkVisible>| {
            for entities in defer.iter_mut() {
                let mut iter = query.0.iter_many_mut(world, entities.iter()).matched();
                while let Some(mut view_visibility) = iter.fetch_next() {
                    view_visibility.set_visible();
                }
            }
        });
    });
}

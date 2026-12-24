//! Тень человека — одна лёгкая фигура вместо десятка деталей.
//!
//! Человек — это голова, кисти, туника, штаны, обувь, волосы, борода, доспех: до десяти мешей на
//! скелете, и у каждого ещё цели формы (телосложение, черты лица), которые видеокарта прибавляет к
//! каждой вершине. Всё это рисовалось и в каждый каскад теней солнца, и в тени факелов: толпа на
//! агоре стоила теням больше, чем весь город.
//!
//! А для тени не нужны ни цвет, ни развёртка, ни нормали, ни изнанка ткани — только сама
//! поверхность. Поэтому при загрузке у каждой детали строятся три упрощённые копии из одних точек
//! ([`shapes`]), а у человека они собираются в один меш, сразу с его телосложением и лицом
//! ([`merge`]): целей формы у такой фигуры нет, а деталь у каждой ступени одна.
//!
//! Точность — по точке карты теней: поверхность фигуры отходит от настоящей меньше чем на полточки
//! того каскада, в который идёт ([`step_for`]) — около 5 мм у ног, 1–1,5 см дальше, 3–4 см вдали. Сдвиг
//! по нормали, с которым читается карта, вчетверо больше, так что сам на себя человек лишней тени
//! не бросает.
//!
//! Пока фигура не собрана и не ушла в видеокарту, тень дают сами детали, как раньше; потом они
//! перестают (`crowd_lod`). Камера фигуру не видит (`fast_views`). Хламида, которая ложится иначе,
//! когда человек сидит, отбрасывает тень сама.
//!
//! `MRPG_PEOPLE_SHADOW=0` — тень от деталей, как раньше (для сравнения).

use bevy::asset::RenderAssetUsages;
use bevy::camera::visibility::NoAutoAabb;
use bevy::mesh::{Indices, PrimitiveTopology, VertexAttributeValues};
use bevy::prelude::*;
use bevy::tasks::{AsyncComputeTaskPool, Task, block_on};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::person_lod::{area, pieces, sample_poses};
use crate::rig::BONES;

/// Сколько ступеней у фигуры.
pub const STEPS: usize = 3;
/// Допуск упрощения ступеней, м. Настоящее отклонение — меньше (см. тест).
const ERRORS: [f32; STEPS] = [0.006, 0.013, 0.04];
/// Ступень годится каскадам, у которых точка карты не крупнее (последняя — всем остальным).
const TEXELS: [f32; STEPS - 1] = [0.025, 0.07];
/// Насколько строже сдвига поверхности считаются расхождения в позах и целях формы: ошибка тени
/// — та же, что у поверхности, но у человека цели складываются.
const BEND: f32 = 0.8;
/// Радиус изгибов, по которому оценивается размер треугольников ступени (как в `person_lod`), м.
const CURVE: f32 = 0.05;
/// Ленты волос и бороды прозрачны наполовину (43–53 % развёртки): фигура непрозрачна, и вместо
/// всех полупрозрачных лент в ней каждая вторая — закрыто столько же.
const RIBBONS: usize = 2;
/// Ленты не должны схлопнуться в линии: ступень берёт столько их площади, иначе — точнее.
const RIBBON_AREA: f32 = 0.8;
/// Сколько фигур собираем за кадр (при 60 кадрах в секунду; за долгий — больше): вершин в них
/// немного, но люди в толпе появляются разом.
const PER_FRAME: f32 = 3.0;
/// Сколько вершин деталей берёт фоновый поток за раз (на время работы их меши копируются).
const BATCH_VERTICES: usize = 60_000;
/// Не больше стольких чисел на вершину (предел meshoptimizer).
const MAX_ATTRS: usize = 32;

/// Фигуры ещё собираются (обход для снимков и замеров ждёт, пока не будут готовы).
static BUILDING: AtomicBool = AtomicBool::new(false);

/// Собираются ли сейчас фигуры людей.
pub fn building() -> bool {
    BUILDING.load(Ordering::Relaxed)
}

/// Включены ли фигуры. Проверки видимости Bevy (`MRPG_VIEWS`, `MRPG_CASCADES`) о ступенях не знают.
pub fn enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let is = |k: &str, v: &str| std::env::var(k).is_ok_and(|x| x.trim() == v);
        !is("MRPG_PEOPLE_SHADOW", "0") && !is("MRPG_VIEWS", "bevy") && !is("MRPG_CASCADES", "bevy") && crate::crowd_lod::enabled()
    })
}

/// Ступень фигуры: 0 — самая точная. Рисуется только в свои каскады теней, камере не видна.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShadowStep(pub u8);

impl ShadowStep {
    /// Не человек, а плитка города для самой дальней карты солнца (`level::shadow_tiles`).
    pub const TILE: Self = Self(u8::MAX);
}

/// Ступень для каскада с точкой карты `texel` м.
pub fn step_for(texel: f32) -> ShadowStep {
    ShadowStep(TEXELS.iter().take_while(|&&t| texel > t).count() as u8)
}

/// Из чего собрать фигуру человека: меши деталей и веса их целей формы.
#[derive(Component, Clone, Default)]
pub struct ShadowRecipe(pub Vec<(AssetId<Mesh>, Vec<f32>)>);

/// Фигура собрана (на корне скелета).
#[derive(Component)]
pub struct ShadowFigure {
    meshes: [Handle<Mesh>; STEPS],
    /// Сколько кадров все её меши уже отданы видеокарте.
    frames: u8,
}

impl ShadowFigure {
    /// Меши фигуры в видеокарте: детали могут больше не отбрасывать тень.
    pub fn ready(&self) -> bool {
        self.frames >= 3
    }
}

/// Геометрия одной ступени детали: только то, что нужно тени.
#[derive(Clone, Debug, Default)]
struct Shape {
    pos: Vec<Vec3>,
    joints: Vec<[u16; 4]>,
    weights: Vec<[f32; 4]>,
    /// Смещения вершин в каждой цели формы.
    morphs: Vec<Vec<Vec3>>,
    idx: Vec<u32>,
}

type Shapes = [Shape; STEPS];

#[derive(Resource, Default)]
struct Parts {
    started: bool,
    done: bool,
    queue: VecDeque<(Handle<Mesh>, bool)>,
    running: Vec<Task<Vec<(AssetId<Mesh>, Option<Shapes>)>>>,
    shapes: HashMap<AssetId<Mesh>, Shapes>,
    material: Handle<StandardMaterial>,
    since: Option<std::time::Instant>,
}

pub struct PersonShadowPlugin;

impl Plugin for PersonShadowPlugin {
    fn build(&self, app: &mut App) {
        if enabled() {
            app.init_resource::<Parts>().add_systems(Update, (build_parts, build_figures).chain());
            if std::env::var("MRPG_PEOPLE_SHADOW").is_ok_and(|v| v.trim() == "check")
                && let Some(render) = app.get_sub_app_mut(bevy::render::RenderApp)
            {
                use bevy::render::{Render, RenderSystems, renderer::render_system};
                render.add_systems(Render, check_figures.in_set(RenderSystems::Render).before(render_system));
            }
        }
    }
}

/// Материал фигур (для [`check_figures`]).
static MATERIAL: std::sync::OnceLock<AssetId<StandardMaterial>> = std::sync::OnceLock::new();

/// `MRPG_PEOPLE_SHADOW=check`: раз в 10 кадров — сколько видимых фигур прошло каждый шаг от сцены до
/// карт теней.
#[allow(clippy::too_many_arguments)]
fn check_figures(
    mut frame: Local<u32>,
    instances: Res<bevy::pbr::RenderMaterialInstances>,
    materials: Res<bevy::render::erased_render_asset::ErasedRenderAssets<bevy::pbr::PreparedMaterial>>,
    mesh_instances: Res<bevy::pbr::RenderMeshInstances>,
    meshes: Res<bevy::render::render_asset::RenderAssets<bevy::render::mesh::RenderMesh>>,
    allocator: Res<bevy::render::mesh::allocator::MeshAllocator>,
    pipelines: Res<bevy::pbr::SpecializedShadowMaterialPipelineCache>,
    cache: Res<bevy::render::render_resource::PipelineCache>,
    phases: Res<bevy::render::render_phase::ViewBinnedRenderPhases<bevy::pbr::Shadow>>,
    buffers: Option<Res<bevy::render::batching::gpu_preprocessing::BatchedInstanceBuffers<bevy::pbr::MeshUniform, bevy::pbr::MeshInputUniform>>>,
    skins: Res<bevy::pbr::SkinUniforms>,
) {
    use bevy::render::render_resource::CachedPipelineState as State;
    *frame += 1;
    let Some(material) = MATERIAL.get().filter(|_| *frame % 10 == 0) else { return };
    let id = material.untyped();
    let (mut seen, mut queued, mut casts, mut uploaded, mut slabs) = (0, 0, 0, 0, 0);
    let mut records = [0usize; 6];
    let mut figures = HashSet::new();
    for (entity, instance) in instances.instances.iter() {
        if instance.asset_id != id {
            continue;
        }
        seen += 1;
        figures.insert(*entity);
        let Some(data) = mesh_instances.render_mesh_queue_data(*entity) else { continue };
        queued += 1;
        casts += usize::from(data.flags().contains(bevy::pbr::RenderMeshInstanceFlags::SHADOW_CASTER));
        uploaded += usize::from(meshes.get(data.mesh_asset_id()).is_some());
        slabs += usize::from(allocator.mesh_slabs(&data.mesh_asset_id()).is_some());
        if let Some(record) = buffers.as_ref().and_then(|b| b.current_input_buffer.get(data.current_uniform_index.0)) {
            records[0] += 1;
            records[1] += usize::from(record.index_count == 0);
            records[2] += usize::from(record.current_skin_index == u32::MAX);
            records[3] += usize::from(Some(record.current_skin_index) != skins.skin_index(*entity));
            let want = allocator.mesh_index_slice(&data.mesh_asset_id()).map(|s| s.range.start);
            records[4] += usize::from(Some(record.first_index_index) != want);
            let want = allocator.mesh_vertex_slice(&data.mesh_asset_id()).map(|s| s.range.start);
            records[5] += usize::from(Some(record.first_vertex_index) != want);
        }
    }
    let mut out = format!("Фигуры: видно {seen}, материал готов {}, меш {queued}, тень {casts}, в видеокарте {uploaded}, в плитах {slabs}", materials.get(id).is_some());
    out += &format!(", записей {}: без индексов {}, без скелета {}, чужой скелет {}, чужие индексы {}, чужие вершины {}", records[0], records[1], records[2], records[3], records[4], records[5]);
    for (view, phase) in phases.iter() {
        let of_view: Vec<_> = pipelines.get(view).into_iter().flat_map(|p| p.iter()).filter(|(e, _)| figures.contains(*e)).map(|(_, p)| p.0).collect();
        let kinds: HashSet<_> = of_view.iter().copied().collect();
        let states: Vec<&str> = kinds
            .iter()
            .map(|p| match cache.get_render_pipeline_state(*p) {
                State::Queued => "в очереди",
                State::Creating(_) => "собирается",
                State::Ok(_) => "готов",
                State::Err(_) => "ошибка",
            })
            .collect();
        let sets = phase.multidrawable_meshes.keys().filter(|k| kinds.contains(&k.pipeline)).count();
        out += &format!("; {}: {} фигур, конвейеры {states:?}, групп {sets}", view.subview_index, of_view.len());
        for set in phase.multidrawable_meshes.iter().filter(|(k, _)| kinds.contains(&k.pipeline)).map(|(_, set)| set) {
            let (all, bins, first) = set.mrpg_entities();
            let unique: HashSet<_> = all.iter().copied().collect();
            let stale = all.iter().filter(|e| mesh_instances.render_mesh_queue_data(**e).is_none()).count();
            let first_ok = first.is_some_and(|e| mesh_instances.render_mesh_queue_data(e).is_some());
            out += &format!(" [{} шт, повторов {}, без меша {stale}, корзин {bins}, первый {first_ok}]", all.len(), all.len() - unique.len());
        }
    }
    info!("{out}");
}

/// Копии деталей — в двух фоновых потоках, пачками по [`BATCH_VERTICES`]: по детали за кадр на
/// медленной видеокарте выходило бы больше минуты.
fn build_parts(models: Option<Res<crate::rig::CharacterModels>>, meshes: Res<Assets<Mesh>>, mut materials: ResMut<Assets<StandardMaterial>>, mut parts: ResMut<Parts>, cams: Query<(), With<crate::player::PlayerCamera>>, mut seen: Local<u32>) {
    if parts.done {
        return;
    }
    *seen += u32::from(!cams.is_empty());
    let Some(models) = models else { return };
    let p = &mut *parts;
    if !p.started {
        p.started = true;
        BUILDING.store(true, Ordering::Relaxed);
        p.since = Some(std::time::Instant::now());
        p.queue = models.shadow_meshes().into();
        // У ткани в фигуре одна сторона, а тень она бросает с обеих.
        p.material = materials.add(StandardMaterial { cull_mode: None, double_sided: true, ..default() });
        let _ = MATERIAL.set(p.material.id());
    }
    let mut i = 0;
    while i < p.running.len() {
        if !p.running[i].is_finished() {
            i += 1;
            continue;
        }
        for (id, shapes) in block_on(p.running.swap_remove(i)) {
            p.shapes.extend(shapes.map(|s| (id, s)));
        }
    }
    while p.running.len() < 2 && !p.queue.is_empty() {
        let (mut batch, mut vertices) = (Vec::new(), 0);
        while vertices < BATCH_VERTICES {
            let Some((handle, ribbons)) = p.queue.pop_front() else { break };
            let Some(mesh) = meshes.get(&handle).cloned() else { continue };
            vertices += mesh.count_vertices();
            batch.push((handle.id(), mesh, ribbons));
        }
        p.running.push(AsyncComputeTaskPool::get().spawn(async move { batch.into_iter().map(|(id, mesh, ribbons)| (id, shapes(&mesh, ribbons))).collect() }));
    }
    let hold = std::env::var("MRPG_FIGURE_AT").ok().and_then(|v| v.trim().parse::<u32>().ok()).is_some_and(|n| *seen < n);
    if p.queue.is_empty() && p.running.is_empty() && !hold {
        p.done = true;
        info!("Фигуры собраны на кадре {} камеры игрока", *seen);
        if let Some(n) = std::env::var("MRPG_PIPE_HOLD").ok().and_then(|v| v.trim().parse::<u32>().ok()) {
            bevy::render::render_resource::MRPG_PIPE_HOLD.store(n, Ordering::Relaxed);
        }
        let sum = |k: usize| p.shapes.values().map(|s| s[k].idx.len() / 3).sum::<usize>();
        info!("Тени людей: {} деталей за {:.1} с, треугольников по ступеням {:?}", p.shapes.len(), p.since.map_or(0.0, |s| s.elapsed().as_secs_f32()), [0, 1, 2].map(sum));
    }
}

/// Фигуры людей: собрать, отдать видеокарте и, когда она их получила, включить.
fn build_figures(
    mut commands: Commands,
    time: Res<Time>,
    parts: Res<Parts>,
    mut meshes: ResMut<Assets<Mesh>>,
    waiting: Query<(Entity, &ShadowRecipe, &crate::rig::Rig), Without<ShadowFigure>>,
    models: Option<Res<crate::rig::CharacterModels>>,
    mut building: Query<&mut ShadowFigure>,
) {
    for mut figure in &mut building {
        if !figure.ready() && figure.meshes.iter().all(|h| meshes.get(h).is_none_or(|m| m.asset_usage.contains(RenderAssetUsages::RENDER_WORLD))) {
            figure.frames += 1;
        }
    }
    let Some(models) = models.filter(|_| parts.done) else { return };
    BUILDING.store(!waiting.is_empty() || building.iter().any(|f| !f.ready()), Ordering::Relaxed);
    let batch = (PER_FRAME * time.delta_secs() * 60.0).clamp(PER_FRAME, 20.0 * PER_FRAME) as usize;
    for (root, recipe, rig) in waiting.iter().take(batch) {
        let list: Vec<(&Shapes, &[f32])> = recipe.0.iter().filter_map(|(id, w)| Some((parts.shapes.get(id)?, w.as_slice()))).collect();
        let handles: [Handle<Mesh>; STEPS] = std::array::from_fn(|k| meshes.add(merge(&list, k)));
        let skin = rig.skin(&models);
        for (k, mesh) in handles.iter().enumerate() {
            let figure = commands
                .spawn((
                    ShadowStep(k as u8),
                    Mesh3d(mesh.clone()),
                    MeshMaterial3d(parts.material.clone()),
                    Transform::default(),
                    Visibility::Hidden,
                    skin.clone(),
                    crate::rig::person_bounds(),
                    NoAutoAabb,
                ))
                .id();
            commands.entity(root).add_child(figure);
        }
        commands.entity(root).insert(ShadowFigure { meshes: handles, frames: 0 });
    }
}

/// Ступень `k` фигуры: детали `parts` с весами их целей формы — одним мешем.
fn merge(parts: &[(&Shapes, &[f32])], k: usize) -> Mesh {
    let (mut pos, mut joints, mut weights, mut idx) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for (shapes, shape_weights) in parts {
        let s = &shapes[k];
        let first = pos.len() as u32;
        let on: Vec<(f32, &Vec<Vec3>)> = shape_weights.iter().copied().zip(&s.morphs).filter(|(w, _)| *w != 0.0).collect();
        pos.extend(s.pos.iter().enumerate().map(|(v, &p)| on.iter().fold(p, |p, (w, d)| p + *w * d[v]).to_array()));
        joints.extend_from_slice(&s.joints);
        weights.extend_from_slice(&s.weights);
        idx.extend(s.idx.iter().map(|i| first + i));
    }
    let indices = if pos.len() < u16::MAX as usize { Indices::U16(idx.iter().map(|&i| i as u16).collect()) } else { Indices::U32(idx) };
    Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD)
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, pos)
        .with_inserted_attribute(Mesh::ATTRIBUTE_JOINT_INDEX, VertexAttributeValues::Uint16x4(joints))
        .with_inserted_attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT, weights)
        .with_inserted_indices(indices)
}

/// Копии детали `mesh` для тени. `ribbons` — полупрозрачные ленты (свисающие волосы, концы бороды).
fn shapes(mesh: &Mesh, ribbons: bool) -> Option<Shapes> {
    let Some(VertexAttributeValues::Float32x3(pos)) = mesh.attribute(Mesh::ATTRIBUTE_POSITION) else { return None };
    let Some(VertexAttributeValues::Float32x3(nrm)) = mesh.attribute(Mesh::ATTRIBUTE_NORMAL) else { return None };
    let Some(VertexAttributeValues::Uint16x4(joints)) = mesh.attribute(Mesh::ATTRIBUTE_JOINT_INDEX) else { return None };
    let Some(VertexAttributeValues::Float32x4(weights)) = mesh.attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT) else { return None };
    let n = pos.len();
    let all: Vec<u32> = mesh.indices()?.iter().map(|i| i as u32).collect();
    let morphs = mesh.get_morph_targets().filter(|m| !m.is_empty() && m.len() % n == 0).unwrap_or(&[]);
    let targets = morphs.len() / n.max(1);

    // Вершины, которых на швах развёртки по две-три в одной точке, — одна.
    let mut first: HashMap<([u32; 3], [u16; 4], [u32; 4]), u32> = HashMap::with_capacity(n);
    let same: Vec<u32> = (0..n).map(|v| *first.entry((pos[v].map(f32::to_bits), joints[v], weights[v].map(f32::to_bits))).or_insert(v as u32)).collect();
    let mut idx: Vec<u32> = all.chunks_exact(3).map(|t| [t[0], t[1], t[2]].map(|v| same[v as usize])).filter(|t| t[0] != t[1] && t[1] != t[2] && t[0] != t[2]).flatten().collect();
    if ribbons {
        idx = every_nth_piece(&idx, n, RIBBONS);
    }
    if idx.is_empty() {
        return None;
    }

    // Что держать, кроме самой поверхности: сгибы в крайних позах и цели формы.
    let poses = sample_poses().map(|p| crate::rig::skin_matrices(&p));
    let room = MAX_ATTRS - 6;
    let per = if 3 * targets <= room { 3 } else { 2 };
    let kept = targets.min(room / per);
    let numbers = 6 + kept * per;
    let mut attrs = Vec::with_capacity(n * numbers);
    for v in 0..n {
        let p = Vec3::from(pos[v]);
        for m in &poses {
            let at: Vec3 = (0..4).filter(|&k| weights[v][k] > 0.0).map(|k| weights[v][k] * m[joints[v][k] as usize % BONES].transform_point3(p)).sum();
            attrs.extend_from_slice(&(at - p).to_array());
        }
        for t in 0..kept {
            let d = morphs[t * n + v].position;
            if per == 3 {
                attrs.extend_from_slice(&d.to_array());
            } else {
                let normal = Vec3::from(nrm[v]);
                let along = d.dot(normal);
                attrs.extend_from_slice(&[along, (d - along * normal).length()]);
            }
        }
    }
    let locks = vec![meshopt::SimplifyVertex::None; n];
    let simplify = |e: f32| {
        // Вес — как в `person_lod`: расхождение на `e` стоит столько же, сколько сдвиг на `e`.
        let weight = vec![BEND / (8.0 * CURVE * e).sqrt(); numbers];
        let options = meshopt::SimplifyOptions::ErrorAbsolute | meshopt::SimplifyOptions::Sparse | meshopt::SimplifyOptions::Prune;
        meshopt::simplify_with_attributes_and_locks_decoder(&idx, pos, &attrs, &weight, numbers * size_of::<f32>(), &locks, 0, e, options, None)
    };
    let full = area(pos, &idx);
    Some(std::array::from_fn(|k| {
        let e = ERRORS[k];
        let mut out = if ribbons && k + 1 == STEPS {
            // Вдали от лент остаётся только их общий объём.
            meshopt::simplify_sloppy_decoder(&idx, pos, 0, e / meshopt::simplify_scale_decoder(pos), None)
        } else {
            let mut out = simplify(e);
            let mut e = e;
            while ribbons && area(pos, &out) < RIBBON_AREA * full {
                e *= 0.7;
                out = if e > 1e-3 { simplify(e) } else { idx.clone() };
            }
            out
        };
        // Порядок треугольников — под кэш вершин видеокарты, вершины — по порядку в треугольниках.
        out = meshopt::optimize_vertex_cache(&out, n);
        let mut remap: HashMap<u32, u32> = HashMap::new();
        let mut order: Vec<usize> = Vec::new();
        for i in &mut out {
            let next = order.len() as u32;
            let new = *remap.entry(*i).or_insert(next);
            if new == next {
                order.push(*i as usize);
            }
            *i = new;
        }
        Shape {
            pos: order.iter().map(|&v| Vec3::from(pos[v])).collect(),
            joints: order.iter().map(|&v| joints[v]).collect(),
            weights: order.iter().map(|&v| weights[v]).collect(),
            morphs: (0..targets).map(|t| order.iter().map(|&v| morphs[t * n + v].position).collect()).collect(),
            idx: out,
        }
    }))
}

/// Каждый `n`-й связный кусок сетки (лента), по порядку вершин.
fn every_nth_piece(idx: &[u32], vertices: usize, n: usize) -> Vec<u32> {
    let piece = pieces(vertices, idx);
    let mut all: Vec<u32> = idx.iter().map(|&v| piece[v as usize]).collect();
    all.sort_unstable();
    all.dedup();
    let keep: HashSet<u32> = all.into_iter().step_by(n).collect();
    idx.chunks_exact(3).filter(|t| keep.contains(&piece[t[0] as usize])).flatten().copied().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cascades_take_the_step_within_half_a_texel() {
        // Точки карты: высокие — 1 / 3 / 9 / 27 см, средние — 2 / 5,5 / 15 см.
        let steps = [0.0101, 0.0201, 0.03, 0.055, 0.089, 0.15, 0.265].map(|t| step_for(t).0);
        assert_eq!(steps, [0, 0, 1, 1, 2, 2, 2]);
        for t in (10..300).map(|i| i as f32 * 1e-3) {
            let e = ERRORS[step_for(t).0 as usize];
            assert!(e <= 0.6 * t, "точка карты {t} м, допуск {e}");
        }
        assert_eq!(step_for(0.0), ShadowStep(0));
    }

    fn mesh(pos: Vec<[f32; 3]>, idx: Vec<u32>) -> Mesh {
        let n = pos.len();
        Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default())
            .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, pos)
            .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0, 0.0, 1.0]; n])
            .with_inserted_attribute(Mesh::ATTRIBUTE_JOINT_INDEX, VertexAttributeValues::Uint16x4(vec![[2, 0, 0, 0]; n]))
            .with_inserted_attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT, vec![[1.0f32, 0.0, 0.0, 0.0]; n])
            .with_inserted_indices(Indices::U32(idx))
    }

    /// Лента: полоса 2 см × 20 см из восьми треугольников у `x`.
    fn ribbon(x: f32, pos: &mut Vec<[f32; 3]>, idx: &mut Vec<u32>) {
        let first = pos.len() as u32;
        for i in 0..5u32 {
            pos.extend([[x, 0.05 * i as f32, 0.0], [x + 0.02, 0.05 * i as f32, 0.0]]);
            if i > 0 {
                let a = first + 2 * i;
                idx.extend([a - 2, a - 1, a, a, a - 1, a + 1]);
            }
        }
    }

    /// Из полупрозрачных лент остаётся каждая вторая, но сами они не схлопываются.
    #[test]
    fn half_of_ribbons_stay_whole() {
        let (mut pos, mut idx) = (vec![], vec![]);
        for i in 0..10 {
            ribbon(0.03 * i as f32, &mut pos, &mut idx);
        }
        let full = area(&pos, &idx);
        let kept = every_nth_piece(&idx, pos.len(), 2);
        assert_eq!(kept.len() * 2, idx.len());
        let s = shapes(&mesh(pos, idx), true).unwrap();
        for s in &s[..2] {
            let p: Vec<[f32; 3]> = s.pos.iter().map(|p| p.to_array()).collect();
            let share = area(&p, &s.idx) / full;
            assert!((0.4..=0.51).contains(&share), "от площади лент осталось {share}");
        }
    }

    /// Фигура — детали подряд, каждая со своими весами целей формы.
    #[test]
    fn merge_bakes_shapes_and_keeps_skin() {
        let shape = |x: f32, bone: u16| Shape {
            pos: vec![Vec3::new(x, 0.0, 0.0), Vec3::new(x + 1.0, 0.0, 0.0), Vec3::new(x, 1.0, 0.0)],
            joints: vec![[bone, 0, 0, 0]; 3],
            weights: vec![[1.0, 0.0, 0.0, 0.0]; 3],
            morphs: vec![vec![Vec3::Z; 3], vec![Vec3::Y; 3]],
            idx: vec![0, 1, 2],
        };
        let (a, b): (Shapes, Shapes) = ([shape(0.0, 1), Shape::default(), Shape::default()], [shape(5.0, 7), Shape::default(), Shape::default()]);
        let m = merge(&[(&a, &[0.5, 0.0]), (&b, &[0.0, 2.0])], 0);
        let Some(VertexAttributeValues::Float32x3(pos)) = m.attribute(Mesh::ATTRIBUTE_POSITION) else { panic!() };
        assert_eq!(pos[0], [0.0, 0.0, 0.5]);
        assert_eq!(pos[3], [5.0, 2.0, 0.0]);
        let Some(VertexAttributeValues::Uint16x4(joints)) = m.attribute(Mesh::ATTRIBUTE_JOINT_INDEX) else { panic!() };
        assert_eq!((joints[2][0], joints[5][0]), (1, 7));
        assert_eq!(m.indices().unwrap().iter().collect::<Vec<_>>(), [0, 1, 2, 3, 4, 5]);
        assert!(m.get_morph_targets().is_none());
    }

    /// Настоящие детали: фигура легче их в разы, а её поверхность — в пределах полточки карты теней
    /// в покое и в крайних позах (кроме самых дальних 2 % точек: пальцы, складки внутри).
    #[test]
    fn figures_of_real_people_stay_close() {
        let (mut total, mut worst) = ([0; STEPS + 1], [0.0f32; STEPS]);
        let poses = [[Mat4::IDENTITY; BONES]].into_iter().chain(sample_poses().map(|p| crate::rig::skin_matrices(&p))).collect::<Vec<_>>();
        for (name, _, mesh) in crate::person_lod::stats::person_meshes("assets/models/humans.glb") {
            if !matches!(name.as_str(), "body.head.lod0" | "body.hands.lod0" | "tunic.byz.lod0" | "trousers.lod0" | "boots.lod0") {
                continue;
            }
            let Some(VertexAttributeValues::Float32x3(pos)) = mesh.attribute(Mesh::ATTRIBUTE_POSITION) else { panic!() };
            let Some(VertexAttributeValues::Uint16x4(joints)) = mesh.attribute(Mesh::ATTRIBUTE_JOINT_INDEX) else { panic!() };
            let Some(VertexAttributeValues::Float32x4(weights)) = mesh.attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT) else { panic!() };
            let bend = |p: Vec3, j: [u16; 4], w: [f32; 4], pose: &[Mat4; BONES]| -> Vec3 { (0..4).map(|k| w[k] * pose[j[k] as usize].transform_point3(p)).sum() };
            total[0] += mesh.indices().unwrap().len() / 3;
            let shapes = shapes(&mesh, false).unwrap();
            for (k, s) in shapes.iter().enumerate() {
                total[k + 1] += s.idx.len() / 3;
                for pose in &poses {
                    let at: Vec<Vec3> = (0..s.pos.len()).map(|v| bend(s.pos[v], s.joints[v], s.weights[v], pose)).collect();
                    let step = pos.len() / 300 + 1;
                    let mut off: Vec<f32> = (0..pos.len())
                        .step_by(step)
                        .map(|v| {
                            let p = bend(Vec3::from(pos[v]), joints[v], weights[v], pose);
                            s.idx.chunks_exact(3).map(|t| crate::person_lod::to_triangle(p, at[t[0] as usize], at[t[1] as usize], at[t[2] as usize])).fold(f32::INFINITY, f32::min)
                        })
                        .collect();
                    off.sort_by(f32::total_cmp);
                    let most = off[off.len() * 98 / 100];
                    worst[k] = worst[k].max(most);
                }
            }
        }
        println!("отклонение по ступеням {worst:?} м, треугольников {total:?}");
        // Полточки самой мелкой карты ступени — 1, 3 и 9 см на высоких — с запасом на пальцы в
        // крайних позах.
        assert!(worst[0] < 0.007 && worst[1] < 0.016 && worst[2] < 0.045, "отклонение {worst:?} м");
        assert!(total[1] * 12 < total[0] && total[2] * 2 < total[1] && total[3] * 3 < total[2], "треугольников {total:?}");
    }
}

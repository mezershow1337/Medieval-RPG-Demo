//! Упрощённые ступени вещей для дали: факелы, посуда, оружие и мешки на прилавках, камни — всё
//! неподвижное, что пришло моделью из `.glb`. У амфоры 13 тыс. треугольников, у факела 11 тыс., и
//! каждый факел улицы рисовался целиком и в кадре, и в предпроходе, и в картах теней — даже там,
//! где он в десяток точек ростом: в порту на полсотни вещей уходило полмиллиона треугольников.
//!
//! Копии строит тот же упроститель, что и копии людей ([`crate::person_lod::build`]): поверхность,
//! нормали и развёртка — в пределах допуска, швы и края на месте. Видна та ступень, чей допуск у
//! ближней к камере точки вещи меньше полпикселя ([`MAX_PX`]), так что подмены на экране не видно.
//! Копии строятся в фоне и показываются, только когда они уже в видеокарте.
//!
//! Так же упрощаются птицы и морские звери ([`Posed`]): скелет двигает и копию.
//!
//! `MRPG_ITEM_LOD=0` — без ступеней (для сравнения FPS).

use bevy::math::Vec3A;
use bevy::mesh::VertexAttributeValues;
use bevy::mesh::skinning::SkinnedMesh;
use bevy::prelude::*;
use bevy::tasks::{AsyncComputeTaskPool, Task, block_on};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::detail_lod::{Due, MAX_PX};
use crate::person_lod::{ERRORS, Shape};

/// Модели легче (в треугольниках) не упрощаем.
const MIN_TRIS: usize = 300;
/// В фоновый поток модели уходят пачками, пока у них вместе не больше стольких вершин.
const BATCH_VERTICES: usize = 60_000;
/// Сколько кадров копия должна пробыть в видеокарте, прежде чем её показать.
const UPLOAD_FRAMES: u8 = 3;

/// Вещь со ступенями; в `Mesh3d` — меш ступени, что видна сейчас.
#[derive(Component)]
struct ItemLod {
    base: Handle<Mesh>,
    shown: AssetId<Mesh>,
}

/// Вещь со скелетом (птица, дельфин), которой нужны ступени: её крайние позы — матрицы костей, как
/// их считает скиннинг. В них копия тоже лежит на исходной поверхности.
#[derive(Component, Clone)]
pub struct Posed(pub std::sync::Arc<[Vec<Mat4>]>);

/// Ступени одной модели.
struct Steps {
    /// Шар вокруг меша, в его осях.
    center: Vec3A,
    radius: f32,
    /// (допуск, м; копия) по возрастанию допуска; пусто — упрощать нечего.
    copies: Vec<(f32, Handle<Mesh>)>,
}

impl Steps {
    /// Сколько первых копий пропустить, чтобы дойти до нужной: 0 — исходная модель. `d` — от глаза
    /// до середины шара, `scale` — масштаб вещи, `px` — угол пикселя (рад).
    fn level_at(&self, d: f32, scale: f32, px: f32) -> usize {
        let near = d - self.radius * scale;
        self.copies.iter().take_while(|(e, _)| near * MAX_PX * px >= e * scale).count()
    }

    /// Насколько глаз может сдвинуться, пока ступень `level` не сменится, м.
    fn slack(&self, level: usize, d: f32, scale: f32, px: f32) -> f32 {
        crate::detail_lod::slack(d, level, |k| self.copies.get(k).map(|(e, _)| (e / (MAX_PX * px) + self.radius) * scale))
    }
}

/// Готовая модель: (исходный меш, середина и радиус шара, копии).
type Built = (AssetId<Mesh>, (Vec3A, f32), Vec<(u8, Mesh, usize)>);

#[derive(Resource, Default)]
struct ItemSteps {
    ready: HashMap<AssetId<Mesh>, Steps>,
    /// Модели, за которые уже брались.
    known: HashSet<AssetId<Mesh>>,
    queue: VecDeque<(Handle<Mesh>, Option<Posed>)>,
    task: Option<Task<Vec<Built>>>,
    /// Копии ушли в видеокарту: (модель, ступени, сколько кадров назад).
    uploading: Vec<(AssetId<Mesh>, Steps, u8)>,
    /// Сколько раз пополнялось `ready`.
    version: u32,
}

static BUILDING: AtomicBool = AtomicBool::new(false);

/// Строятся ли сейчас копии вещей (снимки и замеры ждут).
pub fn building() -> bool {
    BUILDING.load(Ordering::Relaxed)
}

/// Все вещи — исходными моделями, пока стоит (обход `MRPG_TOUR_AB`: снимок без копий в том же
/// кадре мира).
static OFF: AtomicBool = AtomicBool::new(false);

/// Показать все вещи исходными моделями (`true`) или вернуть ступени.
pub fn set_off(off: bool) {
    OFF.store(off, Ordering::Relaxed);
}

pub struct ItemLodPlugin;

impl Plugin for ItemLodPlugin {
    fn build(&self, app: &mut App) {
        if std::env::var("MRPG_ITEM_LOD").is_ok_and(|v| v.trim() == "0") {
            info!("Вещи без упрощённых копий (MRPG_ITEM_LOD=0)");
            return;
        }
        app.init_resource::<ItemSteps>().add_systems(Update, (find_items, build_steps).chain()).add_systems(
            PostUpdate,
            show_steps.after(bevy::transform::TransformSystems::Propagate).before(bevy::camera::visibility::VisibilitySystems::VisibilityPropagate),
        );
    }
}

/// Новые вещи и вещи, у которых сменилась модель: тяжёлые модели — в очередь на упрощение.
#[allow(clippy::type_complexity)]
fn find_items(
    mut commands: Commands,
    server: Res<AssetServer>,
    meshes: Res<Assets<Mesh>>,
    mut steps: ResMut<ItemSteps>,
    mut fresh: Query<(Entity, &Mesh3d, Option<&mut ItemLod>, Option<&Posed>), (Changed<Mesh3d>, With<MeshMaterial3d<StandardMaterial>>, Or<(Without<SkinnedMesh>, With<Posed>)>)>,
) {
    for (entity, mesh, lod, posed) in &mut fresh {
        let id = mesh.id();
        // Свою подмену и правку материала (Bevy помечает и её) пропускаем.
        if lod.as_ref().is_some_and(|l| l.shown == id) {
            continue;
        }
        if !steps.known.contains(&id) {
            // Модель — из файла: у построенных в игре мешей ступени свои или не нужны (звери
            // собраны из деталей файла, и ступени им нужны).
            let heavy = (posed.is_some() || server.get_path(id).is_some()) && meshes.get(id).is_some_and(|m| triangles(m) >= MIN_TRIS);
            if !heavy {
                if lod.is_some() {
                    commands.entity(entity).try_remove::<ItemLod>();
                }
                continue;
            }
            steps.known.insert(id);
            steps.queue.push_back((mesh.0.clone(), posed.cloned()));
        }
        match lod {
            Some(mut l) => *l = ItemLod { base: mesh.0.clone(), shown: id },
            None => {
                commands.entity(entity).try_insert(ItemLod { base: mesh.0.clone(), shown: id });
            }
        }
    }
}

fn triangles(m: &Mesh) -> usize {
    m.try_indices_option().ok().flatten().map_or(0, |i| i.len() / 3)
}

fn build_steps(mut steps: ResMut<ItemSteps>, mut meshes: ResMut<Assets<Mesh>>) {
    let s = &mut *steps;
    if s.queue.is_empty() && s.task.is_none() && s.uploading.is_empty() {
        BUILDING.store(false, Ordering::Relaxed);
        return;
    }
    BUILDING.store(true, Ordering::Relaxed);
    if s.task.as_ref().is_some_and(|t| t.is_finished())
        && let Some(task) = s.task.take()
    {
        for (base, (center, radius), copies) in block_on(task) {
            let copies = copies.into_iter().map(|(k, mesh, _)| (ERRORS[k as usize], meshes.add(mesh))).collect();
            s.uploading.push((base, Steps { center, radius, copies }, 0));
        }
    }
    // Копии отданы видеокарте (выгрузку распределяет `gpu_upload`) — ещё несколько кадров, и можно.
    let mut i = 0;
    while i < s.uploading.len() {
        let (_, steps, frames) = &mut s.uploading[i];
        let sent = |h: &Handle<Mesh>| meshes.get(h).is_none_or(|m| m.asset_usage.contains(bevy::asset::RenderAssetUsages::RENDER_WORLD));
        if steps.copies.iter().all(|(_, h)| sent(h)) {
            *frames += 1;
        }
        if *frames >= UPLOAD_FRAMES {
            let (base, steps, _) = s.uploading.swap_remove(i);
            s.ready.insert(base, steps);
            s.version += 1;
        } else {
            i += 1;
        }
    }
    // Люди важнее: пока строятся их копии, вещи ждут.
    if s.task.is_some() || crate::person_lod::building() {
        return;
    }
    let (mut batch, mut vertices) = (Vec::new(), 0);
    while vertices < BATCH_VERTICES {
        let Some((handle, posed)) = s.queue.pop_front() else { break };
        let Some(mesh) = meshes.get(&handle) else { continue };
        vertices += mesh.count_vertices();
        batch.push((handle.id(), posed, mesh.clone()));
    }
    if !batch.is_empty() {
        s.task = Some(AsyncComputeTaskPool::get().spawn(async move { batch.into_iter().filter_map(|(id, posed, mesh)| Some((id, sphere(&mesh)?, copies(&mesh, posed.as_ref())))).collect() }));
    }
}

/// Копии вещи для всех допусков.
fn copies(mesh: &Mesh, posed: Option<&Posed>) -> Vec<(u8, Mesh, usize)> {
    crate::person_lod::build(mesh, 0..ERRORS.len(), Shape::Solid, posed.map_or(&[], |p| &p.0[..]))
}

/// Шар вокруг всех вершин: середина рамки и расстояние до самой дальней.
fn sphere(mesh: &Mesh) -> Option<(Vec3A, f32)> {
    let Some(VertexAttributeValues::Float32x3(pos)) = mesh.attribute(Mesh::ATTRIBUTE_POSITION) else { return None };
    let (lo, hi) = pos.iter().fold((Vec3A::MAX, Vec3A::MIN), |(lo, hi), p| (lo.min(Vec3A::from(*p)), hi.max(Vec3A::from(*p))));
    let center = (lo + hi) * 0.5;
    Some((center, pos.iter().map(|p| center.distance(Vec3A::from(*p))).fold(0.0, f32::max)))
}

/// Ступень каждой вещи — по расстоянию до ближней камеры. Вещь проверяется, когда её ступень могла
/// смениться: сдвинулась сама, глаз прошёл достаточно ([`Due`]), готовы новые копии или копии
/// выключили.
#[allow(clippy::type_complexity)]
fn show_steps(
    cameras: crate::detail_lod::Cameras,
    steps: Res<ItemSteps>,
    mut items: ParamSet<(
        Query<Entity, (With<ItemLod>, Or<(Changed<ItemLod>, Changed<GlobalTransform>)>)>,
        Query<(Entity, &mut ItemLod, &GlobalTransform, &mut Mesh3d)>,
    )>,
    mut due: Local<Due>,
    mut seen: Local<(u32, bool)>,
) {
    let Some((eyes, px)) = crate::detail_lod::viewers(&cameras) else { return };
    let due = &mut *due;
    let all = due.look(&eyes, px);
    let now = (steps.version, OFF.load(Ordering::Relaxed));
    if all || *seen != now {
        *seen = now;
        due.all(items.p1().iter().map(|(item, ..)| item));
    } else {
        due.now.extend(&items.p0());
        due.collect();
    }
    let mut items = items.p1();
    for i in 0..due.now.len() {
        // Вещи уже может не быть (подобрали, ушла из виду).
        let Ok((item, mut lod, transform, mut mesh)) = items.get_mut(due.now[i]) else { continue };
        let Some(s) = steps.ready.get(&lod.base.id()) else { continue };
        let affine = transform.affine();
        let m = affine.matrix3;
        let scale = m.x_axis.length().max(m.y_axis.length()).max(m.z_axis.length());
        let center = affine.transform_point3a(s.center);
        let d = eyes.iter().map(|e| e.distance(center)).fold(f32::INFINITY, f32::min);
        let level = if now.1 { 0 } else { s.level_at(d, scale, px) };
        due.later(item, s.slack(level, d, scale, px));
        let want = match level {
            0 => &lod.base,
            k => &s.copies[k - 1].1,
        };
        if lod.shown != want.id() {
            let want = want.clone();
            lod.shown = want.id();
            mesh.0 = want;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Системы ступеней не спорят сами с собой за данные (Bevy проверяет это лишь при запуске игры).
    #[test]
    fn systems_start() {
        let mut world = World::new();
        IntoSystem::into_system(show_steps).initialize(&mut world);
        crate::detail_lod::check_systems(&mut world);
    }

    /// Меши модели из `.glb` (положения, нормали, развёртка).
    fn model(path: &std::path::Path) -> Vec<Mesh> {
        use bevy::gltf::gltf;
        let doc = gltf::Gltf::from_slice(&std::fs::read(path).unwrap()).unwrap();
        let blob = doc.blob.clone().unwrap();
        let mut out = Vec::new();
        for p in doc.meshes().flat_map(|m| m.primitives().collect::<Vec<_>>()) {
            let r = p.reader(|_| Some(&blob[..]));
            let mut mesh = Mesh::new(bevy::mesh::PrimitiveTopology::TriangleList, default())
                .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, r.read_positions().unwrap().collect::<Vec<_>>())
                .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, r.read_normals().unwrap().collect::<Vec<_>>())
                .with_inserted_indices(bevy::mesh::Indices::U32(r.read_indices().unwrap().into_u32().collect()));
            if let Some(uv) = r.read_tex_coords(0) {
                mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uv.into_f32().collect::<Vec<_>>());
            }
            // Как в игре: копии строятся из уже переставленной модели.
            crate::mesh_order::order(&mut mesh);
            out.push(mesh);
        }
        out
    }

    fn item(name: &str) -> Vec<Mesh> {
        model(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/models/items").join(format!("{name}.glb")))
    }

    /// Самые частые вещи улиц и рынка упрощаются в разы, а вершины исходной модели остаются не
    /// дальше допуска от копии.
    #[test]
    fn heavy_items_get_light_copies_within_error() {
        for name in ["torch", "amphora_wine", "sack"] {
            for mesh in item(name).iter().filter(|m| triangles(m) >= MIN_TRIS) {
                let full = triangles(mesh);
                let steps = copies(mesh, None);
                let far = steps.last().map_or(full, |s| s.2);
                assert!(far * 4 < full, "{name}: самая грубая копия — {far} из {full}");
                let Some(VertexAttributeValues::Float32x3(pos)) = mesh.attribute(Mesh::ATTRIBUTE_POSITION) else { panic!() };
                for (k, copy, tris) in &steps {
                    let Some(VertexAttributeValues::Float32x3(p)) = copy.attribute(Mesh::ATTRIBUTE_POSITION) else { panic!() };
                    let idx: Vec<usize> = copy.indices().unwrap().iter().collect();
                    let off = pos.iter().step_by(1 + pos.len() / 400).map(|v| distance(Vec3::from(*v), p, &idx)).fold(0.0, f32::max);
                    let e = ERRORS[*k as usize];
                    assert!(off <= 1.5 * e, "{name}, допуск {e} м: вершина в {off:.4} м от копии ({tris} треугольников из {full})");
                }
            }
        }
    }

    /// От точки до ближайшего треугольника.
    fn distance(p: Vec3, pos: &[[f32; 3]], idx: &[usize]) -> f32 {
        idx.chunks_exact(3)
            .map(|t| {
                let t = Triangle3d::new(Vec3::from(pos[t[0]]), Vec3::from(pos[t[1]]), Vec3::from(pos[t[2]]));
                let [a, b, c] = t.vertices;
                let n = (b - a).cross(c - a).normalize_or_zero();
                let q = p - n * (p - a).dot(n);
                if [(a, b), (b, c), (c, a)].iter().all(|&(u, v)| (v - u).cross(q - u).dot(n) >= 0.0) && n != Vec3::ZERO {
                    return p.distance(q);
                }
                [(a, b), (b, c), (c, a)].iter().map(|&(u, v)| p.distance(u + (v - u) * ((p - u).dot(v - u) / (v - u).length_squared().max(1e-14)).clamp(0.0, 1.0))).fold(f32::INFINITY, f32::min)
            })
            .fold(f32::INFINITY, f32::min)
    }

    /// Допуск видимой ступени на экране — не больше полпикселя у ближней точки вещи, в том числе
    /// увеличенной.
    #[test]
    fn error_stays_below_half_pixel() {
        let px = 2.0 * 40f32.to_radians().tan() / 1080.0;
        let s = Steps { center: Vec3A::ZERO, radius: 0.4, copies: ERRORS.iter().map(|e| (*e, Handle::default())).collect() };
        for scale in [0.5, 1.0, 3.0] {
            let mut last = 0;
            for d in (0..3000).map(|i| i as f32 * 0.1) {
                let level = s.level_at(d, scale, px);
                assert!(level >= last, "на {d} м ступень {level} после {last}");
                last = level;
                if level > 0 {
                    let on_screen = s.copies[level - 1].0 * scale / (d - s.radius * scale) / px;
                    assert!(on_screen <= MAX_PX * 1.0001, "масштаб {scale}, {d} м: {on_screen} пикс.");
                }
            }
            assert_eq!(s.level_at(0.1, scale, px), 0);
        }
    }

    /// Сколько треугольников у вещей и их копий:
    /// `cargo test --release item_lod::tests::print_item_steps -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn print_item_steps() {
        let models = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/models");
        let (mut before, mut after) = (0, 0);
        for f in ["items", "props"].iter().flat_map(|d| std::fs::read_dir(models.join(d)).unwrap()).flatten().filter(|f| f.path().extension().is_some_and(|e| e == "glb")) {
            for mesh in model(&f.path()) {
                let full = triangles(&mesh);
                let steps: Vec<String> = copies(&mesh, None).iter().map(|(k, _, t)| format!("{} мм {t}", ERRORS[*k as usize] * 1000.0)).collect();
                before += full;
                after += steps.last().and_then(|s| s.rsplit(' ').next()?.parse::<usize>().ok()).unwrap_or(full);
                println!("{:28} {full:6} → {}", f.file_name().to_string_lossy(), steps.join(", "));
            }
        }
        println!("всего {before} → {after}");
    }
}

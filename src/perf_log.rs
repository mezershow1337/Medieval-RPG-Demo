//! Замер, где теряются кадры: `perf.txt` рядом с exe. Включается флагом `--perf`
//! («Замер FPS.bat» в папке игры) или `MRPG_PERF=1`. Раз в 5 с, а в обходе для снимков на каждом его
//! месте (см. [`Place`]), пишет строку:
//!
//! - FPS и время кадра (среднее и худшее), сколько кадров выбилось из ровного хода и на что ушёл
//!   худший из них;
//! - процессор, основной мир: сколько мс заняли PreUpdate, Update и PostUpdate (видимость,
//!   трансформы), остальное кадра — выгрузка в мир отрисовки и ожидание;
//! - процессор, мир отрисовки: подготовка, сортировка, запись команд;
//! - видеокарта: проходы (тени, основной, SSAO, вода, пост-обработка) — время по меткам
//!   видеокарты (`RenderDiagnosticsPlugin`, Vulkan и DX12), и сколько она занята мимо них;
//! - сколько сущностей и мешей, сколько из них видно, сколько точечных светов с тенью;
//! - сколько вызовов рисования уходит видеокарте по проходам и что их дробит (конвейеры,
//!   материалы, участки памяти мешей): от числа вызовов зависит «отправка».
//!
//! Так по файлу от игрока видно, что тормозит именно у него: процессор или видеокарта,
//! и какой проход.
//!
//! `MRPG_PERF_GPU=0` — без меток видеокарты: метки и счётчики конвейера в каждом проходе
//! сами стоят видеокарте времени, так видно FPS ровно как в игре без замера.
//! `MRPG_PERF_GPU=ts` — метки времени без счётчиков конвейера.
//!
//! `MRPG_HIDE=people,foliage` — спрятать часть сцены: насколько короче стал кадр без неё, столько
//! она и стоит (что бывает — см. `part_of`).

use bevy::app::MainScheduleOrder;
use bevy::diagnostic::{Diagnostic, DiagnosticPath, DiagnosticsStore, FrameTimeDiagnosticsPlugin};
use bevy::ecs::entity::Entities;
use bevy::ecs::schedule::ScheduleLabel;
use bevy::prelude::*;
use bevy::core_pipeline::core_3d::{AlphaMask3d, Opaque3d, Transparent3d};
use bevy::core_pipeline::prepass::{AlphaMask3dPrepass, Opaque3dPrepass};
use bevy::pbr::{Shadow, Transmissive3d};
use bevy::render::render_phase::{ViewBinnedRenderPhases, ViewSortedRenderPhases};
use bevy::render::renderer::{render_system, RenderGraph, RenderGraphSystems};
use bevy::render::{Render, RenderApp, RenderSystems};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::time::Instant;

/// Включён ли замер.
pub fn enabled() -> bool {
    crate::gpu::perf_flag() || std::env::var_os("MRPG_PERF").is_some_and(|v| v != "0")
}

pub struct PerfLogPlugin;

#[derive(ScheduleLabel, Debug, Clone, PartialEq, Eq, Hash)]
struct AfterPreUpdate;
#[derive(ScheduleLabel, Debug, Clone, PartialEq, Eq, Hash)]
struct AfterUpdate;
#[derive(ScheduleLabel, Debug, Clone, PartialEq, Eq, Hash)]
struct AfterPostUpdate;

/// Отметки времени (мкс от запуска) внутри кадра: основной мир и мир отрисовки.
static T0: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
static MAIN: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];
static RENDER: [AtomicU64; RENDER_PARTS + 1] = [const { AtomicU64::new(0) }; RENDER_PARTS + 1];
const RENDER_PARTS: usize = 5;
const RENDER_NAMES: [&str; RENDER_PARTS] = ["меши/виды", "очередь", "сортировка+подготовка", "запись команд", "уборка"];
/// Главное в «записи команд» — `render_system`: запись проходов всех камер, отправка
/// (`queue.submit`) и показ кадра (снимки экрана и present). Отметки: начало и конец записи
/// проходов, конец отправки, конец `render_system`. Отметки выше стоят
/// внутри наборов, которые в Bevy 0.20 упорядочены слабо, поэтому их границы примерные;
/// эти — точные: упорядочены строго, но только с `render_system` и внутри него.
static SUBMIT: [AtomicU64; SUBMIT_PARTS + 1] = [const { AtomicU64::new(0) }; SUBMIT_PARTS + 1];
const SUBMIT_PARTS: usize = 3;
const SUBMIT_NAMES: [&str; SUBMIT_PARTS] = ["проходы", "отправка", "показ кадра"];
/// Последняя перепись вызовов рисования (мир отрисовки пишет, отчёт читает).
static DRAWS: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());
/// Пора переписать вызовы рисования: сразу после отчёта, пока кадры всё равно не в счёт.
static WANT_DRAWS: AtomicBool = AtomicBool::new(true);

/// Сколько ещё кадров не в счёт: отчёт и перепись вызовов сами стоят десятков миллисекунд, и
/// их рывок попадает в кадр отчёта и (мир отрисовки отстаёт на кадр) в два следующих.
static OWN_FRAMES: AtomicU8 = AtomicU8::new(0);

/// В этом кадре замер делает свою долгую работу (отчёт, перепись мешей или памяти).
pub fn own_work() {
    if enabled() {
        OWN_FRAMES.store(3, Ordering::Relaxed);
    }
}

/// Прошлый кадр задержал сам замер — скорость игры по нему не судить.
pub fn own_frame() -> bool {
    OWN_FRAMES.load(Ordering::Relaxed) > 0
}

/// Обход для снимков (`shot_tour` в client.rs) сам говорит, когда камера стоит на месте. Отчёт раз в 5 с
/// заставал её где придётся, и в нём было понемногу от двух соседних мест.
enum Place {
    /// Обхода нет или он ещё ждёт загрузки: отчёт раз в 5 с.
    Any,
    /// Камера встала: накопленное до этого не в счёт.
    Start,
    /// Копим до конца стоянки. И после неё, пока камера переезжает.
    Stay,
    /// Стоянка кончилась: пора писать отчёт. Внутри — имя места.
    Done(String),
}

static PLACE: std::sync::Mutex<Place> = std::sync::Mutex::new(Place::Any);

fn set_place(place: Place) {
    if enabled() {
        *PLACE.lock().unwrap_or_else(|e| e.into_inner()) = place;
    }
}

/// Со следующего кадра начинается замер нового места обхода.
pub fn place_start() {
    set_place(Place::Start);
}

/// Замер места окончен этим кадром.
pub fn place_done(name: &str) {
    set_place(Place::Done(name.to_string()));
}

/// Кадры мира отрисовки за отчёт, мс: части `RENDER_NAMES`, потом `SUBMIT_NAMES`.
struct RenderFrames {
    count: u32,
    sum: [f32; RENDER_PARTS + SUBMIT_PARTS],
    longest: [f32; RENDER_PARTS + SUBMIT_PARTS],
    /// Каждый кадр по порядку, мс: весь и самая долгая его часть.
    all: Vec<(f32, usize, f32)>,
}

impl RenderFrames {
    const NONE: Self = Self { count: 0, sum: [0.0; _], longest: [0.0; _], all: Vec::new() };
}

static RENDER_FRAMES: std::sync::Mutex<RenderFrames> = std::sync::Mutex::new(RenderFrames::NONE);

/// Сколько прошло (мс) между соседними отметками кадра.
fn laps<const N: usize>(marks: &[AtomicU64]) -> [f32; N] {
    std::array::from_fn(|i| {
        let [a, b] = [i, i + 1].map(|i| marks[i].load(Ordering::Relaxed));
        b.saturating_sub(a) as f32 / 1000.0
    })
}

/// Конец кадра мира отрисовки: последняя отметка и его части — в отчёт.
fn end_render() {
    mark_render(RENDER_PARTS)();
    if own_frame() {
        return;
    }
    let mut frame = [0.0; RENDER_PARTS + SUBMIT_PARTS];
    frame[..RENDER_PARTS].copy_from_slice(&laps::<RENDER_PARTS>(&RENDER));
    frame[RENDER_PARTS..].copy_from_slice(&laps::<SUBMIT_PARTS>(&SUBMIT));
    let whole = |f: &[f32]| f[..RENDER_PARTS].iter().sum::<f32>();
    let mut all = RENDER_FRAMES.lock().unwrap_or_else(|e| e.into_inner());
    all.count += 1;
    all.sum.iter_mut().zip(frame).for_each(|(s, v)| *s += v);
    if whole(&frame) > whole(&all.longest) {
        all.longest = frame;
    }
    let part = (0..RENDER_PARTS).max_by(|a, b| frame[*a].total_cmp(&frame[*b])).unwrap_or(0);
    all.all.push((whole(&frame), part, frame[part]));
}

/// Долгие кадры (в полтора раза дольше обычного): номер по порядку, сколько длился и что о нём скажет `why`. По
/// номерам видно, идут ли они через равные промежутки или только в начале места.
fn slow_frames(what: &str, times: &[f32], why: impl Fn(usize) -> String) -> String {
    let mut sorted = times.to_vec();
    sorted.sort_by(f32::total_cmp);
    let Some(usual) = sorted.get(sorted.len() / 2).copied() else { return String::new() };
    let slow: Vec<usize> = (0..times.len()).filter(|i| times[*i] > usual * 1.5).collect();
    if slow.is_empty() {
        return String::new();
    }
    let mut out = format!("  Долгие кадры, {what} ({} из {}, обычный {usual:.1} мс):", slow.len(), times.len());
    for i in slow.into_iter().take(12) {
        out += &format!("  №{i} {:.1} ({})", times[i], why(i));
    }
    out + "\n"
}

/// Метки видеокарты в проходах (`MRPG_PERF_GPU=0` — без них).
fn gpu_marks() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !std::env::var("MRPG_PERF_GPU").is_ok_and(|v| v.trim() == "0"))
}

/// Среднее за кадр. Среднее Bevy — за раз, когда проход шёл, и проход, который идёт не в каждом
/// кадре (полоски карт неба, дальняя карта теней), выглядел в несколько раз дороже, чем есть.
/// `frames` — проход, который идёт в каждом кадре: по нему видно, сколько кадров прошло.
fn per_frame(d: &Diagnostic, frames: Option<&Diagnostic>) -> Option<f64> {
    let Some(frames) = frames else { return d.average() };
    let since = frames.measurements().next()?.time;
    let sum: f64 = d.measurements().filter(|m| m.time >= since).map(|m| m.value).sum();
    Some(sum / frames.measurements().count() as f64)
}

/// Чем видеокарта занята между проходами и сколько групп привязок собрано заново, строками
/// отчёта (правка Bevy, `vendor/bevy_render`). «От начала до конца» — между первой и последней
/// меткой кадра, «между кадрами» — от последней метки кадра до первой следующего: загрузка
/// данных, показ кадра и ожидание процессора.
fn gpu_gaps_lines() -> String {
    let t = bevy::render::diagnostic::take_gpu_timeline();
    let mut out = String::new();
    if t.frames > 0 {
        let n = t.frames as f64;
        let mut gaps: Vec<_> = t.gaps.iter().map(|((a, b), v)| (a, b, v / n)).collect();
        gaps.sort_by(|a, b| b.2.total_cmp(&a.2));
        let all: f64 = gaps.iter().map(|g| g.2).sum();
        out += &format!("  Видеокарта по меткам: от начала до конца {:.1} мс, между кадрами {:.1}, вне проходов {all:.1}:", t.frame_ms / n, t.between_ms / n);
        for (a, b, v) in gaps.iter().take_while(|g| g.2 >= 0.03) {
            out += &format!("  {a} → {b} {v:.2}");
        }
        out += "\n";
    }
    let b = bevy::render::renderer::take_bind_group_stats();
    if b.frames > 0 {
        let n = b.frames as f64;
        let mut new: Vec<_> = b.created.iter().map(|(name, v)| (name, *v as f64 / n)).collect();
        new.sort_by(|a, b| b.1.total_cmp(&a.1));
        let all: f64 = new.iter().map(|v| v.1).sum();
        out += &format!("  Группы привязок за кадр: из кэша {:.0}, новых {all:.0}:", b.reused as f64 / n);
        for (name, v) in new.iter().take(8) {
            out += &format!("  {name} {v:.1}");
        }
        out += "\n";
    }
    out
}

fn now_us() -> u64 {
    T0.get_or_init(Instant::now).elapsed().as_micros() as u64
}

fn mark_main(i: usize) -> impl FnMut() {
    move || MAIN[i].store(now_us(), Ordering::Relaxed)
}

fn mark_render(i: usize) -> impl FnMut() {
    move || RENDER[i].store(now_us(), Ordering::Relaxed)
}

fn mark_submit(i: usize) -> impl FnMut() {
    move || SUBMIT[i].store(now_us(), Ordering::Relaxed)
}

impl Plugin for PerfLogPlugin {
    fn build(&self, app: &mut App) {
        #[cfg(feature = "prof")]
        app.add_plugins(crate::prof::ProfPlugin);
        if !enabled() {
            return;
        }
        if !app.is_plugin_added::<FrameTimeDiagnosticsPlugin>() {
            app.add_plugins(FrameTimeDiagnosticsPlugin::default());
        }
        if gpu_marks() {
            app.add_plugins(bevy::render::diagnostic::RenderDiagnosticsPlugin);
        }
        app.init_schedule(AfterPreUpdate);
        app.init_schedule(AfterUpdate);
        app.init_schedule(AfterPostUpdate);
        {
            let mut order = app.world_mut().resource_mut::<MainScheduleOrder>();
            order.insert_after(PreUpdate, AfterPreUpdate);
            order.insert_after(Update, AfterUpdate);
            order.insert_after(PostUpdate, AfterPostUpdate);
        }
        app.add_systems(First, mark_main(0))
            .add_systems(AfterPreUpdate, mark_main(1))
            .add_systems(AfterUpdate, mark_main(2))
            .add_systems(AfterPostUpdate, mark_main(3))
            .init_resource::<MeshTriangles>()
            .add_systems(Last, (count_triangles, write_report).chain());
        if let Ok(parts) = std::env::var("MRPG_HIDE") {
            info!("Замер: спрятано {parts}");
            app.insert_resource(HiddenParts(parts.split(',').map(|p| p.trim().to_string()).collect())).add_systems(Last, hide_parts);
        }
        if let Some(render) = app.get_sub_app_mut(RenderApp) {
            render.add_systems(
                Render,
                (
                    mark_render(0).in_set(RenderSystems::ExtractCommands),
                    mark_render(1).in_set(RenderSystems::Queue),
                    mark_render(2).in_set(RenderSystems::PhaseSort),
                    mark_render(3).in_set(RenderSystems::Render),
                    mark_render(4).in_set(RenderSystems::Cleanup),
                    end_render.in_set(RenderSystems::PostCleanup),
                    mark_submit(3).in_set(RenderSystems::Render).after(render_system),
                    count_draws.in_set(RenderSystems::Render).before(render_system),
                ),
            );
            render.add_systems(
                RenderGraph,
                (
                    mark_submit(0).in_set(RenderGraphSystems::Begin),
                    mark_submit(1).after(RenderGraphSystems::Render).before(RenderGraphSystems::Submit),
                    mark_submit(2).in_set(RenderGraphSystems::Finish),
                ),
            );
        }
    }
}

/// Что прятать в замере (`MRPG_HIDE`).
#[derive(Resource)]
struct HiddenParts(Vec<String>);

/// По каким признакам меш относится к части сцены.
type PartMarks = (
    Has<crate::graphics::SkyDome>,
    Has<bevy::mesh::skinning::SkinnedMesh>,
    Has<MeshMaterial3d<crate::vegetation::FoliageMaterial>>,
    Has<MeshMaterial3d<crate::sky::WaterMaterial>>,
    Has<crate::detail_lod::DetailLod>,
    Has<MeshMaterial3d<StandardMaterial>>,
    Has<crate::person_shadow::ShadowStep>,
);

/// Часть сцены: купол неба, люди и звери (всё со скелетом), плитки города для дальних теней, трава
/// и деревья, вода, мелочь уровня, вещи с обычным материалом, остальное — стены, крыши и земля.
fn part_of((sky, skinned, foliage, water, decor, plain, shadow_only): (bool, bool, bool, bool, bool, bool, bool)) -> &'static str {
    match () {
        _ if sky => "sky",
        _ if skinned => "people",
        _ if shadow_only => "tiles",
        _ if foliage => "foliage",
        _ if water => "water",
        _ if decor => "decor",
        _ if plain => "plain",
        _ => "walls",
    }
}

/// Треугольников в меше. Считаем, когда меш появился: ушедший на видеокарту уже не спросить.
#[derive(Resource, Default)]
struct MeshTriangles(std::collections::HashMap<AssetId<Mesh>, u32>);

fn count_triangles(mut events: MessageReader<AssetEvent<Mesh>>, meshes: Res<Assets<Mesh>>, mut triangles: ResMut<MeshTriangles>) {
    for event in events.read() {
        if let AssetEvent::Added { id } | AssetEvent::Modified { id } = event
            && let Some(Ok(Some(indices))) = meshes.get(*id).map(|m| m.try_indices_option())
        {
            triangles.0.insert(*id, indices.len() as u32 / 3);
        }
    }
}

/// Из каких частей сцены складываются треугольники в поле зрения камеры и в картах теней солнца и
/// каких мешей в них больше всего.
#[derive(bevy::ecs::system::SystemParam)]
struct PartCensus<'w, 's> {
    triangles: Res<'w, MeshTriangles>,
    assets: Res<'w, AssetServer>,
    surfaces: Option<Res<'w, Assets<crate::graphics::SurfaceMaterial>>>,
    cams: Query<'w, 's, (Entity, &'static bevy::camera::visibility::VisibleEntities, &'static Camera), With<Camera3d>>,
    sun: Query<'w, 's, &'static bevy::camera::visibility::CascadesVisibleEntities>,
    meshes: Query<'w, 's, CensusMesh>,
}

type CensusMesh = (&'static Mesh3d, Option<&'static Name>, Option<&'static MeshMaterial3d<crate::graphics::SurfaceMaterial>>, &'static GlobalTransform, PartMarks);

/// Сколько мешей и треугольников у чего-нибудь.
type Sums<K> = std::collections::HashMap<K, (usize, u64)>;

/// Меши одного вида (камеры или каскада теней): по частям сцены, по видам мешей и поштучно.
#[derive(Default)]
struct Census {
    parts: Sums<&'static str>,
    kinds: Sums<String>,
    heaviest: Vec<(u64, String, Vec3)>,
}

impl PartCensus<'_, '_> {
    fn add<'a>(&self, census: &mut Census, entities: impl Iterator<Item = &'a Entity>) {
        for (mesh, name, surface, at, marks) in self.meshes.iter_many(entities).flatten() {
            let triangles = u64::from(self.triangles.0.get(&mesh.0.id()).copied().unwrap_or(0));
            // Вид меша: файл модели, имя предмета или, если нет ни того, ни другого, часть
            // сцены и узор поверхности (`params.x` материала).
            let part = part_of(marks);
            let pattern = surface.and_then(|m| self.surfaces.as_ref()?.get(&m.0)).map(|m| m.extension.params.x);
            let kind = match (self.assets.get_path(mesh.0.id()), name, pattern) {
                (Some(path), _, _) => path.to_string(),
                (None, Some(name), _) => name.to_string(),
                (None, None, Some(pattern)) => format!("{part}:{pattern}"),
                _ => part.to_string(),
            };
            census.heaviest.push((triangles, kind.clone(), at.translation()));
            for sum in [census.parts.entry(part).or_default(), census.kinds.entry(kind).or_default()] {
                sum.0 += 1;
                sum.1 += triangles;
            }
        }
    }

    fn line(&self) -> String {
        fn list<K: std::fmt::Display>(sums: Sums<K>, top: usize) -> String {
            let mut sums: Vec<_> = sums.into_iter().collect();
            sums.sort_by_key(|(_, (_, t))| std::cmp::Reverse(*t));
            sums.iter().take(top).map(|(name, (n, t))| format!("  {name} {n} / {:.0}", *t as f32 / 1000.0)).collect()
        }
        let mut seen = Census::default();
        let mut cascades: Vec<Census> = Vec::new();
        for (camera, visible, _) in self.cams.iter().filter(|(_, _, c)| c.is_active) {
            self.add(&mut seen, visible.entities.values().flatten());
            for (i, list) in self.sun.iter().filter_map(|s| s.entities.get(&camera)).flat_map(|l| l.iter().enumerate()) {
                cascades.resize_with(cascades.len().max(i + 1), Census::default);
                self.add(&mut cascades[i], list.entities.iter());
            }
        }
        seen.heaviest.sort_by_key(|(t, ..)| std::cmp::Reverse(*t));
        let single: String = seen.heaviest.iter().take(12).map(|(t, kind, at)| format!("  {kind} {:.0} [{:.0} {:.0} {:.0}]", *t as f32 / 1000.0, at.x, at.y, at.z)).collect();
        let mut out = format!(
            "  В поле зрения камеры, мешей / тыс. треугольников:{}\n  Больше всего треугольников у:{}\n  Самые тяжёлые меши (тыс. треугольников, место):{single}\n",
            list(seen.parts, 9),
            list(seen.kinds, 24)
        );
        for (i, c) in cascades.into_iter().enumerate() {
            out += &format!("  Тени солнца, каскад {i}, мешей / тыс. треугольников:{}  из них{}\n", list(c.parts, 9), list(c.kinds, 14));
        }
        out
    }
}

/// Спрятанное уходит на слой, которого не видят ни камеры, ни светы.
fn hide_parts(mut commands: Commands, hidden: Res<HiddenParts>, added: Query<(Entity, PartMarks), Added<Mesh3d>>) {
    for (entity, marks) in &added {
        if hidden.0.iter().any(|p| p == part_of(marks)) {
            commands.entity(entity).try_insert(bevy::camera::visibility::RenderLayers::layer(31));
        }
    }
}

/// Вызовы рисования одного вида проходов: сколько видов (камера, каскады солнца, грани теней
/// факелов), вызовов (пакет мультивызова — один вызов) и чем пакеты различаются.
macro_rules! binned_census {
    ($phases:expr, $name:expr, $out:expr) => {
        if let Some(phases) = $phases {
            let (mut views, mut calls, mut single) = (0usize, 0usize, 0usize);
            let mut pipes = std::collections::HashSet::new();
            let mut mats = std::collections::HashSet::new();
            let mut slabs = std::collections::HashSet::new();
            for phase in phases.0.values() {
                views += 1;
                calls += phase.multidrawable_meshes.len() + phase.batchable_meshes.len();
                single += phase.unbatchable_meshes.values().map(|u| u.entities.len()).sum::<usize>()
                    + phase.non_mesh_items.values().map(|n| n.entities.len()).sum::<usize>();
                for k in phase.multidrawable_meshes.keys().chain(phase.batchable_meshes.keys().map(|(k, _)| k)) {
                    pipes.insert(k.pipeline);
                    mats.insert(k.material_bind_group_index);
                    slabs.insert(k.slabs.clone());
                }
            }
            if views > 0 {
                $out += &format!("  {} {}/{}", $name, views, calls + single);
                if single > 0 {
                    $out += &format!(" (по одному {single})");
                }
                $out += &format!(" [конв {} мат {} уч {}]", pipes.len(), mats.len(), slabs.len());
            }
        }
    };
}

fn sorted_count<P: bevy::render::render_phase::SortedPhaseItem>(phases: &Option<Res<ViewSortedRenderPhases<P>>>) -> (usize, usize) {
    phases.as_ref().map_or((0, 0), |p| (p.0.len(), p.0.values().map(|ph| ph.items.len()).sum()))
}

/// Раз за отчёт — перепись вызовов рисования (после сортировки, до записи проходов).
#[allow(clippy::too_many_arguments)]
fn count_draws(
    opaque: Option<Res<ViewBinnedRenderPhases<Opaque3d>>>,
    mask: Option<Res<ViewBinnedRenderPhases<AlphaMask3d>>>,
    pre: Option<Res<ViewBinnedRenderPhases<Opaque3dPrepass>>>,
    pre_mask: Option<Res<ViewBinnedRenderPhases<AlphaMask3dPrepass>>>,
    shadow: Option<Res<ViewBinnedRenderPhases<Shadow>>>,
    transmissive: Option<Res<ViewSortedRenderPhases<Transmissive3d>>>,
    transparent: Option<Res<ViewSortedRenderPhases<Transparent3d>>>,
) {
    if !WANT_DRAWS.swap(false, Ordering::Relaxed) {
        return;
    }
    let mut out = String::from("  Вызовы рисования (видов/вызовов):");
    binned_census!(opaque, "основной", out);
    binned_census!(mask, "маска", out);
    binned_census!(pre, "предпроход", out);
    binned_census!(pre_mask, "предпроход-маска", out);
    binned_census!(shadow, "тени", out);
    for (name, (views, items)) in [("пропускание", sorted_count(&transmissive)), ("прозрачное", sorted_count(&transparent))] {
        if views > 0 {
            out += &format!("  {name} {views}/{items}");
        }
    }
    out += "\n";
    *DRAWS.lock().unwrap_or_else(|e| e.into_inner()) = out;
}

/// Сколько разных материалов у видимых мешей, по видам: у каждого материала без общей
/// привязки (bindless) свой набор вызовов в каждом проходе и каждом виде.
#[derive(bevy::ecs::system::SystemParam)]
struct MaterialCensus<'w, 's> {
    standard: Query<'w, 's, (&'static MeshMaterial3d<StandardMaterial>, &'static ViewVisibility)>,
    surface: Query<'w, 's, (&'static MeshMaterial3d<crate::graphics::SurfaceMaterial>, &'static ViewVisibility)>,
    surface_draw: Query<'w, 's, (&'static MeshMaterial3d<crate::surface_table::SurfaceDrawMaterial>, &'static ViewVisibility)>,
    table: Option<Res<'w, crate::surface_table::SurfaceTable>>,
    foliage: Query<'w, 's, (&'static MeshMaterial3d<crate::vegetation::FoliageMaterial>, &'static ViewVisibility)>,
    glass: Query<'w, 's, (&'static MeshMaterial3d<crate::graphics::GlassMaterial>, &'static ViewVisibility)>,
    sea: Query<'w, 's, (&'static MeshMaterial3d<crate::sea_life::SeaLifeMaterial>, &'static ViewVisibility)>,
}

impl MaterialCensus<'_, '_> {
    fn line(&self) -> String {
        fn count<M: Material>(q: &Query<(&MeshMaterial3d<M>, &ViewVisibility)>) -> (usize, usize) {
            let mut all = std::collections::HashSet::new();
            let mut seen = std::collections::HashSet::new();
            for (m, v) in q {
                all.insert(m.0.id());
                if v.get() {
                    seen.insert(m.0.id());
                }
            }
            (seen.len(), all.len())
        }
        let mut out = String::from("  Материалы видимых (из всех):");
        for (name, (seen, all)) in [
            ("стандартные", count(&self.standard)),
            ("поверхности", count(&self.surface)),
            ("поверхности рисуют", count(&self.surface_draw)),
            ("листва", count(&self.foliage)),
            ("стекло", count(&self.glass)),
            ("морские", count(&self.sea)),
        ] {
            out += &format!("  {name} {seen} ({all})");
        }
        if let Some(t) = &self.table {
            let (rows, groups) = t.counts();
            out += &format!("  таблица поверхностей: строк {rows}, материалов видов {groups}");
        }
        out + "\n"
    }
}

/// Накопленное с прошлого отчёта.
#[derive(Default)]
struct Acc {
    secs: f32,
    /// Все кадры, мс: от показа до показа.
    times: Vec<f32>,
    /// Кадры мира по порядку: весь, от начала до начала следующего, и его части, мс. Долгий кадр мира виден на
    /// экране двумя кадрами позже, так что с `times` они не совпадают.
    world: Vec<(f32, [f32; 3])>,
    main: [f32; 3],
    /// Начало прошлого кадра мира (мкс) и его части: сейчас идёт уже следующий.
    prev: (u64, [f32; 3]),
    /// Худший кадр мира, мс, и части в нём.
    worst: (f32, [f32; 3]),
    header: bool,
    dumped: bool,
}

fn path() -> Option<std::path::PathBuf> {
    Some(std::env::current_exe().ok()?.parent()?.join("perf.txt"))
}

#[allow(clippy::too_many_arguments)]
fn write_report(
    time: Res<Time<Real>>,
    mut store: ResMut<DiagnosticsStore>,
    all: &Entities,
    settings: Option<Res<crate::settings::Settings>>,
    clock: Option<Res<crate::world_clock::WorldClock>>,
    meshes: Query<&ViewVisibility, With<Mesh3d>>,
    kinds: Query<(&Mesh3d, Option<&Name>, Option<&ChildOf>, Has<bevy::camera::visibility::VisibilityRange>, Has<bevy::light::NotShadowCaster>)>,
    names: Query<&Name>,
    lights: Query<(&PointLight, &ViewVisibility)>,
    cams: Query<(&GlobalTransform, &Camera), With<Camera3d>>,
    mats: MaterialCensus,
    parts: PartCensus,
    mut acc: Local<Acc>,
) {
    let start = MAIN[0].load(Ordering::Relaxed);
    let (since, parts_of_last) = std::mem::replace(&mut acc.prev, (start, laps(&MAIN)));
    if own_frame() {
        OWN_FRAMES.fetch_sub(1, Ordering::Relaxed);
        return;
    }
    let world = (start.saturating_sub(since) as f32 / 1000.0, parts_of_last);
    if world.0 > acc.worst.0 {
        acc.worst = world;
    }
    acc.secs += time.delta_secs();
    acc.times.push(time.delta_secs() * 1000.0);
    acc.world.push(world);
    acc.main.iter_mut().zip(world.1).for_each(|(s, v)| *s += v);
    let place = {
        let mut place = PLACE.lock().unwrap_or_else(|e| e.into_inner());
        match &*place {
            Place::Any if acc.secs < 5.0 => return,
            Place::Any => String::new(),
            Place::Stay => return,
            Place::Start => {
                *place = Place::Stay;
                *acc = Acc { header: acc.header, dumped: acc.dumped, prev: acc.prev, ..default() };
                *RENDER_FRAMES.lock().unwrap_or_else(|e| e.into_inner()) = RenderFrames::NONE;
                crate::cascade_turns::take_drawn();
                gpu_gaps_lines();
                store.iter_mut().for_each(Diagnostic::clear_history);
                return;
            }
            Place::Done(name) => {
                let name = format!("  {name}");
                *place = Place::Stay;
                name
            }
        }
    };
    let store = &*store;
    let render = std::mem::replace(&mut *RENDER_FRAMES.lock().unwrap_or_else(|e| e.into_inner()), RenderFrames::NONE);
    let render_mean = render.sum.map(|v| v / render.count.max(1) as f32);
    let slow = slow_frames("мир", &acc.world.iter().map(|w| w.0).collect::<Vec<_>>(), |i| {
        let (whole, [before, update, after]) = acc.world[i];
        format!("Update {update:.1}, PostUpdate {after:.1}, ждал {:.1}", whole - before - update - after)
    }) + &slow_frames("отрисовка", &render.all.iter().map(|f| f.0).collect::<Vec<_>>(), |i| {
        let (_, part, ms) = render.all[i];
        format!("{} {ms:.1}", RENDER_NAMES[part])
    });
    acc.times.sort_by(f32::total_cmp);
    let n = acc.times.len() as f32;
    let mut out = String::new();
    if !acc.header {
        acc.header = true;
        let s = settings.as_deref().map_or_else(String::new, |s| format!("тени {}, эффекты {}, дальность {}, вода {}, текстуры {}, масштаб {}%", s.shadows, s.effects, s.draw_distance, s.water, s.textures, crate::settings::render_scale(s)));
        out += &format!("=== Замер FPS — {s}\n");
    }
    if !acc.dumped && time.elapsed_secs() > 60.0 {
        acc.dumped = true;
        // Один раз, когда мир загружен: из чего состоят меши мира (самые частые: меш, имя своё или родителя).
        let mut by: std::collections::HashMap<(AssetId<Mesh>, String), (usize, usize, usize)> = default();
        for (m, name, parent, ranged, no_shadow) in &kinds {
            let label = name.map(|n| n.as_str().to_string()).or_else(|| parent.and_then(|p| names.get(p.parent()).ok()).map(|n| format!("^{}", n.as_str()))).unwrap_or_default();
            let e = by.entry((m.0.id(), label)).or_default();
            e.0 += 1;
            e.1 += ranged as usize;
            e.2 += no_shadow as usize;
        }
        let mut top: Vec<_> = by.into_iter().collect();
        top.sort_by(|a, b| b.1.0.cmp(&a.1.0));
        let mut dump = format!("=== Меши мира: {} разных, всего {}\n", top.len(), kinds.iter().count());
        for ((id, label), (n, ranged, no_shadow)) in top.iter().take(40) {
            dump += &format!("  {n:>7}  {label} {id:?}  (с дальностью {ranged}, без тени {no_shadow})\n");
        }
        out += &dump;
    }
    let (vis_meshes, all_meshes) = (meshes.iter().filter(|v| v.get()).count(), meshes.iter().count());
    let lit: Vec<_> = lights.iter().filter(|(_, v)| v.get()).collect();
    let shadowed = lit.iter().filter(|(l, _)| l.shadow_maps_enabled).count();
    let entities = all.count_spawned();
    let hour = clock.map_or(0.0, |c| c.hour());
    let at = crate::graphics::active_camera(&cams).map(|t| t.translation()).unwrap_or_default();
    out += &format!(
        "t {:.0} с  FPS {:.1}  кадр {:.1} мс (худший {:.0})  час {:.1}  место ({:.0}, {:.0}, {:.0}){place}\n",
        time.elapsed_secs(),
        n / acc.secs,
        acc.secs * 1000.0 / n,
        acc.worst.0,
        hour,
        at.x,
        at.y,
        at.z
    );
    // Ровность: редкие долгие кадры видны глазу рывком, хотя среднего почти не меняют.
    let longer = |ms: f32| acc.times.iter().filter(|t| **t > ms).count();
    out += &format!(
        "  Ровность: 99 % кадров короче {:.1} мс, дольше 16.7 мс — {}, дольше 33 мс — {} из {n:.0}.",
        acc.times[((n - 1.0) * 0.99) as usize],
        longer(16.7),
        longer(33.4)
    );
    let (worst, [a, b, c]) = acc.worst;
    out += &format!("  Худший кадр {worst:.1} мс: PreUpdate {a:.1}  Update {b:.1}  PostUpdate {c:.1}  остальное {:.1}.  Самый долгий кадр отрисовки:", worst - a - b - c);
    for (name, v) in RENDER_NAMES.iter().chain(&SUBMIT_NAMES).zip(render.longest) {
        out += &format!("  {name} {v:.1}");
    }
    out += " мс\n";
    out += &slow;
    out += &format!("  ЦП мир: PreUpdate {:.1}  Update {:.1}  PostUpdate {:.1} мс\n", acc.main[0] / n, acc.main[1] / n, acc.main[2] / n);
    out += "  ЦП отрисовка:";
    for (name, v) in RENDER_NAMES.iter().zip(&render_mean) {
        out += &format!("  {name} {v:.1}");
    }
    out += " мс\n";
    // Долгий показ кадра — процессор ждёт видеокарту (упор в неё); долгие проходы или
    // отправка — работа процессора.
    out += "  Отрисовка по частям:";
    for (name, v) in SUBMIT_NAMES.iter().zip(&render_mean[RENDER_PARTS..]) {
        out += &format!("  {name} {v:.1}");
    }
    out += " мс\n";
    // Проходы видеокарты: верхний уровень (без вложенных), дорогие первыми.
    let frames = store.get(&DiagnosticPath::from_components(["render", "main_opaque_pass_3d", "elapsed_gpu"]));
    let mut gpu: Vec<(String, f64)> = store
        .iter()
        .filter_map(|d| {
            let p = d.path().as_str();
            let name = p.strip_prefix("render/")?.strip_suffix("/elapsed_gpu")?;
            Some((name.to_string(), per_frame(d, frames)?))
        })
        .collect();
    gpu.sort_by(|a, b| b.1.total_cmp(&a.1));
    let total: f64 = gpu.iter().filter(|(n, _)| !n.contains('/')).map(|(_, v)| *v).sum();
    if !gpu_marks() {
        out += "  Видеокарта: метки выключены (MRPG_PERF_GPU=0)";
    }
    out += &format!("  Видеокарта всего ≈ {total:.1} мс:");
    for (name, v) in gpu.iter().take_while(|(_, v)| *v >= 0.02) {
        out += &format!("  {name} {v:.2}");
    }
    out += "\n";
    // Сколько геометрии и точек экрана прошло через проход: по ним видно, во что он упирается.
    let stat = |pass: &str, what: &str| store.get(&DiagnosticPath::from_components(["render", pass, what])).and_then(|d| per_frame(d, frames)).unwrap_or(0.0) / 1000.0;
    out += "  Вершин / треугольников → после отсечения / точек, тыс.:";
    for (name, _) in &gpu {
        let [v, t, clipped, f] = ["vertex_shader_invocations", "clipper_invocations", "clipper_primitives_out", "fragment_shader_invocations"].map(|what| stat(name, what));
        if v + f >= 0.1 {
            out += &format!("  {name} {v:.0} / {t:.0} → {clipped:.0} / {f:.0}");
        }
    }
    out += "\n";
    let [c0, c1, c2, c3] = crate::cascade_turns::take_drawn();
    out += &format!("  Тени солнца, в какой доле кадров рисуется каскад: {c0:.2} {c1:.2} {c2:.2} {c3:.2}\n");
    out += &gpu_gaps_lines();
    let mut cpu: Vec<(String, f64)> = store
        .iter()
        .filter_map(|d| {
            let p = d.path().as_str();
            let name = p.strip_prefix("render/")?.strip_suffix("/elapsed_cpu")?;
            Some((name.to_string(), d.average()?))
        })
        .collect();
    cpu.sort_by(|a, b| b.1.total_cmp(&a.1));
    out += "  Запись проходов (ЦП):";
    for (name, v) in cpu.iter().take(8) {
        out += &format!("  {name} {v:.2}");
    }
    out += "\n";
    out += &format!("  Сущностей {entities:.0}, мешей {all_meshes} (видно {vis_meshes}), светов-точек видно {} (с тенью {shadowed})\n", lit.len());
    out += &DRAWS.lock().unwrap_or_else(|e| e.into_inner());
    out += &mats.line();
    out += &parts.line();
    if let Some(p) = path() {
        use std::io::Write;
        // Не больше ~2 МБ: старое уходит в perf-prev.txt.
        if std::fs::metadata(&p).is_ok_and(|m| m.len() > 2_000_000) {
            let _ = std::fs::rename(&p, p.with_file_name("perf-prev.txt"));
        }
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&p) {
            let _ = f.write_all(out.as_bytes());
        }
    }
    let (header, dumped) = (acc.header, acc.dumped);
    *acc = Acc { header, dumped, prev: acc.prev, ..default() };
    own_work();
    WANT_DRAWS.store(true, Ordering::Relaxed);
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::diagnostic::DiagnosticMeasurement;

    /// Долгие кадры — с номерами по порядку; ровный ряд строки не даёт.
    #[test]
    fn slow_frames_are_numbered() {
        let mut times = vec![10.0; 20];
        (times[7], times[13]) = (16.0, 31.0);
        let text = slow_frames("мир", &times, |i| format!("кадр {i}"));
        assert_eq!(text, "  Долгие кадры, мир (2 из 20, обычный 10.0 мс):  №7 16.0 (кадр 7)  №13 31.0 (кадр 13)\n");
        assert!(slow_frames("мир", &[10.0, 12.0, 11.0], |_| String::new()).is_empty());
        assert!(slow_frames("мир", &[], |_| String::new()).is_empty());
    }

    /// Проход раз в четыре кадра по 2 мс — это полмиллисекунды на кадр, а не две.
    #[test]
    fn a_pass_that_skips_frames_counts_per_frame() {
        let start = std::time::Instant::now();
        let every = |n: u64, value: f64| {
            let mut d = Diagnostic::new(DiagnosticPath::new("x")).with_max_history_length(40);
            for k in (0..200u64).filter(|k| k % n == 0) {
                d.add_measurement(DiagnosticMeasurement { time: start + std::time::Duration::from_millis(k * 16), value });
            }
            d
        };
        let main = every(1, 5.0);
        assert_eq!(per_frame(&main, Some(&main)), Some(5.0));
        assert_eq!(per_frame(&every(4, 2.0), Some(&main)), Some(0.5));
        assert_eq!(per_frame(&every(4, 2.0), None), Some(2.0));
    }
}

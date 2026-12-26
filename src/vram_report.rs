//! Отчёт о видеопамяти: `vram.txt` рядом с exe. Включается вместе с замером FPS (`--perf`,
//! `MRPG_PERF=1`) или отдельно `MRPG_VRAM=1` (`MRPG_VRAM=0` — замер FPS без него: на программном
//! рендере отчёт занимает все кадры). Раз в 5 с пишет:
//!
//! - сколько видеопамяти выделено через wgpu (Vulkan и DX12) и сколько из неё занято;
//! - самые крупные группы выделений по меткам (текстуры, буферы мешей, тени, скины);
//! - текстуры по размеру и формату: сколько их и сколько они весят вместе с мипами;
//! - сколько мешей, картинок и материалов в основном мире;
//! - сколько вариантов шейдеров (конвейеров) собрано и чем они отличаются: каждый вариант
//!   драйвер компилирует отдельно и держит в оперативной памяти;
//! - сколько памяти занимает сам процесс.
//!
//! Так по файлу от игрока видно, куда уходит видеопамять, если игра упирается в её предел.

use bevy::prelude::*;
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::{CachedPipelineState, PipelineCache, PipelineDescriptor};
use bevy::render::renderer::RenderDevice;
use bevy::render::texture::GpuImage;
use bevy::render::{Render, RenderApp, RenderSystems};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// Включён ли отчёт.
pub fn enabled() -> bool {
    std::env::var_os("MRPG_VRAM").map_or_else(crate::perf_log::enabled, |v| v != "0")
}

pub struct VramReportPlugin;

/// Счётчики основного мира для отчёта мира отрисовки.
static MAIN_MESHES: AtomicU64 = AtomicU64::new(0);
static MAIN_VERTS: AtomicU64 = AtomicU64::new(0);
static MAIN_IMAGES: AtomicU64 = AtomicU64::new(0);
static MAIN_MATERIALS: AtomicU64 = AtomicU64::new(0);
static MAIN_ENTITIES: AtomicU64 = AtomicU64::new(0);
/// Байт данных мешей и картинок, которые ещё лежат в основном мире (не отданы видеокарте
/// или нужны и там, и там).
static MAIN_MESH_BYTES: AtomicU64 = AtomicU64::new(0);
static MAIN_IMAGE_BYTES: AtomicU64 = AtomicU64::new(0);
/// Самые крупные картинки, чьи данные лежат в основном мире (путь, флаги, МБ).
static MAIN_IMAGE_TOP: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

impl Plugin for VramReportPlugin {
    fn build(&self, app: &mut App) {
        if !enabled() {
            return;
        }
        app.add_systems(Last, (count_main, mesh_census, image_census));
        if let Some(render) = app.get_sub_app_mut(RenderApp) {
            render.add_systems(Render, report.in_set(RenderSystems::Cleanup));
        }
    }

    fn finish(&self, app: &mut App) {
        if !enabled() {
            return;
        }
        // Отдельный поток: первый кадр, когда всё грузится на видеокарту, может идти долго —
        // отчёт из него нужен именно тогда, а системы мира отрисовки в это время стоят.
        let Some(device) = app.get_sub_app(RenderApp).and_then(|r| r.world().get_resource::<RenderDevice>()).map(|d| d.wgpu_device().clone()) else {
            return;
        };
        let _ = std::thread::Builder::new().name("Отчёт о видеопамяти".into()).spawn(move || watch(device));
    }
}

/// Пишет в `vram.txt`, когда занятая видеопамять заметно меняется (и не реже раза в 10 с).
fn watch(device: wgpu::Device) {
    let t0 = Instant::now();
    let mut last_total = 0u64;
    let mut last_write = Instant::now();
    loop {
        std::thread::sleep(Duration::from_millis(500));
        let Some(r) = device.generate_allocator_report() else { return };
        let grew = r.total_allocated_bytes.abs_diff(last_total) > 256 << 20;
        if !grew && last_write.elapsed() < Duration::from_secs(10) {
            continue;
        }
        last_total = r.total_allocated_bytes;
        last_write = Instant::now();
        let mut out = format!("--- поток, t {:.1} с\n", t0.elapsed().as_secs_f32());
        out += &allocator_summary(&r);
        write(&out);
    }
}

fn allocator_summary(r: &wgpu::AllocatorReport) -> String {
    let mut out = format!(
        "Видеопамять: занято {:.0} МБ, выделено блоками {:.0} МБ, {} выделений в {} блоках\n",
        mb(r.total_allocated_bytes),
        mb(r.total_reserved_bytes),
        r.allocations.len(),
        r.blocks.len()
    );
    // По меткам; безымянные текстуры (картинки из файлов) — ещё и по размеру.
    let mut by: HashMap<String, (u64, u64)> = HashMap::new();
    for a in &r.allocations {
        let name = if a.name.starts_with("Unlabeled") {
            let class = match a.size {
                s if s >= 64 << 20 => "≥64 МБ",
                s if s >= 16 << 20 => "16–64 МБ",
                s if s >= 4 << 20 => "4–16 МБ",
                s if s >= 1 << 20 => "1–4 МБ",
                _ => "<1 МБ",
            };
            format!("{} {class}", a.name)
        } else {
            a.name.clone()
        };
        let e = by.entry(name).or_default();
        e.0 += 1;
        e.1 += a.size;
    }
    let mut top: Vec<_> = by.into_iter().collect();
    top.sort_by(|a, b| b.1.1.cmp(&a.1.1));
    for (name, (n, size)) in top.iter().take(24) {
        out += &format!("  {:>8.1} МБ  {n:>6} шт  {name}\n", mb(*size));
    }
    out
}

fn write(out: &str) {
    if let Some(p) = std::env::current_exe().ok().and_then(|e| Some(e.parent()?.join("vram.txt"))) {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p) {
            let _ = f.write_all(out.as_bytes());
        }
    }
}

fn count_main(world: &mut World, mut last: Local<Option<Instant>>) {
    if last.is_some_and(|t| t.elapsed() < Duration::from_secs(5)) {
        return;
    }
    *last = Some(Instant::now());
    crate::perf_log::own_work();
    if let Some(meshes) = world.get_resource::<Assets<Mesh>>() {
        MAIN_MESHES.store(meshes.len() as u64, Ordering::Relaxed);
        // Меши, уже отданные видеокарте (только мир отрисовки), вершин в основном мире не держат.
        let verts: usize = meshes.iter().filter_map(|(_, m)| m.try_attributes().ok()?.next().map(|(_, v)| v.len())).sum();
        MAIN_VERTS.store(verts as u64, Ordering::Relaxed);
        let bytes: u64 = meshes.iter().filter_map(|(_, m)| mesh_bytes(m)).map(|(b, _)| b).sum();
        MAIN_MESH_BYTES.store(bytes, Ordering::Relaxed);
    }
    if let Some(images) = world.get_resource::<Assets<Image>>() {
        MAIN_IMAGES.store(images.len() as u64, Ordering::Relaxed);
        let bytes: u64 = images.iter().filter_map(|(_, i)| i.data.as_ref()).map(|d| d.len() as u64).sum();
        MAIN_IMAGE_BYTES.store(bytes, Ordering::Relaxed);
        // Кто держит данные в основном мире: по флагам (только основной / оба мира / только
        // видеокарта — тогда это ещё не выгруженное) и самые крупные с путями.
        let server = world.get_resource::<AssetServer>();
        let mut by_usage: HashMap<String, (u64, usize)> = HashMap::new();
        let mut top: Vec<(u64, String)> = Vec::new();
        for (id, img) in images.iter() {
            let Some(d) = img.data.as_ref() else { continue };
            let usage = format!("{:?}", img.asset_usage);
            let e = by_usage.entry(usage.clone()).or_default();
            e.0 += d.len() as u64;
            e.1 += 1;
            let path = server.and_then(|s| s.get_path(id)).map_or_else(|| format!("{id:?}"), |p| p.to_string());
            let size = img.texture_descriptor.size;
            top.push((d.len() as u64, format!("{path} {}×{}×{} {:?} {usage}", size.width, size.height, size.depth_or_array_layers, img.texture_descriptor.format)));
        }
        top.sort_by(|a, b| b.0.cmp(&a.0));
        let mut out = String::new();
        for (usage, (b, n)) in &by_usage {
            out += &format!("  картинки {usage}: {n} шт, {:.0} МБ\n", *b as f64 / 1048576.0);
        }
        for (b, what) in top.iter().take(12) {
            out += &format!("  {:>6.1} МБ  {what}\n", *b as f64 / 1048576.0);
        }
        *MAIN_IMAGE_TOP.lock().unwrap_or_else(|e| e.into_inner()) = out;
    }
    if let Some(m) = world.get_resource::<Assets<StandardMaterial>>() {
        MAIN_MATERIALS.store(m.len() as u64, Ordering::Relaxed);
    }
    MAIN_ENTITIES.store(world.entities().len() as u64, Ordering::Relaxed);
}

/// Перепись мешей: сколько байт уходит на видеокарту и чьи это меши (имя сущности или
/// её родителя, путь в файле модели). Считается в момент добавления меша, пока его данные
/// ещё в основном мире.
#[derive(Default)]
struct Census {
    /// Меш → (байт, вершин, метка).
    meshes: HashMap<AssetId<Mesh>, (u64, u64, String)>,
    dirty: bool,
    last: Option<Instant>,
}

fn mesh_bytes(m: &Mesh) -> Option<(u64, u64)> {
    let verts = m.try_attributes().ok()?.next().map(|(_, v)| v.len())? as u64;
    let stride: u64 = m.try_attributes().ok()?.map(|(a, _)| a.format.size()).sum();
    let idx = match m.try_indices_option().ok()? {
        Some(bevy::mesh::Indices::U16(i)) => i.len() as u64 * 2,
        Some(bevy::mesh::Indices::U32(i)) => i.len() as u64 * 4,
        None => 0,
    };
    let morph = m.get_morph_targets().map_or(0, |t| std::mem::size_of_val(t) as u64);
    Some((verts * stride + idx + morph, verts))
}

#[allow(clippy::type_complexity, clippy::too_many_arguments)]
fn mesh_census(
    mut events: MessageReader<AssetEvent<Mesh>>,
    meshes: Res<Assets<Mesh>>,
    server: Res<AssetServer>,
    users: Query<(Entity, &Mesh3d, Option<&Name>, Option<&ChildOf>)>,
    names: Query<&Name>,
    kinds: Query<(
        Has<MeshMaterial3d<crate::graphics::SurfaceMaterial>>,
        Has<MeshMaterial3d<StandardMaterial>>,
        Has<MeshMaterial3d<crate::vegetation::FoliageMaterial>>,
        Has<crate::level::SwitchVisual>,
        Has<bevy::light::NotShadowCaster>,
        Option<&Visibility>,
        Has<bevy::camera::visibility::VisibilityRange>,
    )>,
    mut census: Local<Census>,
) {
    for ev in events.read() {
        if let AssetEvent::Added { id } = ev {
            if let Some((bytes, verts)) = meshes.get(*id).and_then(mesh_bytes) {
                let label = server.get_path(*id).map(|p| p.to_string()).unwrap_or_default();
                census.meshes.insert(*id, (bytes, verts, label));
                census.dirty = true;
            }
        }
    }
    if !census.dirty || census.last.is_some_and(|t| t.elapsed() < Duration::from_secs(5)) {
        return;
    }
    census.dirty = false;
    census.last = Some(Instant::now());
    crate::perf_log::own_work();
    // Метки сущностей для мешей без пути (созданных в коде).
    let mut owner: HashMap<AssetId<Mesh>, (String, u32)> = HashMap::new();
    for (ent, m, name, parent) in &users {
        let e = owner.entry(m.0.id()).or_insert_with(|| {
            let label = name
                .map(|n| n.as_str().to_string())
                .or_else(|| parent.and_then(|p| names.get(p.parent()).ok()).map(|n| format!("^{}", n.as_str())))
                .unwrap_or_else(|| {
                    let Ok((surface, standard, foliage, switch, no_shadow, vis, ranged)) = kinds.get(ent) else { return "?".into() };
                    let mut l = String::from(if surface { "поверхность" } else if standard { "стандартный" } else if foliage { "листва" } else { "другой материал" });
                    if switch {
                        l += ", переключаемая";
                    }
                    if no_shadow {
                        l += ", без тени";
                    }
                    if vis == Some(&Visibility::Hidden) {
                        l += ", скрыт";
                    }
                    if ranged {
                        l += ", с дальностью";
                    }
                    l
                });
            (label, 0)
        });
        e.1 += 1;
    }
    let mut by: HashMap<String, (u64, u64, u64, u64)> = HashMap::new();
    let mut total = 0u64;
    for (id, (bytes, verts, path)) in &census.meshes {
        if meshes.get(*id).is_none() {
            continue;
        }
        total += bytes;
        let (who, uses) = owner.get(id).cloned().unwrap_or_else(|| ("без сущности".into(), 0));
        let label = if path.is_empty() {
            who
        } else {
            // Путь без номера примитива: models/humans.glb#Mesh12/Primitive0 → models/humans.glb
            path.split('#').next().unwrap_or(path).to_string() + if uses == 0 { " (не используется)" } else { "" }
        };
        let e = by.entry(label).or_default();
        e.0 += 1;
        e.1 += bytes;
        e.2 += verts;
        e.3 += uses as u64;
    }
    let mut top: Vec<_> = by.into_iter().collect();
    top.sort_by(|a, b| b.1.1.cmp(&a.1.1));
    let mut out = format!("=== Меши: {} шт, {:.0} МБ на видеокарте\n", census.meshes.len(), mb(total));
    for (label, (n, bytes, verts, uses)) in top.iter().take(40) {
        out += &format!("  {:>8.1} МБ  {n:>6} мешей  {:>9} вершин  {uses:>6} сущностей  {label}\n", mb(*bytes), verts);
    }
    write(&out);
}

/// Перепись картинок: путь, размер, формат, мипы и кому видна (основной мир / видеокарта).
#[derive(Default)]
struct ImageCensus {
    images: HashMap<AssetId<Image>, (String, u32, u32, u32, String, u32, bool)>,
    dirty: bool,
    last: Option<Instant>,
}

fn image_census(mut events: MessageReader<AssetEvent<Image>>, images: Res<Assets<Image>>, server: Res<AssetServer>, mut census: Local<ImageCensus>) {
    for ev in events.read() {
        let (AssetEvent::Added { id } | AssetEvent::Modified { id }) = ev else { continue };
        let Some(img) = images.get(*id) else { continue };
        let d = &img.texture_descriptor;
        let path = server.get_path(*id).map(|p| p.to_string()).unwrap_or_else(|| "<создана в коде>".into());
        let gpu = img.asset_usage.contains(bevy::asset::RenderAssetUsages::RENDER_WORLD);
        census.images.insert(*id, (path, d.size.width, d.size.height, d.size.depth_or_array_layers, format!("{:?}", d.format), d.mip_level_count, gpu));
        census.dirty = true;
    }
    if !census.dirty || census.last.is_some_and(|t| t.elapsed() < Duration::from_secs(5)) {
        return;
    }
    census.dirty = false;
    census.last = Some(Instant::now());
    crate::perf_log::own_work();
    // Группы: (папка, размер, формат, мипы, на видеокарте ли).
    let mut by: HashMap<String, (u32, u64)> = HashMap::new();
    for (path, w, h, l, f, mips, gpu) in census.images.values() {
        let folder = path.rsplit_once('/').map_or(path.as_str(), |(a, _)| a);
        let folder = folder.split('#').next().unwrap_or(folder);
        let key = format!("{folder}  {w}×{h}×{l} {f} m{mips}{}", if *gpu { "" } else { " (ещё не на видеокарте)" });
        let e = by.entry(key).or_default();
        e.0 += 1;
        let px = *w as u64 * *h as u64 * *l as u64;
        e.1 += px;
    }
    let mut top: Vec<_> = by.into_iter().collect();
    top.sort_by(|a, b| b.1.1.cmp(&a.1.1));
    let mut out = format!("=== Картинки основного мира: {} шт\n", census.images.len());
    for (key, (n, px)) in top.iter().take(40) {
        out += &format!("  {n:>5} шт  {:>7.1} Мпикс  {key}\n", *px as f64 / 1.0e6);
    }
    write(&out);
}

/// Байт в текстуре со всеми мипами и слоями.
pub fn texture_bytes(img: &GpuImage) -> u64 {
    let d = &img.texture_descriptor;
    let (bw, bh) = d.format.block_dimensions();
    let block = d.format.block_copy_size(None).unwrap_or(4) as u64;
    let layers = d.size.depth_or_array_layers.max(1) as u64;
    let mut total = 0u64;
    for l in 0..d.mip_level_count.max(1) {
        let w = (d.size.width >> l).max(1);
        let h = (d.size.height >> l).max(1);
        let depth = if d.dimension == bevy::render::render_resource::TextureDimension::D3 { (layers >> l).max(1) } else { layers };
        total += w.div_ceil(bw) as u64 * h.div_ceil(bh) as u64 * block * depth;
    }
    total * d.sample_count.max(1) as u64
}

fn mb(b: u64) -> f64 {
    b as f64 / (1024.0 * 1024.0)
}

fn report(device: Res<RenderDevice>, images: Res<RenderAssets<GpuImage>>, pipelines: Res<PipelineCache>, mut last: Local<Option<Instant>>, mut started: Local<Option<Instant>>) {
    let t0 = *started.get_or_insert_with(Instant::now);
    if last.is_some_and(|t| t.elapsed() < Duration::from_secs(5)) {
        return;
    }
    *last = Some(Instant::now());
    crate::perf_log::own_work();
    let mut out = format!("=== кадр, t {:.0} с\n", t0.elapsed().as_secs_f32());
    if let Some(r) = device.wgpu_device().generate_allocator_report() {
        out += &allocator_summary(&r);
    } else {
        out += "Видеопамять: отчёт недоступен на этом бэкенде\n";
    }
    let mut by: HashMap<(u32, u32, u32, String), (u64, u64)> = HashMap::new();
    let mut total = 0u64;
    for (_, img) in images.iter() {
        let d = &img.texture_descriptor;
        let bytes = texture_bytes(img);
        total += bytes;
        let e = by.entry((d.size.width, d.size.height, d.size.depth_or_array_layers, format!("{:?} m{}", d.format, d.mip_level_count))).or_default();
        e.0 += 1;
        e.1 += bytes;
    }
    out += &format!("Картинки (GpuImage): {} шт, {:.0} МБ\n", images.iter().count(), mb(total));
    let mut top: Vec<_> = by.into_iter().collect();
    top.sort_by(|a, b| b.1.1.cmp(&a.1.1));
    for ((w, h, l, f), (n, size)) in top.iter().take(14) {
        out += &format!("  {:>8.1} МБ  {n:>5} шт  {w}×{h}×{l} {f}\n", mb(*size));
    }
    let (n, resident, full) = crate::tex_stream::stats();
    if n > 0 {
        out += &format!("Подгрузка текстур моделей: {n} шт, в видеокарте {:.0} МБ из {:.0} МБ полных\n", mb(resident), mb(full));
    }
    out += &format!(
        "Основной мир: сущностей {}, мешей {} ({} вершин), картинок {}, материалов {}\n",
        MAIN_ENTITIES.load(Ordering::Relaxed),
        MAIN_MESHES.load(Ordering::Relaxed),
        MAIN_VERTS.load(Ordering::Relaxed),
        MAIN_IMAGES.load(Ordering::Relaxed),
        MAIN_MATERIALS.load(Ordering::Relaxed)
    );
    out += &format!(
        "Данные в основном мире: мешей {:.0} МБ, картинок {:.0} МБ\n",
        mb(MAIN_MESH_BYTES.load(Ordering::Relaxed)),
        mb(MAIN_IMAGE_BYTES.load(Ordering::Relaxed))
    );
    out += &MAIN_IMAGE_TOP.lock().unwrap_or_else(|e| e.into_inner());
    out += &process_memory();
    out += &heap_summary();
    out += &counters_summary(device.wgpu_device());
    out += &pipeline_summary(&pipelines);
    write(&out);
    timeline(t0.elapsed().as_secs_f32(), device.wgpu_device(), &pipelines);
}

/// Живая куча Rust по размерам кусков.
fn heap_summary() -> String {
    if !crate::alloc_stats::enabled() {
        return String::new();
    }
    let snap = crate::alloc_stats::snapshot();
    let total: i64 = snap.iter().map(|c| c.0).sum();
    let mut out = format!("Куча игры (Rust): живых {:.0} МБ;", total as f64 / (1024.0 * 1024.0));
    for (c, (bytes, n)) in snap.iter().enumerate() {
        out += &format!(" {} — {:.0} МБ ({n} шт);", crate::alloc_stats::class_name(c), *bytes as f64 / (1024.0 * 1024.0));
    }
    out + "\n"
}

/// Счётчики объектов wgpu: сколько буферов, текстур, групп привязок, конвейеров у драйвера.
fn counters_summary(device: &wgpu::Device) -> String {
    let c = device.get_internal_counters().hal;
    format!(
        "Объекты драйвера: буферов {} ({:.0} МБ), текстур {} ({:.0} МБ), видов {}, групп привязок {}, конвейеров {}+{}, \
         кодировщиков команд {}, модулей шейдеров {}, выделений памяти {}\n",
        c.buffers.read(),
        c.buffer_memory.read() as f64 / (1024.0 * 1024.0),
        c.textures.read(),
        c.texture_memory.read() as f64 / (1024.0 * 1024.0),
        c.texture_views.read(),
        c.bind_groups.read(),
        c.render_pipelines.read(),
        c.compute_pipelines.read(),
        c.command_encoders.read(),
        c.shader_modules.read(),
        c.memory_allocations.read()
    )
}

/// Короткая строка раз в 5 с в `mem.txt`: по ней видно, что растёт вместе с памятью процесса.
fn timeline(t: f32, device: &wgpu::Device, pipelines: &PipelineCache) {
    let path = std::env::current_exe().ok().and_then(|e| Some(e.parent()?.join("mem.txt")));
    let Some(path) = path else { return };
    let first = !path.exists();
    let m = crate::mem_stats::process();
    let heap: i64 = crate::alloc_stats::snapshot().iter().map(|c| c.0).sum();
    let c = device.get_internal_counters().hal;
    let (n_ok, n_wait) = pipelines.pipelines().fold((0, 0), |(ok, w), p| match p.state {
        CachedPipelineState::Ok(_) => (ok + 1, w),
        _ => (ok, w + 1),
    });
    let gpu = device.generate_allocator_report().map_or(0, |r| r.total_allocated_bytes);
    let mut line = String::new();
    if first {
        line += "t_с\tрабочий_МБ\tчастная_МБ\tкуча_МБ\tвидеопамять_МБ\tбуферов\tбуфер_МБ\tтекстур\tтекстур_МБ\tвидов\tгрупп_привязок\t\
                 конвейеров\tв_работе\tкодировщиков\tвыделений\tсущностей\tмеши_осн_МБ\tкартинки_осн_МБ\tподгрузка_МБ\n";
    }
    line += &format!(
        "{t:.0}\t{:.0}\t{:.0}\t{:.0}\t{:.0}\t{}\t{:.0}\t{}\t{:.0}\t{}\t{}\t{n_ok}\t{n_wait}\t{}\t{}\t{}\t{:.0}\t{:.0}\t{:.0}\n",
        m.as_ref().map_or(0.0, |m| mb(m.working_set)),
        m.as_ref().map_or(0.0, |m| mb(m.private)),
        heap as f64 / (1024.0 * 1024.0),
        mb(gpu),
        c.buffers.read(),
        c.buffer_memory.read() as f64 / (1024.0 * 1024.0),
        c.textures.read(),
        c.texture_memory.read() as f64 / (1024.0 * 1024.0),
        c.texture_views.read(),
        c.bind_groups.read(),
        c.command_encoders.read(),
        c.memory_allocations.read(),
        MAIN_ENTITIES.load(Ordering::Relaxed),
        mb(MAIN_MESH_BYTES.load(Ordering::Relaxed)),
        mb(MAIN_IMAGE_BYTES.load(Ordering::Relaxed)),
        mb(crate::tex_stream::stats().1),
    );
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = f.write_all(line.as_bytes());
    }
}

/// Память процесса: рабочий набор и частная (выделенная) память.
fn process_memory() -> String {
    match crate::mem_stats::process() {
        Some(m) => format!("Процесс: рабочий набор {:.0} МБ, частная память {:.0} МБ\n", mb(m.working_set), mb(m.private)),
        None => String::new(),
    }
}

/// Варианты шейдеров: сколько собрано и в работе, по меткам, и какие определения их делят.
fn pipeline_summary(cache: &PipelineCache) -> String {
    let (mut ok, mut waiting, mut failed) = (0u32, 0u32, 0u32);
    let mut by_label: HashMap<String, u32> = HashMap::new();
    let mut defs: HashMap<String, u32> = HashMap::new();
    let mut render = 0u32;
    for p in cache.pipelines() {
        match &p.state {
            CachedPipelineState::Ok(_) => ok += 1,
            CachedPipelineState::Err(_) => failed += 1,
            _ => waiting += 1,
        }
        let PipelineDescriptor::RenderPipelineDescriptor(d) = &p.descriptor else { continue };
        render += 1;
        let shader = |h: &Handle<Shader>| h.path().map(|p| p.to_string()).unwrap_or_else(|| format!("{:?}", h.id()));
        let frag = d.fragment.as_ref().map_or_else(|| "без фрагментного".to_string(), |f| shader(&f.shader));
        let attrs: usize = d.vertex.buffers.iter().map(|b| b.attributes.len()).sum();
        let label = d.label.as_deref().unwrap_or("?");
        *by_label.entry(format!("{label} | {frag} | атрибутов {attrs}")).or_default() += 1;
        let frag_defs = d.fragment.iter().flat_map(|f| f.shader_defs.iter());
        let mut seen = std::collections::HashSet::new();
        for def in d.vertex.shader_defs.iter().chain(frag_defs) {
            let name = match def {
                bevy::shader::ShaderDefVal::Bool(n, v) => format!("{n}={v}"),
                bevy::shader::ShaderDefVal::Int(n, v) => format!("{n}={v}"),
                bevy::shader::ShaderDefVal::UInt(n, v) => format!("{n}={v}"),
            };
            if seen.insert(name.clone()) {
                *defs.entry(name).or_default() += 1;
            }
        }
    }
    let mut out = format!("Конвейеры (варианты шейдеров): готово {ok}, в работе {waiting}, с ошибкой {failed}; для отрисовки {render}\n");
    let mut top: Vec<_> = by_label.into_iter().collect();
    top.sort_by(|a, b| b.1.cmp(&a.1));
    for (label, n) in top.iter().take(30) {
        out += &format!("  {n:>5}  {label}\n");
    }
    // Определения, которые есть не у всех: они и множат варианты.
    let mut split: Vec<_> = defs.into_iter().filter(|(_, n)| *n < render).collect();
    split.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    out += "  определения (сколько вариантов с ним):";
    for (name, n) in split.iter().take(80) {
        out += &format!(" {name}:{n}");
    }
    out += "\n";
    out
}

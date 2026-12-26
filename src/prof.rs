//! Профилировщик для замеров на ПК (сборка `cargo build --release --features prof`, в релиз не
//! входит).
//!
//! С `bevy/trace` Bevy открывает «спан» на каждую систему, параллельный проход запроса и шаг
//! рендера. Слой ниже складывает собственное время каждого спана (без вложенных) по всем потокам
//! и раз в 10 с дописывает в `prof.txt` рядом с exe самые дорогие за эти 10 с: мс на кадр,
//! сколько раз за кадр, худший раз. Кадр — один проход рендера клиента.
//!
//! Под общим списком — загрузка по потокам (мс работы на кадр) и отдельно самое дорогое на
//! главном потоке и потоке рендера: кадр не короче самого занятого из них. Затем системы и
//! расписания по полному времени (с вложенными): сколько длится каждая от начала до конца.
//!
//! В конце окна — цепочки: из чего складывается длина каждого расписания (см. [`chains`]). Системы
//! идут сразу в нескольких потоках, и ускорять есть смысл только те, которых ждут остальные.
//! Перед ними — сколько мешей, картинок и материалов правится за кадр: стоит правиться хоть одному,
//! и Bevy ищет в таблице правок меш (материал) каждой сущности сцены.

use bevy::ecs::schedule::Schedules;
use bevy::log::tracing::{field::Field, field::Visit, span, Subscriber};
use bevy::log::tracing_subscriber::{layer::Context, registry::LookupSpan, Layer};
use bevy::prelude::*;
use bevy::render::{ExtractSchedule, Render, RenderApp};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

/// Окно замера, с.
const WINDOW_SECS: u64 = 10;
/// Строк в окне.
const TOP: usize = 90;
/// Строк для главного потока и потока рендера.
const TOP_THREAD: usize = 15;
/// Строк в списке по полному времени.
const TOP_TOTAL: usize = 25;
/// Строк в цепочке расписания.
const TOP_CHAIN: usize = 18;
/// Когда записывать каждый спан для цепочек: сколько миллисекунд до конца окна.
const RECORD: std::ops::Range<u64> = 3000..5000;
/// Расписания, у которых разбирается цепочка.
const CHAINS: [&str; 9] = ["First", "PreUpdate", "Update", "PostUpdate", "Last", "ExtractSchedule", "Render", "Core3d", "Core2d"];
/// Спан, по которому считаются кадры.
const FRAME_KEY: &str = "system bevy_render::renderer::render_system";

#[derive(Default, Clone, Copy)]
struct Stat {
    count: u64,
    own_ns: u64,
    total_ns: u64,
    worst_ns: u64,
}

type Stats = Arc<Mutex<Vec<Stat>>>;

/// Записанный спан: номер имени, начало и конец (нс от старта).
type Rec = (usize, u64, u64);
type Recs = Arc<Mutex<Vec<Rec>>>;

struct Global {
    /// Имя спана → номер, и обратно.
    keys: Mutex<(HashMap<String, usize>, Vec<String>)>,
    /// Счётчики каждого потока с его именем (поток пишет только в свои — без борьбы за замок).
    threads: Mutex<Vec<(String, Stats, Recs)>>,
    /// Спан системы («system имя») → в каких расписаниях она стоит.
    homes: Mutex<HashMap<String, Vec<String>>>,
    /// Вид ресурса → в скольких кадрах окна его правили и сколько всего правок.
    edits: Mutex<HashMap<&'static str, (u64, u64)>>,
    start: Instant,
    next_dump_ms: AtomicU64,
    written: AtomicU64,
}

fn global() -> &'static Global {
    static G: OnceLock<Global> = OnceLock::new();
    G.get_or_init(|| Global {
        keys: Mutex::default(),
        threads: Mutex::default(),
        homes: Mutex::default(),
        edits: Mutex::default(),
        start: Instant::now(),
        next_dump_ms: AtomicU64::new(WINDOW_SECS * 1000),
        written: AtomicU64::new(0),
    })
}

/// Номер имени спана — в расширениях спана.
struct Key(usize);

/// Открытый спан потока: номер имени, начало, время вложенных.
type Open = (usize, Instant, u64);

thread_local! {
    static LOCAL: RefCell<Option<(Stats, Vec<Open>, Recs)>> = const { RefCell::new(None) };
}

/// Запоминает, какая система в каком расписании: в самом спане системы этого нет.
pub struct ProfPlugin;

impl Plugin for ProfPlugin {
    fn build(&self, app: &mut App) {
        // Идущее расписание из списка на время вынуто, поэтому смотрим из двух разных.
        app.add_systems(PreUpdate, note_schedules).add_systems(Last, note_schedules);
        app.add_systems(
            Last,
            (
                count_edits::<Mesh>,
                count_edits::<Image>,
                count_edits::<StandardMaterial>,
                count_edits::<crate::graphics::SurfaceMaterial>,
                count_edits::<crate::surface_table::SurfaceDrawMaterial>,
                count_edits::<crate::vegetation::FoliageMaterial>,
                count_edits::<crate::torch::TorchFireMaterial>,
                count_edits::<crate::sky::WaterMaterial>,
                count_edits::<crate::graphics::SkyMaterial>,
                count_edits::<crate::smoke::SmokeMaterial>,
            ),
        );
        if let Some(render) = app.get_sub_app_mut(RenderApp) {
            render.add_systems(ExtractSchedule, note_schedules).add_systems(Render, note_schedules);
        }
    }
}

fn count_edits<A: Asset>(mut events: MessageReader<AssetEvent<A>>) {
    let n = events.read().filter(|e| matches!(e, AssetEvent::Added { .. } | AssetEvent::Modified { .. })).count() as u64;
    if n > 0 {
        let mut edits = global().edits.lock().unwrap();
        let e = edits.entry(std::any::type_name::<A>()).or_default();
        e.0 += 1;
        e.1 += n;
    }
}

fn note_schedules(schedules: Res<Schedules>, mut frames: Local<u32>) {
    *frames += 1;
    // Не с первого кадра: расписания собираются, когда идут впервые.
    if *frames != 10 {
        return;
    }
    let mut homes = global().homes.lock().unwrap();
    for (label, schedule) in schedules.iter() {
        let Ok(systems) = schedule.systems() else { continue };
        for (_, system) in systems {
            let list = homes.entry(format!("system {}", system.name())).or_default();
            let label = format!("{label:?}");
            if !list.contains(&label) {
                list.push(label);
            }
        }
    }
}

fn intern(key: String) -> usize {
    let mut k = global().keys.lock().unwrap();
    if let Some(&i) = k.0.get(&key) {
        return i;
    }
    let i = k.1.len();
    k.1.push(key.clone());
    k.0.insert(key, i);
    i
}

/// Поля, по которым спаны различаются: имя системы, запрос и фильтр параллельного прохода.
#[derive(Default)]
struct Fields(String);

impl Fields {
    fn push(&mut self, field: &str, v: &str) {
        if matches!(field, "name" | "system" | "query" | "filter") {
            self.0.push(' ');
            if field != "name" && field != "system" {
                self.0.push_str(field);
                self.0.push('=');
            }
            self.0.push_str(v);
        }
    }
}

impl Visit for Fields {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.push(field.name(), value);
    }
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.push(field.name(), &format!("{value:?}"));
    }
}

pub struct ProfLayer;

impl<S: Subscriber + for<'a> LookupSpan<'a>> Layer<S> for ProfLayer {
    fn on_new_span(&self, attrs: &span::Attributes<'_>, id: &span::Id, ctx: Context<'_, S>) {
        let mut f = Fields::default();
        attrs.record(&mut f);
        let name = attrs.metadata().name();
        let mut key = format!("{name}{}", f.0);
        // Мелкие частые участки wgpu (запись в буфер, промежуточный буфер) — по тому, кто их
        // вызвал: так видно, какая система шлёт видеокарте сотни мелких записей за кадр.
        if matches!(
            name,
            "Queue::write_buffer" | "Queue::write_texture" | "Queue::write_staging_buffer" | "Device::create_bind_group" | "Device::create_buffer"
        )
            && let Some(parent) = ctx.span(id).and_then(|s| s.parent())
            && let Some(k) = parent.extensions().get::<Key>().map(|k| k.0)
        {
            let parent = global().keys.lock().unwrap().1[k].clone();
            key = format!("{key} ← {parent}");
        }
        let i = intern(key);
        if let Some(span) = ctx.span(id) {
            span.extensions_mut().insert(Key(i));
        }
    }

    fn on_enter(&self, id: &span::Id, ctx: Context<'_, S>) {
        let Some(i) = ctx.span(id).and_then(|s| s.extensions().get::<Key>().map(|k| k.0)) else { return };
        LOCAL.with(|l| {
            let mut l = l.borrow_mut();
            let (_, open, _) = l.get_or_insert_with(|| {
                let stats: Stats = Arc::default();
                let recs: Recs = Arc::default();
                let name = std::thread::current().name().unwrap_or("?").to_string();
                global().threads.lock().unwrap().push((name, stats.clone(), recs.clone()));
                (stats, Vec::new(), recs)
            });
            open.push((i, Instant::now(), 0));
        });
    }

    fn on_exit(&self, id: &span::Id, ctx: Context<'_, S>) {
        let now = Instant::now();
        let Some(i) = ctx.span(id).and_then(|s| s.extensions().get::<Key>().map(|k| k.0)) else { return };
        let g = global();
        let ms = now.duration_since(g.start).as_millis() as u64;
        let due = g.next_dump_ms.load(Ordering::Relaxed);
        LOCAL.with(|l| {
            let mut l = l.borrow_mut();
            let Some((stats, open, recs)) = l.as_mut() else { return };
            // Спаны закрываются в обратном порядке; если нет — ищем свой ближе к вершине.
            let Some(at) = open.iter().rposition(|o| o.0 == i) else { return };
            let (_, t0, inner) = open.remove(at);
            let total = now.duration_since(t0).as_nanos() as u64;
            if at > 0 {
                open[at - 1].2 += total;
            }
            let mut s = stats.lock().unwrap();
            if s.len() <= i {
                s.resize(i + 1, Stat::default());
            }
            let st = &mut s[i];
            st.count += 1;
            st.own_ns += total.saturating_sub(inner);
            st.total_ns += total;
            st.worst_ns = st.worst_ns.max(total);
            if RECORD.contains(&due.saturating_sub(ms)) {
                let t1 = now.duration_since(g.start).as_nanos() as u64;
                recs.lock().unwrap().push((i, t1.saturating_sub(total), t1));
            }
        });
        if ms >= due && g.next_dump_ms.compare_exchange(due, ms + WINDOW_SECS * 1000, Ordering::AcqRel, Ordering::Relaxed).is_ok() {
            // Сводка пишется десятки миллисекунд: в своём потоке она не растягивает спан, который её застал.
            let _ = std::thread::Builder::new().name("prof".into()).spawn(move || dump(ms));
        }
    }
}

/// Пул потоков без номера: «Compute Task Pool (3)» → «Compute Task Pool».
fn group(name: &str) -> &str {
    match name.rfind(" (") {
        Some(at) if name.ends_with(')') => &name[..at],
        _ => name,
    }
}

/// Строка таблицы: мс на кадр (своё и всего), раз на кадр, худший раз, имя.
fn row(keys: &[String], i: usize, s: &Stat, n: f64) -> String {
    let mut name = keys[i].clone();
    if name.chars().count() > 200 {
        name = name.chars().take(200).collect::<String>() + "…";
    }
    format!(
        "  {:>11.2}  {:>13.2}  {:>8.1}  {:>9.1}  {name}\n",
        s.own_ns as f64 / 1e6 / n,
        s.total_ns as f64 / 1e6 / n,
        s.count as f64 / n,
        s.worst_ns as f64 / 1e6
    )
}

fn add(sum: &mut Vec<Stat>, s: &[Stat]) {
    if sum.len() < s.len() {
        sum.resize(s.len(), Stat::default());
    }
    for (a, b) in sum.iter_mut().zip(s.iter()) {
        a.count += b.count;
        a.own_ns += b.own_ns;
        a.total_ns += b.total_ns;
        a.worst_ns = a.worst_ns.max(b.worst_ns);
    }
}

fn sorted(stats: &[Stat], by: impl Fn(&Stat) -> u64) -> Vec<(usize, Stat)> {
    let mut rows: Vec<(usize, Stat)> = stats.iter().copied().enumerate().filter(|(_, s)| s.count > 0).collect();
    rows.sort_by_key(|r| std::cmp::Reverse(by(&r.1)));
    rows
}

/// Из чего складывается длина расписаний. От конца расписания идём назад: какая его система
/// кончилась последней перед тем, как началась следующая (или кончилось само расписание), потом
/// какая — перед ней, и так до начала. Эти системы и промежутки между ними (запуск, ожидание
/// свободного потока, отложенные команды) вместе и есть время расписания; остальные успевают рядом
/// и на него не влияют.
fn chains(keys: &[String], recs: &[(String, Vec<Rec>)]) -> String {
    let homes = global().homes.lock().unwrap();
    let frames = recs.iter().flat_map(|(_, r)| r).filter(|r| keys[r.0] == FRAME_KEY).count().max(1) as f64;
    let mut out = String::new();
    for label in CHAINS {
        let span = format!("schedule {label}");
        // Сервер в том же процессе ведёт свои расписания с теми же именами — он не в счёт.
        let runs: Vec<Rec> = recs.iter().filter(|(t, _)| t == "main" || t == "Render thread").flat_map(|(_, r)| r).filter(|r| keys[r.0] == span).copied().collect();
        if runs.is_empty() {
            continue;
        }
        let ours: Vec<bool> = keys.iter().map(|k| homes.get(k).is_some_and(|h| h.iter().any(|l| l == label))).collect();
        let mut systems: Vec<Rec> = recs.iter().filter(|(t, _)| t != "server").flat_map(|(_, r)| r).filter(|r| ours[r.0]).copied().collect();
        systems.sort_by_key(|r| r.2);
        // Имя → (мс в цепочке, промежуток перед следующим, раз).
        let mut sum: HashMap<usize, (u64, u64, u64)> = HashMap::new();
        let (mut whole, mut gaps) = (0, 0);
        for &(_, start, end) in &runs {
            whole += end - start;
            let mut at = end;
            for r in systems[..systems.partition_point(|r| r.2 <= end)].iter().rev() {
                if r.2 > at {
                    continue;
                }
                if r.1 < start {
                    break;
                }
                let e = sum.entry(r.0).or_default();
                e.0 += r.2 - r.1;
                e.1 += at - r.2;
                e.2 += 1;
                gaps += at - r.2;
                at = r.1;
            }
            gaps += at.saturating_sub(start);
        }
        let ms = |ns: u64| ns as f64 / 1e6 / frames;
        out += &format!("  -- цепочка {label}: {:.2} мс на кадр ({:.1} раз), промежутки {:.2}; мс, промежуток после, раз:\n", ms(whole), runs.len() as f64 / frames, ms(gaps));
        let mut rows: Vec<_> = sum.into_iter().collect();
        rows.sort_by_key(|(_, (own, gap, _))| std::cmp::Reverse(own + gap));
        for (i, (own, gap, count)) in rows.into_iter().take(TOP_CHAIN) {
            let name: String = keys[i].trim_start_matches("system ").chars().take(150).collect();
            out += &format!("  {:>11.2}  {:>13.2}  {:>8.1}  {name}\n", ms(own), ms(gap), count as f64 / frames);
        }
    }
    out
}

/// Сводка окна: собирает счётчики всех потоков, обнуляет их и дописывает в `prof.txt`.
fn dump(ms: u64) {
    let g = global();
    let mut sum: Vec<Stat> = Vec::new();
    // Поток → (имя, его счётчики за окно); пулы потом складываются по имени без номера.
    let mut per_thread: Vec<(String, Vec<Stat>)> = Vec::new();
    let mut recs: Vec<(String, Vec<Rec>)> = Vec::new();
    for (name, t, r) in g.threads.lock().unwrap().iter() {
        recs.push((name.clone(), std::mem::take(&mut *r.lock().unwrap())));
        let mut s = t.lock().unwrap();
        add(&mut sum, &s);
        per_thread.push((name.clone(), s.clone()));
        s.iter_mut().for_each(|x| *x = Stat::default());
    }
    let keys = g.keys.lock().unwrap().1.clone();
    let frames = keys.iter().position(|k| k == FRAME_KEY).and_then(|i| sum.get(i)).map_or(0, |s| s.count);
    let n = frames.max(1) as f64;
    let rows = sorted(&sum, |s| s.own_ns);
    let busy: u64 = rows.iter().map(|r| r.1.own_ns).sum();
    let secs = ms as f64 / 1000.0;
    let mut out = format!(
        "=== t {:.0}–{:.0} с: кадров {frames} ({:.1} FPS), занято ядер в среднем {:.2}\n  своё мс/кадр  всего мс/кадр  раз/кадр  худший мс  спан\n",
        secs - WINDOW_SECS as f64,
        secs,
        frames as f64 / WINDOW_SECS as f64,
        busy as f64 / 1e9 / WINDOW_SECS as f64,
    );
    for (i, s) in rows.iter().take(TOP) {
        out += &row(&keys, *i, s, n);
    }
    // Загрузка по потокам: своё время всех спанов потока (для главного потока и рендера — и
    // ожидание внутри расписания: оно тоже «спан расписания»).
    let mut groups: Vec<(String, usize, u64)> = Vec::new();
    for (name, s) in &per_thread {
        let own: u64 = s.iter().map(|x| x.own_ns).sum();
        let gname = group(name).to_string();
        match groups.iter_mut().find(|g| g.0 == gname) {
            Some(g) => {
                g.1 += 1;
                g.2 += own;
            }
            None => groups.push((gname, 1, own)),
        }
    }
    groups.sort_by_key(|g| std::cmp::Reverse(g.2));
    out += "  Потоки, мс работы на кадр:";
    for (name, k, own) in &groups {
        let k = if *k > 1 { format!(" ×{k}") } else { String::new() };
        out += &format!("  {name}{k} {:.1};", *own as f64 / 1e6 / n);
    }
    out += "\n";
    for wanted in ["main", "Render thread"] {
        let mut mine: Vec<Stat> = Vec::new();
        for (name, s) in &per_thread {
            if name == wanted {
                add(&mut mine, s);
            }
        }
        if mine.is_empty() {
            continue;
        }
        out += &format!("  -- поток «{wanted}», своё время:\n");
        for (i, s) in sorted(&mine, |s| s.own_ns).iter().take(TOP_THREAD) {
            out += &row(&keys, *i, s, n);
        }
    }
    // Кто шлёт видеокарте мелкие записи и создаёт группы привязок — все вызывающие, по числу за кадр.
    let callers: Vec<(usize, Stat)> = sorted(&sum, |s| s.count).into_iter().filter(|(i, _)| keys[*i].contains(" ← ")).collect();
    if !callers.is_empty() {
        out += "  -- записи в видеокарту и группы привязок по вызывающим:\n";
        for (i, s) in callers.iter().take(TOP) {
            out += &row(&keys, *i, s, n);
        }
    }
    out += "  -- системы и расписания по полному времени:\n";
    let whole: Vec<(usize, Stat)> = sorted(&sum, |s| s.total_ns).into_iter().filter(|(i, _)| keys[*i].starts_with("system ") || keys[*i].starts_with("schedule ")).collect();
    for (i, s) in whole.iter().take(TOP_TOTAL) {
        out += &row(&keys, *i, s, n);
    }
    let mut edits: Vec<_> = g.edits.lock().unwrap().drain().collect();
    edits.sort_by_key(|e| std::cmp::Reverse(e.1));
    out += "  -- правки ресурсов: доля кадров, правок на кадр, вид:\n";
    for (name, (hit, total)) in edits {
        out += &format!("  {:>11.2}  {:>13.2}  {name}\n", hit as f64 / n, total as f64 / n);
    }
    out += &chains(&keys, &recs);
    let Some(path) = std::env::current_exe().ok().and_then(|e| Some(e.parent()?.join("prof.txt"))) else { return };
    let first = g.written.fetch_add(1, Ordering::Relaxed) == 0;
    let file = std::fs::OpenOptions::new().create(true).write(true).append(!first).truncate(first).open(path);
    if let Ok(mut f) = file {
        use std::io::Write;
        let _ = f.write_all(out.as_bytes());
    }
}

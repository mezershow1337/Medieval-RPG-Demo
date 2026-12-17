//! Профилировщик для замеров на ПК (сборка `cargo build --release --features prof`, в релиз не
//! входит).
//!
//! С `bevy/trace` Bevy открывает «спан» на каждую систему, параллельный проход запроса и шаг
//! рендера. Слой ниже складывает собственное время каждого спана (без вложенных) по всем потокам
//! и раз в 10 с дописывает в `prof.txt` рядом с exe самые дорогие за эти 10 с: мс на кадр,
//! сколько раз за кадр, худший раз. Кадр — один проход рендера клиента.

use bevy::log::tracing::{field::Field, field::Visit, span, Subscriber};
use bevy::log::tracing_subscriber::{layer::Context, registry::LookupSpan, Layer};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

/// Окно замера, с.
const WINDOW_SECS: u64 = 10;
/// Строк в окне.
const TOP: usize = 45;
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

struct Global {
    /// Имя спана → номер, и обратно.
    keys: Mutex<(HashMap<String, usize>, Vec<String>)>,
    /// Счётчики каждого потока (поток пишет только в свои — без борьбы за замок).
    threads: Mutex<Vec<Stats>>,
    start: Instant,
    next_dump_ms: AtomicU64,
    written: AtomicU64,
}

fn global() -> &'static Global {
    static G: OnceLock<Global> = OnceLock::new();
    G.get_or_init(|| Global {
        keys: Mutex::default(),
        threads: Mutex::default(),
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
    static LOCAL: RefCell<Option<(Stats, Vec<Open>)>> = const { RefCell::new(None) };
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
        let i = intern(format!("{}{}", attrs.metadata().name(), f.0));
        if let Some(span) = ctx.span(id) {
            span.extensions_mut().insert(Key(i));
        }
    }

    fn on_enter(&self, id: &span::Id, ctx: Context<'_, S>) {
        let Some(i) = ctx.span(id).and_then(|s| s.extensions().get::<Key>().map(|k| k.0)) else { return };
        LOCAL.with(|l| {
            let mut l = l.borrow_mut();
            let (_, open) = l.get_or_insert_with(|| {
                let stats: Stats = Arc::default();
                global().threads.lock().unwrap().push(stats.clone());
                (stats, Vec::new())
            });
            open.push((i, Instant::now(), 0));
        });
    }

    fn on_exit(&self, id: &span::Id, ctx: Context<'_, S>) {
        let now = Instant::now();
        let Some(i) = ctx.span(id).and_then(|s| s.extensions().get::<Key>().map(|k| k.0)) else { return };
        LOCAL.with(|l| {
            let mut l = l.borrow_mut();
            let Some((stats, open)) = l.as_mut() else { return };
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
        });
        let g = global();
        let ms = now.duration_since(g.start).as_millis() as u64;
        let due = g.next_dump_ms.load(Ordering::Relaxed);
        if ms >= due && g.next_dump_ms.compare_exchange(due, ms + WINDOW_SECS * 1000, Ordering::AcqRel, Ordering::Relaxed).is_ok() {
            dump(ms);
        }
    }
}

/// Сводка окна: собирает счётчики всех потоков, обнуляет их и дописывает в `prof.txt`.
fn dump(ms: u64) {
    let g = global();
    let mut sum: Vec<Stat> = Vec::new();
    for t in g.threads.lock().unwrap().iter() {
        let mut s = t.lock().unwrap();
        if sum.len() < s.len() {
            sum.resize(s.len(), Stat::default());
        }
        for (a, b) in sum.iter_mut().zip(s.iter()) {
            a.count += b.count;
            a.own_ns += b.own_ns;
            a.total_ns += b.total_ns;
            a.worst_ns = a.worst_ns.max(b.worst_ns);
        }
        s.iter_mut().for_each(|x| *x = Stat::default());
    }
    let keys = g.keys.lock().unwrap().1.clone();
    let frames = keys.iter().position(|k| k == FRAME_KEY).and_then(|i| sum.get(i)).map_or(0, |s| s.count);
    let n = frames.max(1) as f64;
    let mut rows: Vec<(usize, Stat)> = sum.into_iter().enumerate().filter(|(_, s)| s.count > 0).collect();
    rows.sort_by(|a, b| b.1.own_ns.cmp(&a.1.own_ns));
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
        let mut name = keys[*i].clone();
        if name.chars().count() > 200 {
            name = name.chars().take(200).collect::<String>() + "…";
        }
        out += &format!(
            "  {:>11.2}  {:>13.2}  {:>8.1}  {:>9.1}  {name}\n",
            s.own_ns as f64 / 1e6 / n,
            s.total_ns as f64 / 1e6 / n,
            s.count as f64 / n,
            s.worst_ns as f64 / 1e6
        );
    }
    let Some(path) = std::env::current_exe().ok().and_then(|e| Some(e.parent()?.join("prof.txt"))) else { return };
    let first = g.written.fetch_add(1, Ordering::Relaxed) == 0;
    let file = std::fs::OpenOptions::new().create(true).write(true).append(!first).truncate(first).open(path);
    if let Ok(mut f) = file {
        use std::io::Write;
        let _ = f.write_all(out.as_bytes());
    }
}

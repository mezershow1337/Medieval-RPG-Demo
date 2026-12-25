//! Видеокарта на слабых и старых ПК: журнал запуска в `log.txt`, выбор способа рисования
//! (Vulkan / DirectX 12 / OpenGL), безопасный режим и сам переход на другой способ, если
//! картинки нет.
//!
//! Как это работает:
//! * До создания окна игра смотрит, какие видеокарты видны через Vulkan и DirectX 12. Если там
//!   есть настоящая видеокарта — всё как раньше (на нормальном ПК ничего не меняется).
//!   Если там только программный рендер Windows («Microsoft Basic Render Driver» — драйвера
//!   видеокарты нет или он слишком старый), пробуем OpenGL: старые видеокарты часто умеют только его.
//! * Пока на экране нет картинки, игра раз в пару секунд снимает кадр окна и проверяет, что он
//!   не чёрный. Если за [`BLACK_LIMIT`] картинка так и не появилась (или видеокарта вернула
//!   ошибку), игра записывает это в `gpu-check.txt`, сама перезапускается другим способом
//!   рисования на низкой графике и пишет всё в `log.txt`.
//! * Способ, на котором картинка однажды появилась, запоминается: дальше игра его не меняет.
//!
//! Руками: `MedievalRPG.exe --safe` (низкая графика), `--gpu=vulkan|dx12|gl|auto`,
//! строка `gpu = gl` в settings.txt; переменная `WGPU_BACKEND` тоже работает.

use bevy::camera::CameraOutputMode;
use bevy::log::tracing_subscriber;
use bevy::render::render_resource::BlendState;
use bevy::prelude::*;
use bevy::render::error_handler::{RenderError, RenderErrorHandler, RenderErrorPolicy};
use bevy::render::renderer::{RenderAdapterInfo, RenderDevice};
use bevy::render::settings::{Backends, RenderCreation, WgpuSettings};
use bevy::render::view::screenshot::{Screenshot, ScreenshotCaptured};
use bevy::render::RenderPlugin;
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Сколько секунд после первого кадра ждать картинку, прежде чем пробовать другой способ.
const BLACK_LIMIT: u64 = 50;
/// Сколько раз подряд игра может сама перезапуститься с другим способом рисования.
const MAX_RETRIES: u32 = 3;

/// Способ рисования.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Api {
    /// Vulkan или DirectX 12 — что лучше подойдёт (так было всегда).
    Auto,
    Vulkan,
    Dx12,
    Gl,
}

impl Api {
    fn parse(s: &str) -> Option<Api> {
        Some(match s.trim().to_lowercase().as_str() {
            "auto" | "авто" | "" => Api::Auto,
            "vulkan" | "vk" => Api::Vulkan,
            "dx12" | "d3d12" | "directx" | "directx12" => Api::Dx12,
            "gl" | "opengl" | "gles" => Api::Gl,
            _ => return None,
        })
    }

    fn backends(self) -> Backends {
        match self {
            Api::Auto => Backends::VULKAN | Backends::DX12,
            Api::Vulkan => Backends::VULKAN,
            Api::Dx12 => Backends::DX12,
            Api::Gl => Backends::GL,
        }
    }

    fn of_backend(b: wgpu::Backend) -> Option<Api> {
        match b {
            wgpu::Backend::Vulkan => Some(Api::Vulkan),
            wgpu::Backend::Dx12 => Some(Api::Dx12),
            wgpu::Backend::Gl => Some(Api::Gl),
            _ => None,
        }
    }

    fn key(self) -> &'static str {
        match self {
            Api::Auto => "auto",
            Api::Vulkan => "vulkan",
            Api::Dx12 => "dx12",
            Api::Gl => "gl",
        }
    }
}

/// Флаги запуска, которые разбирает этот модуль (их убирают из списка параметров игры).
#[derive(Default, Clone, Debug)]
struct Flags {
    safe: bool,
    api: Option<Api>,
    retry: u32,
    /// `--perf`: писать замер FPS в perf.txt (`perf_log.rs`).
    perf: bool,
}

static FLAGS: OnceLock<Flags> = OnceLock::new();
static CHOICE: OnceLock<Choice> = OnceLock::new();
static START: OnceLock<Instant> = OnceLock::new();
static LOG: OnceLock<Mutex<Option<std::fs::File>>> = OnceLock::new();
/// Секунда (от запуска), когда прошёл первый кадр; 0 — ещё не было.
static FIRST_FRAME: AtomicU64 = AtomicU64::new(0);
/// Последняя секунда, когда главный цикл был жив.
static LAST_TICK: AtomicU64 = AtomicU64::new(0);
/// На экране есть картинка.
static CONFIRMED: AtomicBool = AtomicBool::new(false);
/// Уже перезапускаемся / сдались — второй раз не делаем.
static GAVE_UP: AtomicBool = AtomicBool::new(false);
/// Способ, которым на самом деле рисует видеокарта (известен после её запуска).
static USED: Mutex<Option<Api>> = Mutex::new(None);
/// Рисует процессор (программный рендер): долгий чёрный экран тут ожидаем, способ не меняем.
static SOFTWARE: AtomicBool = AtomicBool::new(false);
/// Запуск закончен: 3D-сцена включена и её шейдеры собраны (см. [`boot`]).
static BOOTED: AtomicBool = AtomicBool::new(false);
/// Шейдеры (конвейеры видеокарты): готовы / ещё собираются / с ошибкой.
static PIPES: [AtomicU64; 3] = [AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0)];
/// Считать шейдеры каждый кадр и после запуска (пока идёт экран загрузки, см. `loading.rs`).
static WATCH: AtomicBool = AtomicBool::new(false);

/// Запуск окончен: 3D-сцена включена, интерфейс рисует обычная камера.
pub fn booted() -> bool {
    BOOTED.load(Ordering::Relaxed)
}

/// Шейдеры: готово, собирается, с ошибкой (свежие, пока включён [`watch_pipelines`] или идёт запуск).
pub fn pipeline_counts() -> [u64; 3] {
    PIPES.each_ref().map(|a| a.load(Ordering::Relaxed))
}

/// Экран загрузки ждёт очередь шейдеров — считать её каждый кадр.
pub fn watch_pipelines(on: bool) {
    WATCH.store(on, Ordering::Relaxed);
}

/// Что выбрали при запуске.
#[derive(Clone, Debug)]
struct Choice {
    api: Api,
    safe: bool,
    /// Можно ли самим переключаться на другой способ, если картинки нет.
    auto_switch: bool,
    /// На этом ПК этим способом картинка уже была (меню при запуске ждём недолго).
    known_good: bool,
}

fn secs() -> u64 {
    START.get_or_init(Instant::now).elapsed().as_secs()
}

fn exe_dir() -> Option<PathBuf> {
    Some(std::env::current_exe().ok()?.parent()?.to_path_buf())
}

/// Разобрать параметры запуска: флаги видеокарты убираются, остальное возвращается игре.
pub fn take_flags(args: Vec<String>) -> Vec<String> {
    let mut flags = Flags::default();
    let mut rest = Vec::new();
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        let lower = a.to_lowercase();
        if lower == "--safe" || lower == "--low" {
            flags.safe = true;
        } else if lower == "--perf" {
            flags.perf = true;
        } else if let Some(v) = lower.strip_prefix("--gpu=") {
            flags.api = Api::parse(v);
        } else if lower == "--gpu" {
            flags.api = it.next().as_deref().and_then(Api::parse);
        } else if let Some(v) = lower.strip_prefix("--gpu-retry=") {
            flags.retry = v.parse().unwrap_or(0);
        } else {
            rest.push(a);
        }
    }
    let _ = FLAGS.set(flags);
    rest
}

fn flags() -> &'static Flags {
    FLAGS.get_or_init(Flags::default)
}

/// Запущено с `--perf` (замер FPS в perf.txt).
pub fn perf_flag() -> bool {
    flags().perf
}

/// Рисуем через OpenGL (у него меньше возможностей: например, нет второго формата вида текстуры).
pub fn is_gl() -> bool {
    CHOICE.get().is_some_and(|c| c.api == Api::Gl)
}

/// Безопасный режим: низкая графика (флаг `--safe` или сам переход после чёрного экрана).
pub fn safe_mode() -> bool {
    CHOICE.get().is_some_and(|c| c.safe) || flags().safe
}

// ---------------------------------------------------------------- журнал

/// Открыть `log.txt` рядом с exe (прошлый запуск остаётся в `log-prev.txt`) и записать шапку.
pub fn start_log() {
    START.get_or_init(Instant::now);
    LOG.get_or_init(|| {
        let file = exe_dir().and_then(|d| {
            let path = d.join("log.txt");
            let _ = std::fs::rename(&path, d.join("log-prev.txt"));
            std::fs::File::create(path).ok()
        });
        Mutex::new(file)
    });
    let args: Vec<String> = std::env::args().skip(1).collect();
    note(&format!(
        "Medieval RPG {} — запуск. Windows/ОС: {} {}, ядер процессора: {}, параметры: {:?}",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH,
        std::thread::available_parallelism().map(|n| n.get()).unwrap_or(0),
        args
    ));
}

/// Строка в журнал (с секундой от запуска). Пишется сразу, даже если игра потом зависнет.
pub fn note(text: &str) {
    let Some(log) = LOG.get() else { return };
    let mut guard = log.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(f) = guard.as_mut() {
        let _ = writeln!(f, "[{:>4} с] {text}", secs());
        let _ = f.flush();
    }
}

/// Писатель для журнала Bevy: всё, что игра пишет в консоль, попадает и в `log.txt`.
struct LogWriter;

impl Write for LogWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if let Some(log) = LOG.get() {
            let mut guard = log.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(f) = guard.as_mut() {
                let _ = f.write_all(buf);
                let _ = f.flush();
            }
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Журнал Bevy: как обычно в консоль и ещё в `log.txt`.
pub fn log_plugin() -> bevy::log::LogPlugin {
    bevy::log::LogPlugin {
        // Предупреждения wgpu/naga — как раз то, что нужно при чёрном экране. В сборке с
        // профилировщиком — и участки wgpu уровня info (отправка кадра, проверка ресурсов): без
        // них «queue_submit» в prof.txt — один кусок без подробностей.
        filter: if cfg!(feature = "prof") {
            format!("{},wgpu_core=info,wgpu_hal=info", bevy::log::DEFAULT_FILTER)
        } else {
            format!("{},wgpu_hal=warn", bevy::log::DEFAULT_FILTER)
        },
        custom_layer: |_| {
            let layer = tracing_subscriber::fmt::layer().with_ansi(false).with_target(true).with_writer(|| LogWriter);
            #[cfg(feature = "prof")]
            let layer = tracing_subscriber::Layer::and_then(layer, crate::prof::ProfLayer);
            Some(Box::new(layer))
        },
        ..default()
    }
}

// ---------------------------------------------------------------- выбор способа рисования

/// Записи о прошлых запусках (`gpu-check.txt` рядом с exe).
#[derive(Default, Debug)]
struct Check {
    /// Способ, на котором картинка уже появлялась.
    ok: Option<Api>,
    /// Способы, на которых картинки не было.
    failed: Vec<Api>,
    /// Прошлый запуск: каким способом и сколько секунд он проработал без картинки.
    pending: Option<(Api, u64)>,
}

fn check_path() -> Option<PathBuf> {
    Some(exe_dir()?.join("gpu-check.txt"))
}

impl Check {
    fn load() -> Check {
        let mut c = Check::default();
        let Some(text) = check_path().and_then(|p| std::fs::read_to_string(p).ok()) else { return c };
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            let v = v.trim();
            match k.trim() {
                "ok" => c.ok = Api::parse(v),
                "failed" => c.failed = v.split(',').filter_map(Api::parse).filter(|a| *a != Api::Auto).collect(),
                "pending" => {
                    let mut p = v.split_whitespace();
                    if let (Some(api), Some(t)) = (p.next().and_then(Api::parse), p.next().and_then(|t| t.parse().ok())) {
                        c.pending = Some((api, t));
                    }
                }
                _ => {}
            }
        }
        c
    }

    fn save(&self) {
        let Some(path) = check_path() else { return };
        let failed: Vec<&str> = self.failed.iter().map(|a| a.key()).collect();
        let mut text = String::from("# Какие способы рисования работают на этом ПК (удалите файл, чтобы проверить заново).\n");
        if let Some(ok) = self.ok {
            text += &format!("ok = {}\n", ok.key());
        }
        if !failed.is_empty() {
            text += &format!("failed = {}\n", failed.join(","));
        }
        if let Some((api, t)) = self.pending {
            text += &format!("pending = {} {t}\n", api.key());
        }
        let _ = std::fs::write(path, text);
    }

    fn fail(&mut self, api: Api) {
        if api != Api::Auto && !self.failed.contains(&api) {
            self.failed.push(api);
        }
        if self.ok == Some(api) {
            self.ok = None;
        }
    }
}

/// Видеокарты, которые видит этот способ рисования (без окна — только чтобы узнать, есть ли они).
fn probe(backends: Backends) -> Vec<wgpu::AdapterInfo> {
    let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
    desc.backends = backends;
    let instance = wgpu::Instance::new(desc);
    bevy::tasks::block_on(instance.enumerate_adapters(backends)).iter().map(|a| a.get_info()).collect()
}

fn describe(list: &[wgpu::AdapterInfo]) -> String {
    if list.is_empty() {
        return "нет".into();
    }
    list.iter().map(|a| format!("{} ({:?}, {:?}, драйвер «{} {}»)", a.name, a.backend, a.device_type, a.driver, a.driver_info)).collect::<Vec<_>>().join("; ")
}

fn real(list: &[wgpu::AdapterInfo]) -> bool {
    list.iter().any(|a| a.device_type != wgpu::DeviceType::Cpu)
}

/// Выбрать способ рисования до создания окна. Вызывать в самом начале запуска клиента.
pub fn prepare() {
    if CHOICE.get().is_some() {
        return;
    }
    let choice = decide();
    note(&format!("Выбрано: способ рисования «{}», безопасный режим: {}, сам переключаться: {}", choice.api.key(), if choice.safe { "да" } else { "нет" }, if choice.auto_switch { "да" } else { "нет" }));
    let _ = CHOICE.set(choice);
    spawn_watchdog();
}

fn decide() -> Choice {
    let flags = flags().clone();
    let mut check = Check::load();
    // Прошлый запуск не дождался картинки и при этом проработал дольше полуминуты — значит,
    // этим способом картинки нет (короткий запуск мог просто упасть или его закрыли сразу).
    if let Some((api, t)) = check.pending.take() {
        if t >= 30 {
            note(&format!("Прошлый запуск ({}) {t} с показывал чёрный экран — этот способ больше не берём", api.key()));
            check.fail(api);
        }
    }
    check.save();
    let background = crate::settings::background_run();
    if std::env::var_os("WGPU_BACKEND").is_some() {
        note("Способ рисования задан переменной WGPU_BACKEND");
        return Choice { api: Api::Auto, safe: flags.safe, auto_switch: false, known_good: false };
    }
    let from_settings = Api::parse(&crate::settings::Settings::load().gpu).filter(|a| *a != Api::Auto);
    if let Some(api) = flags.api.filter(|a| *a != Api::Auto).or(from_settings) {
        note(&format!("Способ рисования задан руками: {}", api.key()));
        // Руками выбранный способ не меняем, но если это сам перезапуск — дальше можно пробовать.
        return Choice { api, safe: flags.safe || flags.retry > 0, auto_switch: flags.retry > 0 && !background, known_good: false };
    }
    if let Some(ok) = check.ok {
        if !check.failed.contains(&ok) {
            note(&format!("На этом ПК уже была картинка через {} — берём его", ok.key()));
            // DX12 без отметок о сбоях — пусть выбирает wgpu, как раньше. Vulkan, раз он уже
            // работал, берём явно: тогда wgpu не проверяет каждую команду рисования (это нужно
            // только DirectX 12, см. `render_plugin`), а выбрал бы он всё равно его.
            let api = if ok == Api::Dx12 && check.failed.is_empty() { Api::Auto } else { ok };
            return Choice { api, safe: flags.safe, auto_switch: false, known_good: true };
        }
    }

    let vulkan = if check.failed.contains(&Api::Vulkan) { Vec::new() } else { probe(Backends::VULKAN) };
    let dx12 = if check.failed.contains(&Api::Dx12) { Vec::new() } else { probe(Backends::DX12) };
    note(&format!("Видеокарты через Vulkan: {}", describe(&vulkan)));
    note(&format!("Видеокарты через DirectX 12: {}", describe(&dx12)));
    let failed_before = !check.failed.is_empty();
    let safe = flags.safe || failed_before;
    let auto_switch = !background;
    match (real(&vulkan), real(&dx12)) {
        // Как было всегда: Vulkan или DirectX 12, что лучше.
        (true, true) => return Choice { api: Api::Auto, safe, auto_switch, known_good: false },
        (true, false) => return Choice { api: Api::Vulkan, safe, auto_switch, known_good: false },
        (false, true) => return Choice { api: Api::Dx12, safe, auto_switch, known_good: false },
        (false, false) => {}
    }
    let gl = if check.failed.contains(&Api::Gl) { Vec::new() } else { probe(Backends::GL) };
    note(&format!("Видеокарты через OpenGL: {}", describe(&gl)));
    if real(&gl) {
        note("Через Vulkan и DirectX 12 настоящей видеокарты не видно — рисуем через OpenGL на низкой графике");
        return Choice { api: Api::Gl, safe: true, auto_switch, known_good: false };
    }
    // Только программный рендер: будет очень медленно, но хоть что-то.
    let soft = [(Api::Dx12, &dx12), (Api::Vulkan, &vulkan), (Api::Gl, &gl)].into_iter().find(|(_, l)| !l.is_empty()).map(|(a, _)| a);
    let api = soft.unwrap_or(Api::Auto);
    if !background {
        note("ВНИМАНИЕ: видеокарта с драйвером не найдена, рисует процессор — будет очень медленно. Нужно поставить драйвер видеокарты.");
        message_later(
            "Medieval RPG — нет драйвера видеокарты",
            "Игра не нашла видеокарту с рабочим драйвером и будет рисовать процессором: очень медленно, \
             первые минуты экран может быть чёрным.\n\nПоставьте свежий драйвер видеокарты с сайта NVIDIA, AMD или Intel \
             (или через «Центр обновления Windows»).\n\nЕсли не поможет — отправьте разработчику файл log.txt из папки игры.",
        );
    }
    Choice { api, safe: safe || !background, auto_switch: false, known_good: false }
}

static THREADS: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// Пишет в журнал, сколько потоков получили пулы Bevy (см. [`task_pool_plugin`]).
pub fn log_threads() {
    if let Some(s) = THREADS.get() {
        info!("{s}");
    }
}

/// Потоки Bevy. Шейдеры видеокарта собирает в пуле «async compute», а там по умолчанию четверть
/// ядер — на 2–4-ядерном ПК один поток: маленькие шейдеры меню ждали за огромными шейдерами
/// 3D-сцены и неба. Даём этому пулу не меньше 4 потоков сверх обычных: лишние потоки после
/// запуска просто спят.
///
/// Основной пул (системы кадра и их параллельные проходы — проверка видимости, тени, подготовка
/// отрисовки) Bevy по умолчанию делает из того, что осталось после двух других: на 8 потоках
/// процессора это 4. Его делят мир игры и рендер (они идут одновременно), и профиль на ПК
/// (4 ядра, 8 потоков) показал: занято в среднем 4–4,6 потока из 8, а проверка видимости ждёт
/// свободных. Поэтому основному пулу — все потоки процессора, кроме двух (их занимают сами
/// главный поток и поток рендера, которые тоже выполняют задачи пула, пока ждут).
/// `MRPG_THREADS=N` — задать число потоков основного пула (для замеров).
///
/// Потоков всех пулов больше, чем у процессора, поэтому фоновым (файлы, сборка шейдеров, копии
/// мешей, облака) приоритет ниже: иначе Windows отдаёт им ядро главного потока или рендера на
/// целый квант (~30 мс), и в кадре рывок. `MRPG_PRIO=0` — всем одинаковый (для замеров).
pub fn task_pool_plugin() -> bevy::app::TaskPoolPlugin {
    use bevy::app::{TaskPoolOptions, TaskPoolThreadAssignmentPolicy as Policy};
    let n = bevy::tasks::available_parallelism().max(1);
    let quarter = |n: usize| ((n as f32 * 0.25).round() as usize).clamp(1, 4);
    let io = quarter(n);
    let usual = quarter(n).min(n.saturating_sub(io)).max(1);
    let pipelines = usual.max(4);
    // Как было: то, что оставалось основному пулу после двух других.
    let before = (n + (pipelines - usual)).saturating_sub(io + pipelines).max(1);
    let compute = std::env::var("MRPG_THREADS").ok().and_then(|v| v.trim().parse::<usize>().ok()).filter(|k| *k > 0).unwrap_or_else(|| n.saturating_sub(2).max(before));
    // Журнала ещё нет (плагины только собираются) — строка уйдёт в него при запуске, см. `log_threads`.
    let _ = THREADS.set(format!("Потоки Bevy: процессор {n}, основной пул {compute} (раньше {before}), ввод-вывод {io}, фоновые {pipelines}"));
    let fixed = |k: usize| Policy { min_threads: k, max_threads: k, percent: 0.0, on_thread_spawn: None, on_thread_destroy: None };
    let background = |k: usize| {
        let lower = std::env::var("MRPG_PRIO").map_or(true, |v| v.trim() != "0");
        Policy { on_thread_spawn: lower.then(|| std::sync::Arc::new(crate::tex_compress::lower_thread_priority) as _), ..fixed(k) }
    };
    let options = TaskPoolOptions { min_total_threads: io + pipelines + compute, io: background(io), async_compute: background(pipelines), compute: fixed(compute), ..default() };
    bevy::app::TaskPoolPlugin { task_pool_options: options }
}

/// Плагин отрисовки с выбранным способом рисования.
pub fn render_plugin() -> RenderPlugin {
    let choice = CHOICE.get().cloned().unwrap_or(Choice { api: Api::Auto, safe: false, auto_switch: false, known_good: false });
    let mut wgpu_settings = WgpuSettings::default();
    if std::env::var_os("WGPU_BACKEND").is_none() {
        let backends = choice.api.backends();
        wgpu_settings.backends = Some(backends);
        // Проверку косвенных команд рисования (каждый кадр — проход на видеокарте и учёт на
        // процессоре по всем командам) wgpu держит для DirectX 12, где без неё неверны номера
        // вершин. Bevy снимает её, если DX12 нет в списке, но смотрит на список по умолчанию,
        // а не на наш. `WGPU_VALIDATION_INDIRECT_CALL` по-прежнему может её вернуть.
        if !backends.contains(Backends::DX12) {
            wgpu_settings.instance_flags.remove(wgpu::InstanceFlags::VALIDATION_INDIRECT_CALL);
            wgpu_settings.instance_flags = wgpu_settings.instance_flags.with_env();
        }
    }
    // Для замеров: `MRPG_PERF_GPU=ts` — в проходах только метки времени, без статистики конвейера
    // (отчёт её не читает, а запросы статистики могут заставлять видеокарту ждать между проходами).
    if std::env::var("MRPG_PERF_GPU").is_ok_and(|v| v.trim() == "ts") {
        wgpu_settings.disabled_features = Some(wgpu::Features::PIPELINE_STATISTICS_QUERY);
    }
    RenderPlugin { render_creation: RenderCreation::Automatic(Box::new(wgpu_settings)), ..default() }
}

// ---------------------------------------------------------------- проверка картинки

pub struct GpuWatchPlugin;

impl Plugin for GpuWatchPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(RenderErrorHandler(on_render_error))
            .add_systems(Last, (tick, report_adapter, look_at_screen))
            .add_systems(PostUpdate, boot.after(crate::settings::SettingsSet).before(bevy::camera::CameraUpdateSystems));
        if let Some(render) = app.get_sub_app_mut(bevy::render::RenderApp) {
            render.add_systems(bevy::render::Render, count_pipelines.in_set(bevy::render::RenderSystems::Cleanup));
        }
    }
}

/// Сколько шейдеров готово и сколько ещё собирается — для журнала, пока картинки нет.
fn count_pipelines(cache: Res<bevy::render::render_resource::PipelineCache>, mut frame: Local<u32>) {
    use bevy::render::render_resource::CachedPipelineState as S;
    *frame += 1;
    if BOOTED.load(Ordering::Relaxed) && !WATCH.load(Ordering::Relaxed) && *frame % 600 != 0 {
        return;
    }
    use bevy::render::render_resource::PipelineDescriptor as D;
    let mut n = [0u64; 3];
    let mut waiting = Vec::new();
    for p in cache.pipelines() {
        let k = match p.state {
            S::Ok(_) => 0,
            S::Queued | S::Creating(_) => 1,
            S::Err(_) => 2,
        };
        n[k] += 1;
        if k == 1 && waiting.len() < 8 {
            let label = match &p.descriptor {
                D::RenderPipelineDescriptor(d) => d.label.clone(),
                D::ComputePipelineDescriptor(d) => d.label.clone(),
                D::MeshPipelineDescriptor(d) => d.label.clone(),
            };
            waiting.push(label.unwrap_or_default().to_string());
        }
    }
    for (a, v) in PIPES.iter().zip(n) {
        a.store(v, Ordering::Relaxed);
    }
    *WAITING.lock().unwrap_or_else(|e| e.into_inner()) = waiting.join(", ");
}

/// Названия шейдеров в очереди (первые несколько) — для журнала.
static WAITING: Mutex<String> = Mutex::new(String::new());

fn pipes() -> String {
    let [ok, wait, err] = PIPES.each_ref().map(|a| a.load(Ordering::Relaxed));
    let waiting = WAITING.lock().unwrap_or_else(|e| e.into_inner()).clone();
    if wait == 0 {
        return format!("шейдеры: готово {ok}, с ошибкой {err}");
    }
    format!("шейдеры: готово {ok}, собирается {wait}, с ошибкой {err}; в очереди: {waiting}")
}

fn tick(mut first: Local<bool>) {
    let now = secs().max(1);
    LAST_TICK.store(now, Ordering::Relaxed);
    if !*first {
        *first = true;
        FIRST_FRAME.store(now, Ordering::Relaxed);
        note("Первый кадр игры");
    }
}

/// Записать, какая видеокарта на самом деле рисует.
fn report_adapter(info: Option<Res<RenderAdapterInfo>>, device: Option<Res<RenderDevice>>, mut done: Local<bool>) {
    if *done {
        return;
    }
    let (Some(info), Some(device)) = (info, device) else { return };
    *done = true;
    let l = device.limits();
    note(&format!(
        "Рисует: {} ({:?}, {:?}), драйвер «{} {}». Предел текстуры {} px, слоёв {}, storage-буферов на шейдер {}, привязок {}",
        info.name,
        info.backend,
        info.device_type,
        info.driver,
        info.driver_info,
        l.max_texture_dimension_2d,
        l.max_texture_array_layers,
        l.max_storage_buffers_per_shader_stage,
        l.max_bind_groups
    ));
    SOFTWARE.store(info.device_type == wgpu::DeviceType::Cpu, Ordering::Relaxed);
    let api = Api::of_backend(info.backend);
    *USED.lock().unwrap_or_else(|e| e.into_inner()) = api;
    if let Some(api) = api {
        let mut c = Check::load();
        c.pending = Some((api, 0));
        c.save();
    }
}

/// Пока картинки нет — раз в 2 с снимаем кадр окна и смотрим, не чёрный ли он.
fn look_at_screen(mut commands: Commands, time: Res<Time<Real>>, mut next: Local<f32>, mut asked: Local<u32>) {
    let t = time.elapsed_secs();
    // `MRPG_GPU_SHOTS` (отладка) — и после появления картинки снимаем раз в 10 с первые 3 минуты.
    let debug_after = std::env::var_os("MRPG_GPU_SHOTS").is_some() && t < 180.0;
    if (CONFIRMED.load(Ordering::Relaxed) && !debug_after) || GAVE_UP.load(Ordering::Relaxed) {
        return;
    }
    if t < *next {
        return;
    }
    *next = t + if CONFIRMED.load(Ordering::Relaxed) { 10.0 } else { 2.0 };
    *asked += 1;
    let n = *asked;
    commands.spawn(Screenshot::primary_window()).observe(move |shot: On<ScreenshotCaptured>| {
        let (lit, total) = lit_pixels(&shot.image);
        // Для отладки: `MRPG_GPU_SHOTS=папка` — сохранять каждый проверочный кадр.
        if let Ok(dir) = std::env::var("MRPG_GPU_SHOTS") {
            if let Ok(img) = shot.image.clone().try_into_dynamic() {
                let _ = img.to_rgb8().save(format!("{dir}/check_{n:03}_{}s_{lit}.png", secs()));
            }
        }
        if CONFIRMED.load(Ordering::Relaxed) {
            return;
        }
        if total > 0 && lit * 200 >= total {
            CONFIRMED.store(true, Ordering::Relaxed);
            let used = *USED.lock().unwrap_or_else(|e| e.into_inner());
            note(&format!("Картинка на экране есть ({} из {} точек не чёрные) — способ {} работает, {}", lit, total, used.map_or("?", |a| a.key()), pipes()));
            let mut c = Check::load();
            c.pending = None;
            if let Some(api) = used {
                c.ok = Some(api);
                c.failed.retain(|a| *a != api);
            }
            c.save();
        }
    });
}

/// Сколько из выборки точек кадра не чёрные.
fn lit_pixels(image: &Image) -> (usize, usize) {
    let Some(data) = image.data.as_ref() else { return (0, 0) };
    let (w, h) = (image.width() as usize, image.height() as usize);
    if w == 0 || h == 0 {
        return (0, 0);
    }
    let bpp = data.len() / (w * h);
    if bpp == 0 {
        return (0, 0);
    }
    let (mut lit, mut total) = (0, 0);
    for j in 0..48 {
        for i in 0..64 {
            let (x, y) = ((i * 2 + 1) * w / 128, (j * 2 + 1) * h / 96);
            let p = &data[(y * w + x) * bpp..][..bpp];
            total += 1;
            // У 8-битных форматов — три цветовых байта, у прочих — любой байт.
            let colour = if bpp == 4 { &p[..3] } else { p };
            if colour.iter().any(|&b| b > 40) {
                lit += 1;
            }
        }
    }
    (lit, total)
}

// ---------------------------------------------------------------- сначала меню, потом 3D

/// Камера интерфейса на время запуска (когда интерфейс обычно рисует 3D-камера).
#[derive(Component)]
struct BootCamera;

/// 3D-камера, которую выключили на время запуска.
#[derive(Component)]
struct BootSuspended;

#[derive(Default, PartialEq, Clone, Copy, Debug)]
enum BootPhase {
    #[default]
    Start,
    /// Рисуется только интерфейс: его шейдеры собираются первыми.
    UiOnly,
    /// 3D включена, интерфейс пока рисует своя камера — пока собираются шейдеры сцены.
    Scene,
    Done,
}

/// Видеокарта собирает шейдеры по очереди, и 3D-сцена (сотни материалов, тени) встаёт в очередь
/// раньше интерфейса. На слабом ПК меню из-за этого минуту-две не появлялось: чёрный экран со звуком.
/// Поэтому при запуске 3D-камеры ждут, пока на экране не появится меню (или 20 с), а интерфейс
/// рисует отдельная 2D-камера; когда шейдеры сцены собраны, интерфейс возвращается 3D-камере.
#[allow(clippy::type_complexity)]
fn boot(
    mut commands: Commands,
    mut phase: Local<BootPhase>,
    mut since: Local<f32>,
    mut quiet: Local<f32>,
    time: Res<Time<Real>>,
    settings: Res<crate::settings::Settings>,
    mut cams: Query<(Entity, &mut Camera, Has<BootSuspended>), With<Camera3d>>,
    boot_cam: Query<(Entity, &mut Camera), (With<BootCamera>, Without<Camera3d>)>,
    other_ui: Query<(), (With<IsDefaultUiCamera>, Without<BootCamera>)>,
) {
    let t = time.elapsed_secs();
    let mut boot_cam = boot_cam;
    match *phase {
        BootPhase::Start => {
            if crate::settings::background_run() || std::env::var("MRPG_GPU_BOOT").is_ok_and(|v| v == "0") {
                *phase = BootPhase::Done;
                BOOTED.store(true, Ordering::Relaxed);
                return;
            }
            if other_ui.is_empty() {
                commands.spawn((
                    BootCamera,
                    IsDefaultUiCamera,
                    Camera2d,
                    Camera { order: 50, clear_color: ClearColorConfig::Custom(Color::srgb(0.05, 0.04, 0.035)), ..default() },
                    Msaa::Off,
                ));
            }
            *phase = BootPhase::UiOnly;
            *since = t;
            note("Запуск: сначала меню, 3D-сцена — когда оно появится");
        }
        BootPhase::UiOnly => {
            // Где картинка уже бывала (например, перезапуск из «Загрузить игру» — без меню), долго не ждём.
            let wait = if CHOICE.get().is_some_and(|c| c.known_good) { 8.0 } else { 20.0 };
            if CONFIRMED.load(Ordering::Relaxed) || t - *since > wait {
                for (e, mut cam, suspended) in &mut cams {
                    if suspended {
                        cam.is_active = true;
                        commands.entity(e).remove::<BootSuspended>();
                    }
                }
                for (_, mut cam) in &mut boot_cam {
                    // Дальше интерфейс ложится поверх 3D-сцены. У этой камеры своя картинка (3D-камера
                    // рисует в HDR, эта — нет), поэтому её надо каждый кадр очищать до прозрачной и
                    // накладывать на окно с прозрачностью. Раньше здесь было `clear_color = None`:
                    // картинка камеры не очищалась (в ней копились старые окна — настройки, «Отмена»),
                    // и целиком, без прозрачности, закрывала 3D-сцену — чёрный экран со звуком.
                    cam.clear_color = ClearColorConfig::Custom(Color::NONE);
                    cam.output_mode = CameraOutputMode::Write { blend_state: Some(BlendState::ALPHA_BLENDING), clear_color: ClearColorConfig::None };
                }
                note(&format!("Запуск: включаем 3D-сцену ({:.0} с, {})", t - *since, pipes()));
                *phase = BootPhase::Scene;
                *since = t;
                *quiet = 0.0;
                return;
            }
            for (e, mut cam, suspended) in &mut cams {
                if cam.is_active && !suspended {
                    cam.is_active = false;
                    commands.entity(e).insert(BootSuspended);
                }
            }
        }
        BootPhase::Scene => {
            // Очередь шейдеров пуста полторы секунды подряд — сцена собрана.
            if PIPES[1].load(Ordering::Relaxed) == 0 {
                *quiet += time.delta_secs();
            } else {
                *quiet = 0.0;
            }
            let own_ui = crate::settings::render_scale(&settings) != 100 && !other_ui.is_empty();
            if *quiet > 1.5 || t - *since > 120.0 || own_ui {
                for (e, _) in &boot_cam {
                    commands.entity(e).despawn();
                }
                if own_ui {
                    note("Запуск окончен: интерфейс рисует камера масштаба рендера, сцена догрузится сама");
                } else {
                    note(&format!("Запуск окончен: шейдеры сцены собраны за {:.0} с ({})", t - *since, pipes()));
                }
                *phase = BootPhase::Done;
                BOOTED.store(true, Ordering::Relaxed);
            }
        }
        BootPhase::Done => {}
    }
}

// ---------------------------------------------------------------- сторож и перезапуск

fn spawn_watchdog() {
    let _ = std::thread::Builder::new().name("gpu-watch".into()).spawn(|| {
        let mut last_note = 0;
        loop {
            std::thread::sleep(Duration::from_secs(1));
            if CONFIRMED.load(Ordering::Relaxed) || GAVE_UP.load(Ordering::Relaxed) {
                return;
            }
            let now = secs();
            let first = FIRST_FRAME.load(Ordering::Relaxed);
            if first == 0 {
                if now >= last_note + 30 {
                    last_note = now;
                    note(&format!("Всё ещё загружаемся, первого кадра нет ({now} с)"));
                }
                continue;
            }
            let black = now - first;
            if let Some(api) = *USED.lock().unwrap_or_else(|e| e.into_inner()) {
                let mut c = Check::load();
                c.pending = Some((api, black));
                c.save();
            }
            if black >= last_note + 15 && black > 0 {
                last_note = black;
                let stalled = now.saturating_sub(LAST_TICK.load(Ordering::Relaxed));
                note(&format!("Картинки пока нет: {black} с после первого кадра (главный цикл молчит {stalled} с, {})", pipes()));
            }
            // Программный рендер медленный сам по себе — другой способ не поможет, только ждать.
            if black >= BLACK_LIMIT && !SOFTWARE.load(Ordering::Relaxed) {
                give_up("чёрный экран больше минуты", Why::Black, true);
                return;
            }
        }
    });
}

/// Ошибка видеокарты: записать, перейти на другой способ (или низкую графику) и перезапуститься.
fn on_render_error(error: &RenderError, main_world: &mut World, _render: &mut World) -> RenderErrorPolicy {
    note(&format!("ОШИБКА видеокарты {:?}: {}", error.ty, error.description));
    let why = if matches!(error.ty, bevy::render::error_handler::ErrorType::OutOfMemory) { Why::Memory } else { Why::Error };
    give_up(&format!("ошибка видеокарты {:?}", error.ty), why, true);
    main_world.write_message(AppExit::error());
    RenderErrorPolicy::StopRendering
}

/// Паника внутри отрисовки (wgpu / bevy_render), пока картинки ещё не было: этот способ рисования
/// на этом ПК не работает — перезапускаемся следующим. Окно об ошибке покажет отчёт о падении.
pub fn on_panic(info: &std::panic::PanicHookInfo) {
    let Some(file) = info.location().map(|l| l.file().replace('\\', "/")) else { return };
    let render = ["/wgpu", "/bevy_render", "/naga"].iter().any(|k| file.contains(k));
    if render && !CONFIRMED.load(Ordering::Relaxed) && CHOICE.get().is_some() {
        give_up("видеокарта упала при запуске", Why::Error, false);
    }
}

/// Почему сдаёмся.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Why {
    /// Картинка так и не появилась.
    Black,
    /// Видеокарта вернула ошибку.
    Error,
    /// Не хватило видеопамяти: тот же способ, но графика ниже.
    Memory,
}

/// Способ рисования не работает. Если можно — перезапустить игру другим способом (или тем же, но
/// на низкой графике, если не хватило видеопамяти) и выйти. Иначе — окно с объяснением.
fn give_up(reason: &str, why: Why, show_box: bool) {
    if GAVE_UP.swap(true, Ordering::Relaxed) {
        return;
    }
    let choice = CHOICE.get().cloned().unwrap_or(Choice { api: Api::Auto, safe: false, auto_switch: false, known_good: false });
    let used = (*USED.lock().unwrap_or_else(|e| e.into_inner())).unwrap_or(choice.api);
    let mut c = Check::load();
    c.pending = None;
    if why != Why::Memory {
        c.fail(used);
    }
    c.save();
    note(&format!("Сдаёмся на способе {}: {reason}", used.key()));
    let next = match why {
        Why::Memory => (!choice.safe).then_some(used),
        _ => next_api(&c),
    };
    // Чёрный экран — переключаемся сами, только если этот способ раньше не показывал картинку;
    // ошибка видеокарты или нехватка памяти — всегда (игра всё равно закрывается).
    let allowed = match why {
        Why::Black => choice.auto_switch,
        _ => true,
    };
    if let (true, Some(next)) = (allowed && flags().retry < MAX_RETRIES && !crate::settings::background_run(), next) {
        note(&format!("Перезапуск игры: способ {}, низкая графика", next.key()));
        if relaunch(next, flags().retry + 1) {
            std::process::exit(0);
        }
        note("Не удалось перезапустить игру");
    }
    if show_box && !crate::settings::background_run() {
        let text = format!(
            "Видеокарта не показывает картинку ({reason}).\n\nЧто можно сделать:\n\
             1. Обновить драйвер видеокарты (сайт NVIDIA, AMD или Intel).\n\
             2. Запустить «Запуск на слабом ПК.bat» или «Запуск через OpenGL.bat» из папки игры.\n\
             3. Отправить разработчику файлы log.txt и log-prev.txt из папки игры."
        );
        // После ошибки игра закрывается — окно показываем, пока его не закроют.
        match why {
            Why::Black => message_later("Medieval RPG — не получается вывести картинку", &text),
            _ => crate::launcher::message_box("Medieval RPG — ошибка видеокарты", &text),
        }
    }
}

/// Следующий способ, который ещё не пробовали.
fn next_api(c: &Check) -> Option<Api> {
    [Api::Vulkan, Api::Dx12, Api::Gl].into_iter().find(|a| !c.failed.contains(a)).map(|a| {
        // Vulkan и DX12 оба целы — пусть wgpu выбирает сам.
        if a == Api::Vulkan && !c.failed.contains(&Api::Dx12) { Api::Auto } else { a }
    })
}

/// Запустить эту же игру с теми же параметрами, другим способом рисования и в безопасном режиме.
fn relaunch(api: Api, retry: u32) -> bool {
    let Ok(exe) = std::env::current_exe() else { return false };
    let mut args = take_flags_copy();
    args.push(format!("--gpu={}", api.key()));
    args.push("--safe".into());
    args.push(format!("--gpu-retry={retry}"));
    std::process::Command::new(exe).args(args).spawn().is_ok()
}

/// Параметры запуска без флагов этого модуля.
fn take_flags_copy() -> Vec<String> {
    let mut rest = Vec::new();
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        let lower = a.to_lowercase();
        if lower == "--gpu" {
            it.next();
        } else if !(lower == "--safe" || lower == "--low" || lower.starts_with("--gpu=") || lower.starts_with("--gpu-retry=")) {
            rest.push(a);
        }
    }
    rest
}

/// Окно с сообщением, не останавливая игру (в Windows; в других системах — только журнал).
fn message_later(caption: &str, text: &str) {
    let (caption, text) = (caption.to_string(), text.to_string());
    let _ = std::thread::Builder::new().name("gpu-message".into()).spawn(move || crate::launcher::message_box(&caption, &text));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Система, что спит, пока видеокарта не вернёт картинку экрана, выполняется в потоке своего
    /// расписания. Из общей очереди её иногда забирал поток игры, и вставал весь кадр
    /// (`WaitsMarker` в `vendor/bevy_ecs`).
    #[test]
    fn waiting_system_stays_on_the_thread_of_its_schedule() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        #[derive(Resource, Default)]
        struct Elsewhere([AtomicUsize; 2]);
        fn look<const K: usize>(home: In<std::thread::ThreadId>, out: Res<Elsewhere>) {
            if std::thread::current().id() != *home {
                out.0[K].fetch_add(1, Ordering::Relaxed);
            }
        }
        let mut world = World::new();
        world.init_resource::<Elsewhere>();
        let here = std::thread::current().id();
        let busy = || std::thread::sleep(std::time::Duration::from_micros(200));
        let mut schedule = Schedule::default();
        schedule.add_systems((busy, busy, (move || here).pipe(look::<0>), (move |_: bevy::ecs::system::WaitsMarker| here).pipe(look::<1>)));
        (0..60).for_each(|_| schedule.run(&mut world));
        let [free, waiting] = &world.resource::<Elsewhere>().0;
        assert!(free.load(Ordering::Relaxed) > 0, "обычные системы — в потоках общего пула");
        assert_eq!(waiting.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn flags_are_taken_out() {
        let rest = take_flags(vec!["host".into(), "--gpu=gl".into(), "5000".into(), "--safe".into(), "--gpu-retry=2".into()]);
        assert_eq!(rest, vec!["host".to_string(), "5000".to_string()]);
        let f = flags();
        assert!(f.safe);
        assert_eq!(f.api, Some(Api::Gl));
        assert_eq!(f.retry, 2);
    }

    #[test]
    fn next_api_order() {
        let mut c = Check::default();
        assert_eq!(next_api(&c), Some(Api::Auto));
        c.fail(Api::Vulkan);
        assert_eq!(next_api(&c), Some(Api::Dx12));
        c.fail(Api::Dx12);
        assert_eq!(next_api(&c), Some(Api::Gl));
        c.fail(Api::Gl);
        assert_eq!(next_api(&c), None);
    }

    #[test]
    fn black_frame_is_black() {
        use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
        let black = Image::new_fill(Extent3d { width: 256, height: 128, depth_or_array_layers: 1 }, TextureDimension::D2, &[0, 0, 0, 255], TextureFormat::Bgra8UnormSrgb, default());
        assert_eq!(lit_pixels(&black).0, 0);
        let menu = Image::new_fill(Extent3d { width: 256, height: 128, depth_or_array_layers: 1 }, TextureDimension::D2, &[90, 120, 140, 255], TextureFormat::Bgra8UnormSrgb, default());
        let (lit, total) = lit_pixels(&menu);
        assert_eq!(lit, total);
    }
}

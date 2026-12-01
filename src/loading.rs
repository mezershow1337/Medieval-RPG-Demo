//! Экран загрузки: в мир пускаем только с готовой картинкой.
//!
//! Без него после «Создать игру» / «Подключиться» игрок сразу оказывался в городе, а видеокарта
//! ещё собирала шейдеры (на RX 9070 — больше минуты) и в фоне считались мип-уровни текстур:
//! дома и люди стояли серые (у картинки ещё нет мипов — видеокарта рисует белую заглушку),
//! часть мира не рисовалась вовсе.
//!
//! Теперь вход идёт в три шага, и всё это время экран закрыт заставкой с полосой:
//! 1. **Мир** (до подключения к серверу): ждём модели (glb), текстуры материалов и их мипы, а
//!    камера ожидания облетает город — сверху и с улицы, — чтобы видеокарта собрала шейдеры
//!    всего, что игрок увидит. К серверу подключаемся, только когда очередь шейдеров пуста.
//! 2. **Подключение**: билет, приветствие сервера.
//! 3. **Прибытие**: камера уже у игрока; догружаем то, что пришло с сервера (люди, вещи), и
//!    шейдеры вида от первого лица. Потом заставка уходит и мышь захватывается.
//!
//! Если ждать надоело, через 20 с появляется «Войти сейчас». В фоновых запусках (снимки,
//! обходы `MRPG_SHOT`/`MRPG_TOUR`/`MRPG_CAM`) и с `MRPG_LOADING=0` экрана нет.

use std::collections::HashSet;
use std::sync::Mutex;

use bevy::asset::{LoadState, RecursiveDependencyLoadState, UntypedAssetId};
use bevy::pbr::{ExtendedMaterial, MaterialExtension};
use bevy::prelude::*;
use bevy::world_serialization::WorldAssetRoot;

use crate::ui_theme::{ink, theme};

pub struct LoadingPlugin;

impl Plugin for LoadingPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Loading>().add_systems(Update, (sweep_camera, measure, overlay).chain().after(crate::menu::MenuSet));
    }
}

/// Модели, которые грузятся не через `WorldAssetRoot` (сами разбираются в меши): их отмечают здесь.
static TRACKED: Mutex<Vec<UntypedAssetId>> = Mutex::new(Vec::new());

/// Отметить загрузку, без которой в мир не пускаем (glb людей, деревьев, рыб…).
pub fn track(id: impl Into<UntypedAssetId>) {
    if let Ok(mut v) = TRACKED.lock() {
        v.push(id.into());
    }
}

/// Свои часы загрузки (секунды с первого вызова): шаги начинает меню, у него время игры, не реальное.
fn clock() -> f32 {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    START.get_or_init(std::time::Instant::now).elapsed().as_secs_f32()
}

/// Нужен ли экран загрузки в этом запуске.
pub fn gate_enabled() -> bool {
    !crate::settings::background_run() && std::env::var_os("MRPG_CAM").is_none() && !std::env::var("MRPG_LOADING").is_ok_and(|v| v == "0")
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Stage {
    #[default]
    Off,
    /// До подключения: модели, текстуры, шейдеры города.
    World,
    /// Подключаемся к серверу.
    Joining,
    /// Сервер принял, камера у игрока — догружаем людей и вид от первого лица.
    Arrival,
}

#[derive(Default, Clone, Copy, Debug)]
struct Stats {
    /// (готово, всего)
    models: (usize, usize),
    textures: (usize, usize),
    mips: usize,
    /// готово, собирается, с ошибкой
    pipes: [u64; 3],
    booted: bool,
}

impl Stats {
    fn clear(&self) -> bool {
        self.booted && self.models.0 == self.models.1 && self.textures.0 == self.textures.1 && self.mips == 0 && self.pipes[1] == 0
    }
}

#[derive(Resource, Default)]
pub struct Loading {
    pub stage: Stage,
    /// Начало всей загрузки и текущего шага (реальные секунды).
    began: f32,
    since: f32,
    /// Сколько секунд подряд всё готово.
    quiet: f32,
    /// Всё готово — можно дальше.
    pub ready: bool,
    /// Сколько облётов города сделала камера ожидания (шаг «Мир»).
    turned: f32,
    has_camera: bool,
    /// Показанная доля полосы (не убывает).
    shown: f32,
    /// Игрок нажал «Войти сейчас».
    skip: bool,
    stats: Stats,
    /// Уже записали в журнал, сколько шёл шаг.
    logged: bool,
}

/// Облётов города перед подключением: сверху и с улицы.
const SWEEPS: f32 = 2.0;
/// Секунд на один облёт.
const SWEEP_SECS: f32 = 6.0;
/// Сколько секунд подряд всё должно быть готово.
const QUIET_SECS: f32 = 1.5;
/// Когда показать «Войти сейчас».
const SKIP_AFTER: f32 = 20.0;
/// Дольше этого не держим ни при каких условиях (зависшая очередь шейдеров и т. п.).
const GIVE_UP_SECS: f32 = 300.0;

impl Loading {
    pub fn active(&self) -> bool {
        self.stage != Stage::Off
    }

    /// Начать загрузку (шаг «Мир»).
    pub fn begin(&mut self) {
        let now = clock();
        *self = Loading { stage: Stage::World, began: now, since: now, ..default() };
        crate::gpu::watch_pipelines(true);
        crate::gpu::note("Загрузка: ждём модели, текстуры и шейдеры города, потом подключаемся");
    }

    /// Перейти к шагу (подключение, прибытие). Без шага «Мир» (повторное подключение) — начать с этого.
    pub fn set_stage(&mut self, stage: Stage) {
        let now = clock();
        if self.stage == Stage::Off {
            self.began = now;
            self.shown = 0.0;
            self.skip = false;
        }
        crate::gpu::note(&format!("Загрузка: {:?} готово за {:.0} с, дальше {:?}", self.stage, now - self.since, stage));
        self.stage = stage;
        self.since = now;
        self.quiet = 0.0;
        self.ready = false;
        self.logged = false;
        crate::gpu::watch_pipelines(true);
    }

    pub fn finish(&mut self) {
        let now = clock();
        if self.stage != Stage::Off {
            crate::gpu::note(&format!("Загрузка окончена за {:.0} с ({})", now - self.began, self.describe()));
        }
        self.stage = Stage::Off;
        self.ready = false;
        crate::gpu::watch_pipelines(false);
    }

    pub fn skip(&mut self) {
        self.skip = true;
    }

    fn describe(&self) -> String {
        let s = &self.stats;
        format!(
            "модели {}/{}, текстуры {}/{}, мипы в работе {}, шейдеры: готово {}, собирается {}, с ошибкой {}",
            s.models.0, s.models.1, s.textures.0, s.textures.1, s.mips, s.pipes[0], s.pipes[1], s.pipes[2]
        )
    }

    /// Доля полосы для текущего шага (0..1) без сглаживания.
    fn target(&self, now: f32) -> f32 {
        let s = &self.stats;
        let part = |(done, all): (usize, usize)| if all == 0 { 1.0 } else { done as f32 / all as f32 };
        let assets = part(s.models).min(part(s.textures)) * if s.mips > 0 { 0.9 } else { 1.0 };
        let pipes = if s.pipes[0] + s.pipes[1] == 0 { 0.0 } else { s.pipes[0] as f32 / (s.pipes[0] + s.pipes[1]) as f32 };
        let quiet = (self.quiet / QUIET_SECS).min(1.0);
        match self.stage {
            Stage::Off => 1.0,
            Stage::World => {
                let sweep = if self.has_camera { (self.turned / SWEEPS).min(1.0) } else { 1.0 };
                0.78 * (0.35 * assets + 0.3 * pipes + 0.3 * sweep + 0.05 * quiet)
            }
            // Подключение — секунды; полоса идёт сама, но не дальше своего отрезка.
            Stage::Joining => 0.78 + 0.07 * (1.0 - (-(now - self.since) / 2.0).exp()),
            Stage::Arrival => 0.85 + 0.15 * (0.45 * assets + 0.45 * pipes + 0.1 * quiet),
        }
    }
}

/// Шаг «Мир»: камера ожидания облетает город (сверху, потом по улицам), чтобы видеокарта
/// собрала шейдеры всего, что попадёт в кадр в игре.
fn sweep_camera(mut loading: ResMut<Loading>, time: Res<Time<Real>>, mut cams: Query<&mut Transform, With<crate::client::WaitingCamera>>) {
    if loading.stage != Stage::World {
        return;
    }
    loading.has_camera = !cams.is_empty();
    if cams.is_empty() || !crate::gpu::booted() {
        return;
    }
    // Пока очередь шейдеров длинная, камера медленнее: не убегает от того, что ещё не собрано.
    let busy = crate::gpu::pipeline_counts()[1];
    let speed = if busy > 40 { 0.35 } else { 1.0 };
    loading.turned = (loading.turned + time.delta_secs() * speed / SWEEP_SECS).min(SWEEPS + 1.0);
    let center = crate::level::spawn_point(0) + Vec3::Y * 4.0;
    let lap = loading.turned.floor();
    let a = loading.turned.fract() * std::f32::consts::TAU + 2.2;
    let dir = Vec3::new(a.cos(), 0.0, a.sin());
    let (eye, target) = if lap < 1.0 || lap >= SWEEPS {
        // Сверху: весь город, стены, порт, горы.
        (center + dir * 75.0 + Vec3::Y * 34.0, center)
    } else {
        // С улицы, взгляд наружу: вблизи — подробные модели, трава, люди, вещи на прилавках.
        let eye = center + dir * 14.0 + Vec3::Y * 0.5;
        let eye = Vec3::new(eye.x, crate::level::ground_y(eye.x, eye.z) + 1.7, eye.z);
        (eye, eye + dir * 30.0 - Vec3::Y * 3.0)
    };
    for mut t in &mut cams {
        *t = Transform::from_translation(eye).looking_at(target, Vec3::Y);
    }
}

/// Сколько картинок материалов ещё не готово: (готово, всего), без повторов.
fn count_material_images<'a>(server: &AssetServer, images: &Assets<Image>, seen: &mut HashSet<AssetId<Image>>, done: &mut usize, mats: impl Iterator<Item = &'a StandardMaterial>) {
    for m in mats {
        let all = [&m.base_color_texture, &m.emissive_texture, &m.metallic_roughness_texture, &m.normal_map_texture, &m.occlusion_texture, &m.depth_map];
        for h in all.into_iter().flatten() {
            let id = h.id();
            if !seen.insert(id) {
                continue;
            }
            let ready = match server.get_load_state(id) {
                // Не из файла (собрана в коде) — готова, как только лежит в хранилище.
                None => images.contains(id),
                Some(LoadState::Loaded) | Some(LoadState::Failed(_)) => true,
                Some(_) => false,
            };
            if ready {
                *done += 1;
            }
        }
    }
}

fn bases<E: MaterialExtension>(assets: &Assets<ExtendedMaterial<StandardMaterial, E>>) -> impl Iterator<Item = &StandardMaterial> {
    assets.iter().map(|(_, m)| &m.base)
}

#[allow(clippy::too_many_arguments)]
fn measure(
    mut loading: ResMut<Loading>,
    time: Res<Time<Real>>,
    server: Res<AssetServer>,
    images: Res<Assets<Image>>,
    roots: Query<&WorldAssetRoot>,
    std_mats: Res<Assets<StandardMaterial>>,
    surface: Res<Assets<crate::graphics::SurfaceMaterial>>,
    water: Res<Assets<crate::sky::WaterMaterial>>,
    foliage: Res<Assets<crate::vegetation::FoliageMaterial>>,
    sea: Res<Assets<crate::sea_life::SeaLifeMaterial>>,
) {
    if !loading.active() {
        return;
    }
    let now = clock();
    // Модели: корни сцен (дома, вещи, люди) и отмеченные glb.
    let model_ready = |id: UntypedAssetId| match server.get_load_states(id) {
        None => true,
        Some((LoadState::Failed(_), _, _)) => true,
        Some((_, _, RecursiveDependencyLoadState::Failed(_))) => true,
        Some((LoadState::Loaded, _, RecursiveDependencyLoadState::Loaded)) => true,
        // Ручка отпущена, грузить никто не просит.
        Some((LoadState::NotLoaded, _, _)) => true,
        Some(_) => false,
    };
    let mut ids: HashSet<UntypedAssetId> = roots.iter().map(|r| r.0.id().untyped()).collect();
    if let Ok(t) = TRACKED.lock() {
        ids.extend(t.iter().copied());
    }
    let models = (ids.iter().filter(|id| model_ready(**id)).count(), ids.len());
    // Текстуры всех материалов мира.
    let mut seen = HashSet::new();
    let mut done = 0;
    count_material_images(&server, &images, &mut seen, &mut done, std_mats.iter().map(|(_, m)| m));
    count_material_images(&server, &images, &mut seen, &mut done, bases(&surface));
    count_material_images(&server, &images, &mut seen, &mut done, bases(&water));
    count_material_images(&server, &images, &mut seen, &mut done, bases(&foliage));
    count_material_images(&server, &images, &mut seen, &mut done, bases(&sea));
    loading.stats = Stats { models, textures: (done, seen.len()), mips: crate::textures::mips_pending(), pipes: crate::gpu::pipeline_counts(), booted: crate::gpu::booted() };

    if loading.stats.clear() {
        loading.quiet += time.delta_secs();
    } else {
        loading.quiet = 0.0;
    }
    let swept = loading.stage != Stage::World || !loading.has_camera || loading.turned >= SWEEPS;
    let settled = loading.quiet >= QUIET_SECS && swept && now - loading.since > 0.5;
    let ready = match loading.stage {
        Stage::Off | Stage::Joining => false,
        Stage::World | Stage::Arrival => settled || loading.skip || now - loading.began > GIVE_UP_SECS,
    };
    if ready && !loading.logged {
        loading.logged = true;
        let why = if settled { "всё готово" } else if loading.skip { "игрок нажал «Войти сейчас»" } else { "ждали слишком долго" };
        crate::gpu::note(&format!("Загрузка: шаг {:?} за {:.0} с — {why} ({})", loading.stage, now - loading.since, loading.describe()));
    }
    loading.ready = ready;
    // Полоса: плавно и только вперёд.
    let target = if ready && loading.stage == Stage::Arrival { 1.0 } else { loading.target(now).min(0.99) };
    if target > loading.shown {
        let k = (time.delta_secs() * 3.0).min(1.0);
        loading.shown += (target - loading.shown) * k;
    }
}

// ---------------------------------------------------------------- заставка

/// Корень заставки.
#[derive(Component)]
struct LoadingRoot;

#[derive(Component)]
enum Live {
    Step,
    Detail,
    Bar,
    Percent,
    Tip,
    Skip,
    Cancel,
}

/// Кнопки заставки (нажатия разбирает меню: отмена сбрасывает подключение).
#[derive(Component, Clone, Copy, PartialEq, Eq, Debug)]
pub enum LoadingAct {
    Cancel,
    Skip,
}

/// Советы на заставке — по очереди.
const TIPS: &[&str] = &[
    "Травы без знаний — просто травы: названия и свойства открывают книги, свитки и учителя.",
    "Удар держат стойкой: правая кнопка мыши. Вовремя отбитый удар даёт ответный.",
    "Торговцы в порту платят за привозное больше, чем на агоре, но и стража там строже.",
    "Читать учат грамматисты: сначала азбука на восковой табличке, потом чтение и письмо.",
    "Ночью ворота цитадели запирают на засов, а улицы освещают только факелы.",
    "Тяжёлая ноша замедляет: смотрите на вес в сумке, прежде чем тащить добычу.",
    "Кузнец, винодел, лекарь — любое ремесло можно выучить у мастера или по книгам.",
    "F5 — быстрое сохранение, Esc — пауза и настройки.",
    "Украденное узнают: свидетели зовут стражу, а хозяин помнит свою вещь.",
    "Корабли в гавань приходят с ладаном, серой, квасцами и пряностями — за ними к купцам.",
];
const TIP_SECS: f32 = 7.0;

fn step_text(stage: Stage, s: &Stats) -> &'static str {
    match stage {
        Stage::Off => "",
        Stage::World if !s.booted => "Готовим видеокарту…",
        Stage::World if s.models.0 < s.models.1 || s.textures.0 < s.textures.1 => "Подгружаем модели и текстуры…",
        Stage::World if s.mips > 0 => "Готовим текстуры к показу вдали…",
        Stage::World => "Видеокарта собирает шейдеры города…",
        Stage::Joining => "Подключаемся к серверу…",
        Stage::Arrival if s.pipes[1] > 0 => "Входим в город: собираем шейдеры…",
        Stage::Arrival => "Входим в город: догружаем жителей и вещи…",
    }
}

fn overlay(mut commands: Commands, loading: Res<Loading>, roots: Query<Entity, With<LoadingRoot>>, mut live: Query<(&Live, Option<&mut Text>, Option<&mut Node>)>) {
    if !loading.active() {
        for e in &roots {
            commands.entity(e).despawn();
        }
        return;
    }
    let now = clock();
    if roots.is_empty() {
        spawn_overlay(&mut commands);
        return;
    }
    let s = &loading.stats;
    let tip = TIPS[((now - loading.began).max(0.0) / TIP_SECS) as usize % TIPS.len()];
    let detail = format!(
        "Модели {} / {}   ·   текстуры {} / {}{}   ·   шейдеры: готово {}{}",
        s.models.0,
        s.models.1,
        s.textures.0,
        s.textures.1,
        if s.mips > 0 { format!(" (в работе {})", s.mips) } else { String::new() },
        s.pipes[0],
        if s.pipes[1] > 0 { format!(", собирается {}", s.pipes[1]) } else { String::new() },
    );
    let can_skip = now - loading.began > SKIP_AFTER && loading.stage != Stage::Joining;
    for (what, text, node) in &mut live {
        match what {
            Live::Step => set_text(text, step_text(loading.stage, s)),
            Live::Detail => set_text(text, &detail),
            Live::Percent => set_text(text, &format!("{:.0} %", loading.shown * 100.0)),
            Live::Tip => set_text(text, tip),
            Live::Bar => {
                if let Some(mut n) = node {
                    let w = percent(loading.shown.clamp(0.0, 1.0) * 100.0);
                    if n.width != w {
                        n.width = w;
                    }
                }
            }
            Live::Skip => show(node, can_skip),
            // Отменить можно, пока не вошли (в городе уже — только через паузу).
            Live::Cancel => show(node, loading.stage != Stage::Arrival),
        }
    }
}

fn set_text(text: Option<Mut<Text>>, s: &str) {
    if let Some(mut t) = text
        && t.0 != s
    {
        t.0 = s.to_string();
    }
}

fn show(node: Option<Mut<Node>>, on: bool) {
    let want = if on { Display::Flex } else { Display::None };
    if let Some(mut n) = node
        && n.display != want
    {
        n.display = want;
    }
}

fn spawn_overlay(commands: &mut Commands) {
    let th = theme();
    commands
        .spawn((
            LoadingRoot,
            Node {
                width: percent(100),
                height: percent(100),
                position_type: PositionType::Absolute,
                flex_direction: FlexDirection::Column,
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            // Непрозрачно: недогруженный мир за заставкой не виден.
            BackgroundColor(Color::srgb(0.045, 0.036, 0.03)),
            GlobalZIndex(300),
        ))
        .with_children(|root| {
            // Затемнение к краям, как у окон меню.
            root.spawn((Node { width: percent(100), height: percent(100), position_type: PositionType::Absolute, ..default() }, th.backdrop()));
            root.spawn((
                Node {
                    width: px(760),
                    max_width: percent(92),
                    flex_direction: FlexDirection::Column,
                    align_items: AlignItems::Center,
                    padding: UiRect::axes(px(56), px(44)),
                    row_gap: px(14),
                    ..default()
                },
                th.skin(crate::ui_theme::Skin::Wood),
            ))
            .with_children(|p| {
                p.spawn(th.title("Херсон", 64.0));
                p.spawn(th.text("Таврика, 510 год", 18.0, ink::DIM));
                th.divider(p);
                p.spawn((Live::Step, th.bold("Готовим мир…", 22.0, ink::TEXT), TextLayout::justify(Justify::Center)));
                p.spawn(Node { width: percent(100), align_items: AlignItems::Center, column_gap: px(14), ..default() }).with_children(|r| {
                    th.bar(r, Node { flex_grow: 1.0, height: px(26), ..default() }, 0.0, ink::GOLD, Live::Bar);
                    r.spawn((Live::Percent, th.bold("0 %", 18.0, ink::GOLD), Node { width: px(56), ..default() }, TextLayout::justify(Justify::Right)));
                });
                p.spawn((Live::Detail, th.text("", 14.0, ink::DIM), TextLayout::justify(Justify::Center)));
                th.divider(p);
                p.spawn((Live::Tip, th.text(TIPS[0], 17.0, ink::TEXT), TextLayout::justify(Justify::Center), Node { min_height: px(48), ..default() }));
                p.spawn(Node { column_gap: px(16), margin: UiRect::top(px(6)), ..default() }).with_children(|r| {
                    th.button_sized(r, "Отмена", 17.0, LoadingAct::Cancel, true).insert((Live::Cancel, Node { width: px(220), min_height: px(42), justify_content: JustifyContent::Center, align_items: AlignItems::Center, ..default() }));
                    th.button_sized(r, "Войти сейчас", 17.0, LoadingAct::Skip, true)
                        .insert((Live::Skip, Node { width: px(220), min_height: px(42), justify_content: JustifyContent::Center, align_items: AlignItems::Center, display: Display::None, ..default() }));
                });
            });
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bar_goes_forward_through_stages() {
        let mut l = Loading { stage: Stage::World, has_camera: true, ..default() };
        l.stats = Stats { models: (10, 10), textures: (100, 100), mips: 0, pipes: [200, 0, 0], booted: true };
        l.turned = SWEEPS;
        l.quiet = QUIET_SECS;
        let world = l.target(0.0);
        assert!(world > 0.7 && world <= 0.78 + 1e-4, "{world}");
        l.stage = Stage::Joining;
        let join = l.target(10.0);
        assert!(join >= world && join <= 0.85);
        l.stage = Stage::Arrival;
        let arrive = l.target(10.0);
        assert!(arrive > join && arrive <= 1.0 + 1e-4);
    }

    #[test]
    fn busy_queue_is_not_clear() {
        let mut s = Stats { models: (3, 3), textures: (5, 5), mips: 0, pipes: [10, 0, 1], booted: true };
        assert!(s.clear(), "ошибочные шейдеры не держат загрузку");
        s.pipes[1] = 2;
        assert!(!s.clear());
        s.pipes[1] = 0;
        s.mips = 1;
        assert!(!s.clear());
        s.mips = 0;
        s.booted = false;
        assert!(!s.clear());
    }
}

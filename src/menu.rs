//! Главное меню, подключение, настройки и пауза — прямо в окне игры (без консоли).
//!
//! За меню виден Херсонес на закате: камера ожидания медленно облетает город.
//! Оформление — порфир, золото и пергамент, как в византийских рукописях VI века.

#![allow(deprecated)] // Interaction: в Bevy 0.20 помечен устаревшим, но работает и проще.

use crate::appearance::{Folk, Look, LookField};
use crate::start_kit::{KitField, StartKit};
use crate::client::NetState;
use crate::loading::{Loading, LoadingAct, Stage};
use crate::inventory_ui::UiFonts;
use crate::ui_theme::{Appear, Skin, ink, theme};
use crate::protocol::{DEFAULT_PORT, PROTOCOL_ID, connection_config};
use crate::settings::{DRAW_DISTANCES, Preset, RENDER_SCALES, Settings};
use bevy::input_focus::tab_navigation::TabIndex;
use bevy::input_focus::{AutoFocus, InputFocus};
use bevy::prelude::*;
use bevy::text::{EditableText, FontSize, TextCursorStyle};
use bevy::ui_widgets::TextInput;
use bevy::window::{CursorGrabMode, CursorOptions, PrimaryWindow};
use bevy_renet::RenetClient;
use bevy_renet::netcode::{ClientAuthentication, ConnectToken, NETCODE_KEY_BYTES, NetcodeClientTransport};
use std::net::{SocketAddr, UdpSocket};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

/// С чего начинать: меню или сразу хост / подключение (из командной строки).
#[derive(Resource, Clone, Copy, Debug)]
pub enum Start {
    Menu,
    Host(u16),
    /// Загрузить слот сохранения и стать хостом (так игра перезапускается из «Загрузить игру»).
    Load(u16, u8),
    Join(SocketAddr),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Screen {
    /// Меню закрыто — идёт игра.
    None,
    Main,
    Join,
    Connecting,
    Settings,
    /// Облик персонажа (до входа в игру).
    Look,
    Pause,
    /// Выбор слота: сохранить игру (хозяин).
    Save,
    /// Выбор слота: загрузить игру (главное меню или хозяин в игре).
    Load,
    /// Сервер пропал посреди игры.
    Lost,
}

#[derive(Resource)]
pub struct MenuState {
    pub screen: Screen,
    /// Куда вернуться из настроек.
    back: Screen,
    /// Игра началась (сервер прислал приветствие).
    pub in_game: bool,
    /// Этот компьютер — хост (сервер запущен в этом процессе).
    pub hosting: bool,
    /// Текст ошибки на экране подключения.
    error: Option<String>,
    /// Когда начали подключаться (для тайм-аута).
    connect_started: f32,
    /// Адрес ищется в фоне (DNS), чтобы окно не замирало.
    resolving: Option<Arc<Mutex<Option<Result<SocketAddr, String>>>>>,
    /// Строка адреса, которую сейчас ищем (запомнится при успехе).
    pending_address: String,
    /// В окне облика камера показывает лицо крупно.
    look_zoom: bool,
    /// Открыта вкладка стартового набора (`MRPG_KIT=1` — сразу на ней).
    kit_tab: bool,
    /// «Новый мир» нажат один раз — ждём подтверждения.
    confirm_new: bool,
    /// Когда сохранены слоты (чтобы окно слотов обновилось, как только сервер запишет слот).
    slots_seen: Vec<u64>,
    /// Подключение ждёт экрана загрузки (адрес, ник, облик): к серверу — когда мир готов.
    deferred: Option<(SocketAddr, String, (Look, StartKit))>,
    /// Мир уже загружен (повторное подключение после ошибки не ждёт его снова).
    world_ready: bool,
}

/// Системы меню (экран загрузки идёт после них).
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct MenuSet;

impl MenuState {
    pub fn is_open(&self) -> bool {
        self.screen != Screen::None
    }
}

pub struct MenuPlugin;

impl Plugin for MenuPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(MenuState {
            screen: Screen::Main,
            back: Screen::Main,
            in_game: false,
            hosting: false,
            error: None,
            connect_started: 0.0,
            resolving: None,
            pending_address: String::new(),
            look_zoom: std::env::var("MRPG_LOOK_ZOOM").is_ok(),
            kit_tab: std::env::var("MRPG_KIT").is_ok(),
            confirm_new: false,
            slots_seen: Vec::new(),
            deferred: None,
            world_ready: false,
        })
        .add_systems(Startup, begin.after(crate::inventory_ui::setup_fonts))
        .add_systems(PreUpdate, (escape_key, quick_save_key).after(bevy::input::InputSystems))
        .add_systems(Update, (sync_name, highlight_focused_field, handle_buttons, loading_buttons, submit_on_enter, poll_resolve, release_world, watch_connection, watch_slots, rebuild, orbit_camera, hud_visibility, cursor_in_menu).chain().in_set(MenuSet))
        .add_systems(Update, look_preview.in_set(crate::rig::PoseSet));
    }
}

// ---------------------------------------------------------------------------
// Подключение
// ---------------------------------------------------------------------------

fn begin(mut commands: Commands, start: Res<Start>, mut menu: ResMut<MenuState>, mut net: ResMut<NetState>, time: Res<Time>, settings: Res<Settings>, mut loading: ResMut<Loading>) {
    let name = settings.nickname.clone();
    match *start {
        // MRPG_MENU=settings|join — открыть экран сразу (для снимков меню в облаке).
        Start::Menu => {
            menu.screen = match std::env::var("MRPG_MENU").as_deref() {
                Ok("settings") => Screen::Settings,
                Ok("join") => Screen::Join,
                Ok("look") => Screen::Look,
                Ok("load") => Screen::Load,
                _ => Screen::Main,
            }
        }
        Start::Host(port) => host(&mut commands, &mut menu, &mut net, &time, &mut loading, port, &name, (settings.look, settings.kit), None),
        Start::Load(port, slot) => host(&mut commands, &mut menu, &mut net, &time, &mut loading, port, &name, (settings.look, settings.kit), Some(slot)),
        Start::Join(addr) => {
            menu.screen = Screen::Join;
            connect(&mut commands, &mut menu, &mut net, &time, &mut loading, addr, &name, (settings.look, settings.kit));
        }
    }
}

/// Запустить сервер в этом процессе и подключиться к нему. `load` — сначала положить на место
/// текущей игры файлы этого слота сохранения (см. `saves.rs`).
#[allow(clippy::too_many_arguments)]
fn host(commands: &mut Commands, menu: &mut MenuState, net: &mut NetState, time: &Time, loading: &mut Loading, port: u16, name: &str, look: (Look, StartKit), load: Option<u8>) {
    if !menu.hosting {
        // После «Загрузить игру» прежнее окно ещё закрывается и держит порт — ждём его.
        let mut bound = crate::server::bind_socket(port);
        let started = std::time::Instant::now();
        while load.is_some() && bound.is_err() && started.elapsed().as_secs() < 20 {
            std::thread::sleep(std::time::Duration::from_millis(250));
            bound = crate::server::bind_socket(port);
        }
        match bound {
            Ok(socket) => {
                // Порт свободен — значит, прежний сервер уже не пишет свои файлы: кладём слот.
                if let Some(slot) = load {
                    match crate::saves::load_slot(slot) {
                        Ok(meta) => info!("Загружено: {} ({} {})", crate::saves::slot_name(slot), meta.date, meta.time),
                        Err(e) => warn!("Не удалось загрузить: {e}"),
                    }
                }
                // Секрет хозяина: консоль разработчика даёт читы только этому окну (см. console_net.rs).
                crate::console_net::make_host_token();
                std::thread::Builder::new()
                    .name("server".into())
                    .stack_size(16 * 1024 * 1024)
                    .spawn(move || crate::server::run(socket, false))
                    .expect("не удалось запустить сервер");
                menu.hosting = true;
            }
            Err(e) => {
                menu.screen = Screen::Main;
                menu.error = Some(format!("Порт {port} занят ({e}). Возможно, игра или сервер уже запущены."));
                let _ = load;
                return;
            }
        }
    }
    menu.back = Screen::Main;
    connect(commands, menu, net, time, loading, SocketAddr::from(([127, 0, 0, 1], port)), name, look);
}

/// Сколько секунд тишины от другой стороны терпим, прежде чем считать связь потерянной.
/// `MRPG_NET_TIMEOUT=секунды` — дольше (для снимков на программном рендере, где кадр идёт минуту).
const CONNECTION_TIMEOUT_SECS: i32 = 60;

fn connection_timeout() -> i32 {
    std::env::var("MRPG_NET_TIMEOUT").ok().and_then(|s| s.parse().ok()).filter(|s| *s >= CONNECTION_TIMEOUT_SECS).unwrap_or(CONNECTION_TIMEOUT_SECS)
}
/// Срок жизни билета: с запасом, чтобы часы хоста и друга могли расходиться до часа.
const CONNECT_TOKEN_EXPIRE_SECS: u64 = 3600;

/// Профиль с диска (ключ хозяина) с ником из меню.
fn profile_with_name(name: &str, look: (Look, StartKit)) -> crate::estates::Profile {
    let mut p = crate::estates::local_profile();
    p.look = look.0;
    // `MRPG_START_KIT` (для снимков) важнее набора из настроек.
    if std::env::var("MRPG_START_KIT").is_err() {
        p.kit = look.1;
    }
    let nick = crate::protocol::clean_name(name);
    if !nick.is_empty() {
        p.name = nick;
    }
    p
}

/// Подключиться к серверу. С экраном загрузки сначала грузится мир (модели, текстуры, шейдеры),
/// и только потом уходит билет — см. `loading.rs` и [`release_world`].
#[allow(clippy::too_many_arguments)]
fn connect(commands: &mut Commands, menu: &mut MenuState, net: &mut NetState, time: &Time, loading: &mut Loading, addr: SocketAddr, name: &str, look: (Look, StartKit)) {
    if crate::loading::gate_enabled() && !menu.in_game {
        if !menu.world_ready {
            menu.deferred = Some((addr, name.to_string(), look));
            net.server_addr = Some(addr);
            net.error = None;
            menu.error = None;
            menu.screen = Screen::Connecting;
            if loading.stage != Stage::World {
                loading.begin();
            }
            return;
        }
        loading.set_stage(Stage::Joining);
    }
    let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default();
    let client_id = now.as_nanos() as u64;
    let transport = UdpSocket::bind(if crate::server::local_only() { "127.0.0.1:0" } else { "0.0.0.0:0" }).map_err(|e| e.to_string()).and_then(|socket| {
        // Билет подключения собираем сами, а не через ClientAuthentication::Unsecure: там таймаут
        // жёстко 15 с, и если игра у друга замирает дольше (первая загрузка уровня, компиляция
        // шейдеров, перетаскивание окна), сервер выкидывал его. Сервер работает в режиме
        // Unsecure — его ключ из нулей, тот же, что здесь. Ник едет в user_data.
        let token = ConnectToken::generate(
            now,
            PROTOCOL_ID,
            CONNECT_TOKEN_EXPIRE_SECS,
            client_id,
            connection_timeout(),
            vec![addr],
            // Постоянный профиль (ключ дома и ник): по ключу сервер узнаёт хозяина усадьбы.
            Some(&crate::estates::pack_profile(&profile_with_name(name, look))),
            &[0; NETCODE_KEY_BYTES],
        )
        .map_err(|e| e.to_string())?;
        NetcodeClientTransport::new(now, ClientAuthentication::Secure { connect_token: token }, socket).map_err(|e| e.to_string())
    });
    match transport {
        Ok(t) => {
            commands.insert_resource(RenetClient::new(connection_config()));
            commands.insert_resource(t);
            net.server_addr = Some(addr);
            net.error = None;
            menu.error = None;
            menu.screen = Screen::Connecting;
            menu.connect_started = time.elapsed_secs();
        }
        Err(e) => {
            loading.finish();
            menu.error = Some(format!("Не удалось открыть соединение: {e}"));
        }
    }
}

/// Бросить неудачное подключение: в следующий раз начнём с чистого клиента.
fn reset_connection(commands: &mut Commands) {
    commands.remove_resource::<NetcodeClientTransport>();
    commands.insert_resource(RenetClient::new(connection_config()));
}

fn start_resolve(menu: &mut MenuState, address: String) {
    let slot = Arc::new(Mutex::new(None));
    let out = slot.clone();
    let text = address.clone();
    std::thread::spawn(move || {
        let r = crate::launcher::resolve(&text);
        if let Ok(mut s) = out.lock() {
            *s = Some(r);
        }
    });
    menu.resolving = Some(slot);
    menu.pending_address = crate::launcher::clean(&address);
    menu.error = None;
}

fn poll_resolve(mut commands: Commands, mut menu: ResMut<MenuState>, mut net: ResMut<NetState>, mut settings: ResMut<Settings>, time: Res<Time>, mut loading: ResMut<Loading>) {
    let Some(slot) = menu.resolving.clone() else { return };
    let Some(result) = slot.lock().ok().and_then(|mut s| s.take()) else { return };
    menu.resolving = None;
    match result {
        Ok(addr) => {
            if settings.last_address != menu.pending_address {
                settings.last_address = menu.pending_address.clone();
                settings.save();
            }
            menu.back = Screen::Join;
            let name = settings.nickname.clone();
            connect(&mut commands, &mut menu, &mut net, &time, &mut loading, addr, &name, (settings.look, settings.kit));
        }
        Err(e) => menu.error = Some(format!("Не получилось: {e}. Проверьте адрес.")),
    }
}

/// Экран загрузки: мир готов — подключаемся к серверу.
fn release_world(mut commands: Commands, mut menu: ResMut<MenuState>, mut net: ResMut<NetState>, time: Res<Time>, mut loading: ResMut<Loading>) {
    if loading.stage != Stage::World || !loading.ready {
        return;
    }
    let Some((addr, name, look)) = menu.deferred.take() else { return };
    menu.world_ready = true;
    connect(&mut commands, &mut menu, &mut net, &time, &mut loading, addr, &name, look);
}

/// Кнопки экрана загрузки.
fn loading_buttons(mut commands: Commands, buttons: Query<(&Interaction, &LoadingAct), Changed<Interaction>>, mut menu: ResMut<MenuState>, mut net: ResMut<NetState>, mut loading: ResMut<Loading>) {
    for (i, act) in &buttons {
        if *i != Interaction::Pressed {
            continue;
        }
        match act {
            LoadingAct::Skip => loading.skip(),
            LoadingAct::Cancel => {
                if menu.in_game {
                    continue;
                }
                cancel_connect(&mut commands, &mut menu, &mut net, &mut loading);
            }
        }
    }
}

/// Бросить подключение (и загрузку перед ним) и вернуться в меню.
fn cancel_connect(commands: &mut Commands, menu: &mut MenuState, net: &mut NetState, loading: &mut Loading) {
    reset_connection(commands);
    net.server_addr = None;
    menu.deferred = None;
    loading.finish();
    menu.screen = if menu.back == Screen::Join { Screen::Join } else { Screen::Main };
}

#[allow(clippy::too_many_arguments)]
fn watch_connection(
    mut commands: Commands,
    mut menu: ResMut<MenuState>,
    mut net: ResMut<NetState>,
    client: Option<Res<RenetClient>>,
    transport: Option<Res<NetcodeClientTransport>>,
    time: Res<Time>,
    mut cursor: Single<&mut CursorOptions, With<PrimaryWindow>>,
    mut loading: ResMut<Loading>,
) {
    if menu.screen == Screen::Connecting {
        // Ещё грузим мир — к серверу не подключались.
        if menu.deferred.is_some() {
            return;
        }
        if net.my_id.is_some() {
            // Сервер принял: камера уже у игрока, но заставку держим, пока не догрузятся люди,
            // вещи и шейдеры вида от первого лица.
            if loading.active() {
                if loading.stage != Stage::Arrival {
                    loading.set_stage(Stage::Arrival);
                    menu.in_game = true;
                    menu.back = Screen::Pause;
                    return;
                }
                if client.as_ref().is_some_and(|c| c.is_disconnected()) {
                    loading.finish();
                    menu.screen = Screen::Lost;
                    return;
                }
                if !loading.ready {
                    return;
                }
                loading.finish();
            }
            // MRPG_MENU=pause|save|reload — сразу открыть паузу или слоты (снимки меню в облаке).
            menu.screen = match std::env::var("MRPG_MENU").as_deref() {
                Ok("pause") => Screen::Pause,
                Ok("save") => Screen::Save,
                Ok("reload") => Screen::Load,
                _ => Screen::None,
            };
            menu.back = Screen::Pause;
            menu.in_game = true;
            cursor.grab_mode = CursorGrabMode::Locked;
            cursor.visible = false;
            return;
        }
        let failed = transport.as_ref().and_then(|t| t.disconnect_reason()).map(|r| format!("{r:?}"));
        let failed = failed.or_else(|| net.error.clone()).or_else(|| client.as_ref().filter(|c| c.is_disconnected()).map(|_| "соединение закрыто".to_string()));
        let timeout = time.elapsed_secs() - menu.connect_started > 45.0;
        // Снимки с камеры ожидания (`MRPG_CAM`, `join` на пустой адрес) не бросают: без сервера
        // долгий обход иначе обрывается через 45 с.
        if (failed.is_some() || timeout) && std::env::var_os("MRPG_CAM").is_none() {
            let why = failed.unwrap_or_else(|| "сервер не отвечает 45 секунд".into());
            let addr = net.server_addr.map(|a| a.to_string()).unwrap_or_default();
            menu.error = Some(format!(
                "Не удалось подключиться к {addr}: {why}.\nПроверьте адрес, что хост запустил игру и туннель playit.gg, и что версии игры одинаковые."
            ));
            net.error = None;
            reset_connection(&mut commands);
            loading.finish();
            menu.screen = if menu.back == Screen::Join { Screen::Join } else { Screen::Main };
        }
    } else if menu.in_game && menu.screen != Screen::Lost && client.as_ref().is_some_and(|c| c.is_disconnected()) {
        menu.screen = Screen::Lost;
    }
}

// ---------------------------------------------------------------------------
// Клавиши
// ---------------------------------------------------------------------------

fn escape_key(keys: Res<ButtonInput<KeyCode>>, mut menu: ResMut<MenuState>, cursor: Single<&CursorOptions, With<PrimaryWindow>>) {
    if !keys.just_pressed(KeyCode::Escape) {
        return;
    }
    menu.screen = match menu.screen {
        // Esc в игре открывает паузу, только если мышь захвачена (не открыт инвентарь, торговля…).
        Screen::None if menu.in_game && cursor.grab_mode != CursorGrabMode::None => Screen::Pause,
        Screen::Pause => Screen::None,
        Screen::Settings | Screen::Save | Screen::Load => menu.back,
        Screen::Join | Screen::Look => Screen::Main,
        other => other,
    };
}

/// Сохранить: хозяин — в слот (`None` — только персонажа), друг — свой персонаж у хоста.
fn send_save(client: Option<&mut RenetClient>, menu: &MenuState, slot: Option<u8>) {
    let Some(client) = client.filter(|c| c.is_connected()) else { return };
    let (slot, token) = if menu.hosting { (slot, crate::console_net::host_token()) } else { (None, 0) };
    client.send_message(crate::protocol::CH_RELIABLE, crate::protocol::encode(&crate::protocol::ClientMessage::SaveGame { slot, token }));
}

/// F5 — быстрое сохранение.
fn quick_save_key(keys: Res<ButtonInput<KeyCode>>, menu: Res<MenuState>, mut client: Option<ResMut<RenetClient>>) {
    if keys.just_pressed(KeyCode::F5) && menu.in_game && matches!(menu.screen, Screen::None | Screen::Pause | Screen::Save) {
        send_save(client.as_deref_mut(), &menu, Some(crate::saves::QUICK_SLOT));
    }
}

/// Пока открыто окно слотов — раз в секунду смотрим, не появилось ли новое сохранение.
fn watch_slots(time: Res<Time>, mut menu: ResMut<MenuState>, mut next: Local<f32>) {
    if !matches!(menu.screen, Screen::Save | Screen::Load) || time.elapsed_secs() < *next {
        return;
    }
    *next = time.elapsed_secs() + 1.0;
    let seen: Vec<u64> = crate::saves::all_slots().iter().map(|(_, m)| m.as_ref().map_or(0, |m| m.saved_at)).collect();
    if seen != menu.slots_seen {
        menu.slots_seen = seen;
    }
}

/// Загрузить слот посреди игры: перезапустить игру хостом с этим слотом (сервер со всем миром
/// живёт в этом процессе, и честнее всего начать его заново).
fn restart_with_slot(slot: u8, exit: &mut MessageWriter<AppExit>) {
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::process::Command::new(exe).args(["host", &DEFAULT_PORT.to_string(), "--load", &slot.to_string()]).spawn();
    }
    exit.write(AppExit::Success);
}

/// Enter в поле адреса — подключиться.
fn submit_on_enter(keys: Res<ButtonInput<KeyCode>>, mut menu: ResMut<MenuState>, field: Query<&EditableText, With<AddressField>>) {
    if menu.screen != Screen::Join || menu.resolving.is_some() || !(keys.just_pressed(KeyCode::Enter) || keys.just_pressed(KeyCode::NumpadEnter)) {
        return;
    }
    if let Ok(text) = field.single() {
        let address = text.value().to_string();
        if address.trim().is_empty() {
            menu.error = Some("Введите адрес хоста.".into());
        } else {
            start_resolve(&mut menu, address);
        }
    }
}

/// Пока открыто меню — мышь свободна; когда закрыли паузу — снова захвачена.
fn cursor_in_menu(menu: Res<MenuState>, mut cursor: Single<&mut CursorOptions, With<PrimaryWindow>>, mut was_open: Local<bool>) {
    let open = menu.is_open();
    if open && (cursor.grab_mode != CursorGrabMode::None || !cursor.visible) {
        cursor.grab_mode = CursorGrabMode::None;
        cursor.visible = true;
    }
    if !open && *was_open && menu.in_game {
        cursor.grab_mode = CursorGrabMode::Locked;
        cursor.visible = false;
    }
    *was_open = open;
}

// ---------------------------------------------------------------------------
// Кнопки
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Debug)]
enum Field {
    DrawDistance,
    Shadows,
    Water,
    Effects,
    Textures,
    RenderScale,
    FarLand,
    Vsync,
    WindowMode,
    Fov,
    Sensitivity,
    Volume,
    Music,
    Sfx,
    Ambient,
    ShowFps,
    Minimap,
}

#[derive(Component, Clone, Copy, PartialEq, Debug)]
enum Act {
    Host,
    OpenJoin,
    Connect,
    OpenSettings,
    Back,
    Resume,
    MainMenu,
    Quit,
    CancelConnect,
    Preset(Preset),
    Adjust(Field, i32),
    OpenLook,
    LookStep(LookField, i32),
    LookRandom,
    LookZoom,
    /// Вкладка окна персонажа: облик или стартовый набор.
    LookTab(bool),
    KitStep(KitField, i32),
    OpenSave,
    OpenLoad,
    SaveSlot(u8),
    LoadSlot(u8),
    /// Друг сохраняет своего персонажа (у хоста).
    SaveCharacter,
    NewWorld,
}

#[derive(Component)]
struct AddressField;

/// Поле ника в главном меню.
#[derive(Component)]
struct NameField;

/// Ник из поля — сразу в настройки и в settings.txt (без «изменения» ресурса:
/// иначе каждая буква заново применяла бы графику — тени, камеры, окно).
fn sync_name(field: Query<&EditableText, (With<NameField>, Changed<EditableText>)>, mut settings: ResMut<Settings>) {
    for text in &field {
        let name = crate::protocol::clean_name(&text.value().to_string());
        if settings.nickname != name {
            settings.bypass_change_detection().nickname = name;
            settings.save();
        }
    }
}

/// Поле ввода, в котором сейчас курсор, обведено ярким золотом — видно, куда печатаешь.
fn highlight_focused_field(focus: Res<InputFocus>, mut fields: Query<(Entity, &mut BorderColor), With<TextInput>>) {
    for (e, mut border) in &mut fields {
        let color = if focus.get() == Some(e) { GOLD } else { GOLD_DIM };
        if border.top != color {
            *border = BorderColor::all(color);
        }
    }
}

#[derive(Component)]
struct MenuRoot;

#[allow(clippy::too_many_arguments)]
fn handle_buttons(
    mut commands: Commands,
    buttons: Query<(&Interaction, &Act), Changed<Interaction>>,
    mut menu: ResMut<MenuState>,
    mut net: ResMut<NetState>,
    mut settings: ResMut<Settings>,
    field: Query<&EditableText, With<AddressField>>,
    time: Res<Time>,
    mut exit: MessageWriter<AppExit>,
    mut client: Option<ResMut<RenetClient>>,
    mut loading: ResMut<Loading>,
) {
    for (i, act) in &buttons {
        if *i != Interaction::Pressed {
            continue;
        }
        match *act {
            Act::Host => {
                settings.save();
                let name = settings.nickname.clone();
                host(&mut commands, &mut menu, &mut net, &time, &mut loading, DEFAULT_PORT, &name, (settings.look, settings.kit), None);
            }
            Act::OpenSave => {
                menu.back = menu.screen;
                menu.screen = Screen::Save;
            }
            Act::OpenLoad => {
                settings.save();
                menu.back = menu.screen;
                menu.confirm_new = false;
                menu.error = None;
                menu.screen = Screen::Load;
            }
            Act::SaveSlot(slot) => {
                send_save(client.as_deref_mut(), &menu, Some(slot));
                menu.screen = Screen::None;
            }
            Act::SaveCharacter => {
                send_save(client.as_deref_mut(), &menu, None);
                menu.screen = Screen::None;
            }
            Act::LoadSlot(slot) => {
                if menu.in_game {
                    if menu.hosting {
                        restart_with_slot(slot, &mut exit);
                    }
                } else {
                    let name = settings.nickname.clone();
                    host(&mut commands, &mut menu, &mut net, &time, &mut loading, DEFAULT_PORT, &name, (settings.look, settings.kit), Some(slot));
                }
            }
            Act::NewWorld => {
                if menu.in_game {
                    continue;
                }
                if !menu.confirm_new {
                    menu.confirm_new = true;
                    continue;
                }
                menu.confirm_new = false;
                if let Err(e) = crate::saves::start_new_world() {
                    menu.error = Some(format!("Не удалось начать новый мир: {e}"));
                    continue;
                }
                let name = settings.nickname.clone();
                host(&mut commands, &mut menu, &mut net, &time, &mut loading, DEFAULT_PORT, &name, (settings.look, settings.kit), None);
            }
            Act::OpenJoin => {
                settings.save();
                menu.error = None;
                menu.screen = Screen::Join;
            }
            Act::Connect => {
                if menu.resolving.is_some() {
                    continue;
                }
                let address = field.single().map(|t| t.value().to_string()).unwrap_or_default();
                if address.trim().is_empty() {
                    menu.error = Some("Введите адрес хоста.".into());
                } else {
                    start_resolve(&mut menu, address);
                }
            }
            Act::OpenSettings => {
                menu.back = menu.screen;
                menu.screen = Screen::Settings;
            }
            Act::Back => {
                menu.screen = match menu.screen {
                    Screen::Settings | Screen::Save | Screen::Load => menu.back,
                    _ => Screen::Main,
                };
            }
            Act::Resume => menu.screen = Screen::None,
            Act::CancelConnect => cancel_connect(&mut commands, &mut menu, &mut net, &mut loading),
            Act::MainMenu => {
                // Самый надёжный способ всё сбросить — перезапустить игру с главным меню.
                if let Ok(exe) = std::env::current_exe() {
                    let _ = std::process::Command::new(exe).spawn();
                }
                exit.write(AppExit::Success);
            }
            Act::Quit => {
                exit.write(AppExit::Success);
            }
            Act::Preset(p) => {
                settings.apply_preset(p);
                settings.save();
            }
            Act::Adjust(f, d) => {
                adjust(&mut settings, f, d);
                settings.save();
            }
            Act::OpenLook => {
                settings.save();
                menu.error = None;
                menu.screen = Screen::Look;
            }
            Act::LookStep(f, d) => {
                settings.look.step(f, d);
                settings.save();
            }
            Act::LookRandom => {
                // Случайный ромей, гот, алан или заморский гость.
                let seed = time.elapsed().as_nanos() as u64 ^ 0x5EED;
                let folk = [Folk::Romaioi, Folk::Romaioi, Folk::Goths, Folk::Alans, Folk::Overseas, Folk::Nomads][(seed % 6) as usize];
                settings.look = Look::random(seed / 6, folk);
                settings.save();
            }
            Act::LookZoom => menu.look_zoom = !menu.look_zoom,
            Act::LookTab(kit) => {
                menu.kit_tab = kit;
                if kit {
                    menu.look_zoom = false;
                }
            }
            Act::KitStep(f, d) => {
                settings.kit.step(f, d);
                settings.save();
            }
        }
    }
}

fn step_in<T: Copy + PartialOrd>(list: &[T], cur: T, d: i32) -> T {
    // Ближайший пункт списка к текущему значению, затем шаг.
    let i = list.iter().position(|v| *v >= cur).unwrap_or(list.len() - 1) as i32;
    let i = if d > 0 && list[i as usize] > cur { i - 1 } else { i };
    list[(i + d).clamp(0, list.len() as i32 - 1) as usize]
}

fn adjust(s: &mut Settings, f: Field, d: i32) {
    let bump = |v: u8, max: u8| (v as i32 + d).clamp(0, max as i32) as u8;
    match f {
        Field::DrawDistance => s.draw_distance = step_in(&DRAW_DISTANCES, s.draw_distance, d),
        Field::Shadows => s.shadows = bump(s.shadows, 3),
        Field::Water => s.water = bump(s.water, 1),
        Field::Effects => s.effects = bump(s.effects, 3),
        Field::Textures => s.textures = bump(s.textures, 2),
        Field::RenderScale => s.render_scale = step_in(&RENDER_SCALES, s.render_scale, d),
        Field::Vsync => s.vsync = !s.vsync,
        Field::FarLand => s.far_land = !s.far_land,
        Field::WindowMode => s.window_mode = (s.window_mode as i32 + d).rem_euclid(3) as u8,
        Field::Fov => s.fov = (s.fov + 5.0 * d as f32).clamp(60.0, 110.0),
        Field::Sensitivity => s.sensitivity = ((s.sensitivity + 0.1 * d as f32) * 10.0).round().clamp(1.0, 50.0) / 10.0,
        Field::Volume => s.volume = ((s.volume + 0.1 * d as f32) * 10.0).round().clamp(0.0, 10.0) / 10.0,
        Field::Music => s.music = ((s.music + 0.1 * d as f32) * 10.0).round().clamp(0.0, 10.0) / 10.0,
        Field::Sfx => s.sfx = ((s.sfx + 0.1 * d as f32) * 10.0).round().clamp(0.0, 10.0) / 10.0,
        Field::Ambient => s.ambient = ((s.ambient + 0.1 * d as f32) * 10.0).round().clamp(0.0, 10.0) / 10.0,
        Field::ShowFps => s.show_fps = !s.show_fps,
        Field::Minimap => s.minimap = !s.minimap,
    }
}

fn value_text(s: &Settings, f: Field) -> String {
    let q4 = |v: u8| ["выкл.", "низкие", "средние", "высокие"][v.min(3) as usize].to_string();
    let yes = |b: bool| if b { "вкл." } else { "выкл." }.to_string();
    match f {
        Field::DrawDistance => format!("{:.0} м", s.draw_distance),
        Field::Shadows => q4(s.shadows),
        Field::Water => if s.water == 0 { "простая" } else { "подробная" }.into(),
        Field::Effects => crate::settings::effects_name(s.effects).into(),
        Field::Textures => ["низкие", "средние", "высокие"][s.textures.min(2) as usize].into(),
        Field::RenderScale => format!("{} %", s.render_scale),
        Field::Vsync => yes(s.vsync),
        Field::FarLand => yes(s.far_land),
        Field::WindowMode => crate::settings::window_mode_name(s.window_mode).into(),
        Field::Fov => format!("{:.0}°", s.fov),
        Field::Sensitivity => format!("{:.1}", s.sensitivity),
        Field::Volume => format!("{:.0} %", s.volume * 100.0),
        Field::Music => format!("{:.0} %", s.music * 100.0),
        Field::Sfx => format!("{:.0} %", s.sfx * 100.0),
        Field::Ambient => format!("{:.0} %", s.ambient * 100.0),
        Field::ShowFps => yes(s.show_fps),
        Field::Minimap => yes(s.minimap),
    }
}

// ---------------------------------------------------------------------------
// Оформление
// ---------------------------------------------------------------------------

const GOLD: Color = ink::GOLD;
const GOLD_DIM: Color = Color::srgba(0.72, 0.56, 0.30, 0.55);
const PARCHMENT: Color = ink::TEXT;
const INK_SOFT: Color = ink::DIM;
const ERROR: Color = ink::BAD;

fn font(fonts: &UiFonts, bold: bool, size: f32) -> TextFont {
    TextFont { font: if bold { fonts.bold.clone() } else { fonts.regular.clone() }.into(), font_size: FontSize::Px(size), ..default() }
}

fn label(p: &mut ChildSpawnerCommands, fonts: &UiFonts, s: &str, size: f32, color: Color) {
    p.spawn((Text::new(s), font(fonts, false, size), TextColor(color)));
}

/// Разделитель с крестом (общая тема интерфейса).
fn ornament(p: &mut ChildSpawnerCommands) {
    theme().divider(p);
}

fn button(p: &mut ChildSpawnerCommands, _fonts: &UiFonts, text: &str, act: Act) {
    theme().button_sized(p, text, 20.0, act, true).insert(Node {
        width: percent(100),
        min_height: px(48),
        justify_content: JustifyContent::Center,
        align_items: AlignItems::Center,
        ..default()
    });
}

fn small_button(p: &mut ChildSpawnerCommands, _fonts: &UiFonts, text: &str, act: Act, width: f32) {
    theme().button_sized(p, text, 16.0, act, true).insert(Node {
        width: px(width),
        min_height: px(30),
        flex_shrink: 0.0,
        justify_content: JustifyContent::Center,
        align_items: AlignItems::Center,
        ..default()
    });
}

/// Кнопка набора графики: выбранный набор «вдавлен».
fn preset_button(p: &mut ChildSpawnerCommands, preset: Preset, on: bool) {
    theme().toggle_button(p, preset.name(), Act::Preset(preset), on).insert(Node {
        width: px(118),
        min_height: px(30),
        justify_content: JustifyContent::Center,
        align_items: AlignItems::Center,
        ..default()
    });
}

// ---------------------------------------------------------------------------
// Построение экранов
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn rebuild(
    mut commands: Commands,
    menu: Res<MenuState>,
    settings: Res<Settings>,
    net: Res<NetState>,
    fonts: Option<Res<UiFonts>>,
    roots: Query<Entity, With<MenuRoot>>,
    loading: Res<Loading>,
    mut built: Local<Option<(Screen, Option<String>, bool, bool, bool, bool, Vec<u64>, bool)>>,
) {
    let Some(fonts) = fonts else { return };
    let key = (menu.screen, menu.error.clone(), menu.resolving.is_some(), menu.look_zoom, menu.kit_tab, menu.confirm_new, menu.slots_seen.clone(), loading.active());
    let settings_changed = matches!(menu.screen, Screen::Settings | Screen::Look) && settings.is_changed();
    if built.as_ref() == Some(&key) && !settings_changed {
        return;
    }
    *built = Some(key);
    for e in &roots {
        commands.entity(e).despawn();
    }
    match menu.screen {
        Screen::None => {}
        Screen::Main => side_panel(&mut commands, &fonts, |p| {
            p.spawn(Node { width: percent(100), align_items: AlignItems::Center, column_gap: px(12), margin: UiRect::bottom(px(4)), ..default() }).with_children(|r| {
                r.spawn((Text::new("Имя"), font(&fonts, false, 18.0), TextColor(INK_SOFT)));
                r.spawn((
                    NameField,
                    TextInput,
                    // Без TabIndex щелчок по полю снимал фокус и клавиатура в поле не попадала.
                    TabIndex(0),
                    EditableText { max_characters: Some(24), ..EditableText::new(settings.nickname.as_str()) },
                    TextLayout::no_wrap(),
                    font(&fonts, false, 20.0),
                    TextColor(PARCHMENT),
                    TextCursorStyle { color: GOLD, ..default() },
                    Node { flex_grow: 1.0, height: px(40), padding: UiRect::axes(px(10), px(7)), border: UiRect::all(px(1)), ..default() },
                    BorderColor::all(GOLD_DIM),
                    BackgroundColor(Color::srgba(0.06, 0.03, 0.04, 0.95)),
                ));
            });
            small_button(p, &fonts, "Облик персонажа…", Act::OpenLook, 384.0);
            button(p, &fonts, "Создать игру", Act::Host);
            button(p, &fonts, "Загрузить игру", Act::OpenLoad);
            button(p, &fonts, "Подключиться", Act::OpenJoin);
            button(p, &fonts, "Настройки", Act::OpenSettings);
            button(p, &fonts, "Выход", Act::Quit);
            if let Some(err) = &menu.error {
                label(p, &fonts, err, 16.0, ERROR);
            }
            p.spawn(Node { flex_grow: 1.0, ..default() });
            label(
                p,
                &fonts,
                &format!("«Создать игру» — вы хост: игра слушает UDP-порт {DEFAULT_PORT} и продолжает ваш мир с того места, где вы вышли (он сохраняется сам). Друзьям дайте адрес своего туннеля playit.gg (вида xxx.at.ply.gg:12345) или свой IP, если порт открыт на роутере."),
                14.0,
                INK_SOFT,
            );
        }),
        Screen::Join => side_panel(&mut commands, &fonts, |p| {
            label(p, &fonts, "Адрес хоста", 20.0, PARCHMENT);
            p.spawn((
                AddressField,
                TextInput,
                TabIndex(0),
                EditableText::new(settings.last_address.as_str()),
                TextLayout::no_wrap(),
                font(&fonts, false, 22.0),
                TextColor(PARCHMENT),
                TextCursorStyle { color: GOLD, ..default() },
                AutoFocus,
                Node { width: percent(100), height: px(46), padding: UiRect::axes(px(12), px(9)), border: UiRect::all(px(1)), ..default() },
                BorderColor::all(GOLD),
                BackgroundColor(Color::srgba(0.06, 0.03, 0.04, 0.95)),
            ));
            label(p, &fonts, "Например  abc.at.ply.gg:12345  или  192.168.1.5  (порт по умолчанию 5000). Ctrl+V — вставить.", 14.0, INK_SOFT);
            if menu.resolving.is_some() {
                label(p, &fonts, "Ищу адрес…", 16.0, PARCHMENT);
            }
            if let Some(err) = &menu.error {
                label(p, &fonts, err, 16.0, ERROR);
            }
            button(p, &fonts, "Подключиться", Act::Connect);
            button(p, &fonts, "Назад", Act::Back);
        }),
        // Окно подключения закрыто заставкой загрузки (у неё своя «Отмена»).
        Screen::Connecting if loading.active() => {}
        Screen::Connecting => side_panel(&mut commands, &fonts, |p| {
            let addr = net.server_addr.map(|a| a.to_string()).unwrap_or_default();
            let what = if menu.hosting && menu.back == Screen::Main { "Создаём игру…".to_string() } else { format!("Подключение к {addr}…") };
            label(p, &fonts, &what, 22.0, PARCHMENT);
            label(p, &fonts, "Город строится, корабли входят в гавань.", 15.0, INK_SOFT);
            button(p, &fonts, "Отмена", Act::CancelConnect);
        }),
        Screen::Pause => center_panel(&mut commands, &fonts, "Пауза", 440.0, |p| {
            button(p, &fonts, "Продолжить", Act::Resume);
            if menu.hosting {
                button(p, &fonts, "Сохранить игру", Act::OpenSave);
                button(p, &fonts, "Загрузить игру", Act::OpenLoad);
            } else {
                button(p, &fonts, "Сохранить персонажа", Act::SaveCharacter);
            }
            button(p, &fonts, "Настройки", Act::OpenSettings);
            button(p, &fonts, "В главное меню", Act::MainMenu);
            button(p, &fonts, "Выйти из игры", Act::Quit);
            if menu.hosting {
                label(p, &fonts, &format!("Вы хост (UDP-порт {DEFAULT_PORT}). Если выйти, игра закончится и для друзей."), 14.0, INK_SOFT);
            }
        }),
        Screen::Lost => center_panel(&mut commands, &fonts, "Связь потеряна", 480.0, |p| {
            label(p, &fonts, "Сервер не отвечает: хост вышел из игры или пропал интернет.", 16.0, PARCHMENT);
            button(p, &fonts, "В главное меню", Act::MainMenu);
            button(p, &fonts, "Выйти из игры", Act::Quit);
        }),
        Screen::Settings => center_panel(&mut commands, &fonts, "Настройки", 1000.0, |p| settings_body(p, &fonts, &settings)),
        Screen::Save => center_panel(&mut commands, &fonts, "Сохранить игру", 780.0, |p| {
            slots_body(p, &fonts, true);
            label(p, &fonts, "Сохраняется весь мир и все персонажи, кто сейчас в игре и кто заходил раньше. F5 — быстрое сохранение.", 14.0, INK_SOFT);
            button(p, &fonts, "Назад", Act::Back);
        }),
        Screen::Load => center_panel(&mut commands, &fonts, "Загрузить игру", 780.0, |p| {
            slots_body(p, &fonts, false);
            if menu.in_game {
                label(p, &fonts, "Игра перезапустится с выбранного сохранения. Друзьям нужно будет подключиться заново.", 14.0, INK_SOFT);
            } else {
                let text = if menu.confirm_new { "Точно начать с нуля? Нажмите ещё раз" } else { "Новый мир (с нуля)" };
                small_button(p, &fonts, text, Act::NewWorld, 360.0);
                label(p, &fonts, "Текущий мир при этом не пропадёт: он уйдёт в копию в папке сохранений.", 13.0, INK_SOFT);
            }
            if let Some(err) = &menu.error {
                label(p, &fonts, err, 16.0, ERROR);
            }
            button(p, &fonts, "Назад", Act::Back);
        }),
        Screen::Look => side_panel(&mut commands, &fonts, |p| if menu.kit_tab { kit_body(p, &fonts, &settings.kit) } else { look_body(p, &fonts, &settings.look, menu.look_zoom) }),
    }
}

/// Список слотов: слева кнопка слота, справа — когда в мире, кто играл и когда сохранили.
fn slots_body(p: &mut ChildSpawnerCommands, fonts: &UiFonts, saving: bool) {
    let now = crate::saves::now_unix();
    for (slot, meta) in crate::saves::all_slots() {
        p.spawn(Node { width: percent(100), column_gap: px(16), align_items: AlignItems::Center, min_height: px(46), ..default() }).with_children(|r| {
            let title = if slot == crate::saves::QUICK_SLOT { "Быстрое (F5)".to_string() } else { crate::saves::slot_name(slot) };
            let node = Node { width: px(200), min_height: px(40), flex_shrink: 0.0, justify_content: JustifyContent::Center, align_items: AlignItems::Center, ..default() };
            if saving || meta.is_some() {
                let act = if saving { Act::SaveSlot(slot) } else { Act::LoadSlot(slot) };
                theme().button_sized(r, &title, 17.0, act, true).insert(node);
            } else {
                theme().button_sized(r, &title, 17.0, (), false).insert(node);
            }
            r.spawn(Node { flex_direction: FlexDirection::Column, flex_grow: 1.0, row_gap: px(2), ..default() }).with_children(|c| match &meta {
                Some(m) => {
                    let when = [m.date.as_str(), m.time.as_str()].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join(", ");
                    let when = if when.is_empty() { m.level.clone() } else { when };
                    label(c, fonts, &when, 17.0, PARCHMENT);
                    let mut who: Vec<String> = Vec::new();
                    if !m.players.is_empty() {
                        who.push(m.players.join(", "));
                    }
                    if !m.purse.is_empty() {
                        who.push(m.purse.clone());
                    }
                    who.push(format!("сохранено {}", crate::saves::ago_text(m.saved_at, now)));
                    label(c, fonts, &who.join(" · "), 14.0, INK_SOFT);
                }
                None => label(c, fonts, if saving { "пусто — сохранить сюда" } else { "пусто" }, 15.0, INK_SOFT),
            });
        });
    }
    ornament(p);
}

/// Окно облика: причёска, борода, брови, цвет волос и кожи, сложение, лицо. Справа — сам персонаж.
fn look_body(p: &mut ChildSpawnerCommands, fonts: &UiFonts, look: &Look, zoom: bool) {
    tabs(p, fonts, false);
    for f in LookField::ALL {
        p.spawn(Node { width: percent(100), height: px(34), align_items: AlignItems::Center, column_gap: px(8), ..default() }).with_children(|r| {
            r.spawn((Text::new(f.title()), font(fonts, false, 17.0), TextColor(PARCHMENT), Node { width: px(112), ..default() }));
            small_button(r, fonts, "‹", Act::LookStep(f, -1), 34.0);
            r.spawn(Node { flex_grow: 1.0, justify_content: JustifyContent::Center, ..default() }).with_children(|v| {
                v.spawn((Text::new(look.field(f).2), font(fonts, true, 16.0), TextColor(GOLD)));
            });
            small_button(r, fonts, "›", Act::LookStep(f, 1), 34.0);
        });
    }
    p.spawn(Node { width: percent(100), column_gap: px(10), margin: UiRect::top(px(6)), ..default() }).with_children(|r| {
        small_button(r, fonts, "Случайно", Act::LookRandom, 187.0);
        small_button(r, fonts, if zoom { "Во весь рост" } else { "Лицо крупно" }, Act::LookZoom, 187.0);
    });
    label(p, fonts, "Так вас увидят другие игроки. Облик сохраняется и при следующем запуске.", 14.0, INK_SOFT);
    p.spawn(Node { flex_grow: 1.0, ..default() });
    button(p, fonts, "Готово", Act::Back);
}

/// Вкладки окна персонажа: «Облик» и «Снаряжение».
fn tabs(p: &mut ChildSpawnerCommands, fonts: &UiFonts, kit: bool) {
    p.spawn(Node { width: percent(100), column_gap: px(10), align_items: AlignItems::Center, margin: UiRect::bottom(px(4)), ..default() }).with_children(|r| {
        for (title, on) in [("Облик", false), ("Снаряжение", true)] {
            if on == kit {
                r.spawn((Text::new(title), font(fonts, true, 24.0), TextColor(GOLD), Node { width: px(187), ..default() }));
            } else {
                small_button(r, fonts, title, Act::LookTab(on), 187.0);
            }
        }
    });
}

/// Стартовый набор: оружие и доспех на выбор (по два простых варианта), и всем — бинт, уксус и деньги.
fn kit_body(p: &mut ChildSpawnerCommands, fonts: &UiFonts, kit: &StartKit) {
    tabs(p, fonts, true);
    for f in KitField::ALL {
        p.spawn(Node { width: percent(100), height: px(34), align_items: AlignItems::Center, column_gap: px(8), ..default() }).with_children(|r| {
            r.spawn((Text::new(f.title()), font(fonts, false, 17.0), TextColor(PARCHMENT), Node { width: px(80), ..default() }));
            small_button(r, fonts, "‹", Act::KitStep(f, -1), 34.0);
            r.spawn(Node { flex_grow: 1.0, justify_content: JustifyContent::Center, ..default() }).with_children(|v| {
                v.spawn((Text::new(kit.choice(f).1), font(fonts, true, 16.0), TextColor(GOLD)));
            });
            small_button(r, fonts, "›", Act::KitStep(f, 1), 34.0);
        });
    }
    label(p, fonts, "Всем в дорогу: кожаные сапоги, бинт, винный уксус промыть рану и 2 серебряные монеты.", 15.0, PARCHMENT);
    label(p, fonts, "Нищий старт: вещи простые, остальное — добыть, купить или заработать. Набор выдаётся при входе и после смерти.", 14.0, INK_SOFT);
    p.spawn(Node { flex_grow: 1.0, ..default() });
    button(p, fonts, "Готово", Act::Back);
}

/// Левая панель главного меню: заголовок, орнамент, содержимое. Справа виден город.
fn side_panel(commands: &mut Commands, fonts: &UiFonts, body: impl FnOnce(&mut ChildSpawnerCommands)) {
    commands
        .spawn((MenuRoot, Node { width: percent(100), height: percent(100), position_type: PositionType::Absolute, ..default() }, GlobalZIndex(100)))
        .with_children(|root| {
            root.spawn((
                Node {
                    width: px(480),
                    height: percent(100),
                    padding: UiRect::axes(px(48), px(52)),
                    flex_direction: FlexDirection::Column,
                    row_gap: px(14),
                    ..default()
                },
                theme().skin(Skin::Wood),
                Appear::default(),
            ))
            .with_children(|p| {
                title_block(p, fonts);
                body(p);
            });
        });
}

fn title_block(p: &mut ChildSpawnerCommands, fonts: &UiFonts) {
    p.spawn(theme().title("Херсонес", 56.0));
    p.spawn((Text::new("Лето 510 года. Царствование Анастасия"), font(fonts, false, 18.0), TextColor(PARCHMENT)));
    ornament(p);
}

/// Окно по центру поверх затемнённой игры (пауза, настройки).
fn center_panel(commands: &mut Commands, fonts: &UiFonts, title: &str, width: f32, body: impl FnOnce(&mut ChildSpawnerCommands)) {
    commands
        .spawn((
            MenuRoot,
            Node { width: percent(100), height: percent(100), position_type: PositionType::Absolute, justify_content: JustifyContent::Center, align_items: AlignItems::Center, ..default() },
            theme().backdrop(),
            GlobalZIndex(100),
        ))
        .with_children(|root| {
            root.spawn((
                Node { width: px(width), max_width: percent(98), max_height: percent(96), padding: UiRect::axes(px(40), px(30)), flex_direction: FlexDirection::Column, row_gap: px(10), ..default() },
                theme().skin(Skin::Wood),
                Appear::default(),
            ))
            .with_children(|p| {
                p.spawn(theme().title(title, 34.0));
                let _ = fonts;
                ornament(p);
                body(p);
            });
        });
}

fn settings_body(p: &mut ChildSpawnerCommands, fonts: &UiFonts, s: &Settings) {
    // Наборы.
    p.spawn(Node { width: percent(100), column_gap: px(8), align_items: AlignItems::Center, ..default() }).with_children(|r| {
        r.spawn((Text::new("Набор графики"), font(fonts, false, 17.0), TextColor(INK_SOFT), Node { width: px(170), ..default() }));
        let current = s.preset();
        for preset in Preset::ALL {
            preset_button(r, preset, current == Some(preset));
        }
    });
    // Две колонки: графика слева, экран, управление и звук справа — чтобы всё влезало и в 720p.
    p.spawn(Node { width: percent(100), column_gap: px(36), ..default() }).with_children(|cols| {
        cols.spawn(Node { flex_grow: 1.0, flex_basis: px(0), flex_direction: FlexDirection::Column, row_gap: px(6), ..default() }).with_children(|c| {
            section(c, fonts, "Графика");
            row(c, fonts, s, "Дальность прорисовки", Field::DrawDistance, None);
            row(c, fonts, s, "Тени", Field::Shadows, None);
            row(c, fonts, s, "Вода", Field::Water, None);
            row(c, fonts, s, "Эффекты", Field::Effects, Some("блум, SSAO, лучи, дым"));
            row(c, fonts, s, "Текстуры", Field::Textures, Some("после перезапуска"));
            row(c, fonts, s, "Масштаб рендера", Field::RenderScale, None);
            row(c, fonts, s, "Горы до горизонта", Field::FarLand, Some("выкл. — картинка, легче"));
        });
        cols.spawn(Node { flex_grow: 1.0, flex_basis: px(0), flex_direction: FlexDirection::Column, row_gap: px(6), ..default() }).with_children(|c| {
            section(c, fonts, "Экран");
            row(c, fonts, s, "Режим", Field::WindowMode, Some("F11"));
            row(c, fonts, s, "Верт. синхронизация", Field::Vsync, None);
            row(c, fonts, s, "Показывать FPS", Field::ShowFps, None);
            row(c, fonts, s, "Мини-карта", Field::Minimap, Some("N"));
            section(c, fonts, "Управление и звук");
            row(c, fonts, s, "Угол обзора", Field::Fov, None);
            row(c, fonts, s, "Чувствит. мыши", Field::Sensitivity, None);
            row(c, fonts, s, "Громкость", Field::Volume, None);
            row(c, fonts, s, "Музыка", Field::Music, None);
            row(c, fonts, s, "Эффекты", Field::Sfx, None);
            row(c, fonts, s, "Окружение", Field::Ambient, None);
        });
    });
    p.spawn(Node { width: percent(100), justify_content: JustifyContent::Center, margin: UiRect::top(px(8)), ..default() }).with_children(|r| {
        small_button(r, fonts, "Готово", Act::Back, 220.0);
    });
}

fn section(p: &mut ChildSpawnerCommands, fonts: &UiFonts, title: &str) {
    p.spawn((Text::new(title), font(fonts, true, 19.0), TextColor(GOLD), Node { margin: UiRect::top(px(8)), ..default() }));
}

fn row(p: &mut ChildSpawnerCommands, fonts: &UiFonts, s: &Settings, title: &str, f: Field, hint: Option<&str>) {
    p.spawn(Node { width: percent(100), height: px(32), align_items: AlignItems::Center, column_gap: px(8), ..default() }).with_children(|r| {
        r.spawn(Node { flex_grow: 1.0, align_items: AlignItems::Baseline, column_gap: px(8), ..default() }).with_children(|l| {
            l.spawn((Text::new(title), font(fonts, false, 17.0), TextColor(PARCHMENT)));
            if let Some(h) = hint {
                l.spawn((Text::new(format!("({h})")), font(fonts, false, 12.0), TextColor(INK_SOFT)));
            }
        });
        small_button(r, fonts, "‹", Act::Adjust(f, -1), 34.0);
        r.spawn(Node { width: px(128), justify_content: JustifyContent::Center, ..default() }).with_children(|v| {
            v.spawn((Text::new(value_text(s, f)), font(fonts, true, 17.0), TextColor(GOLD)));
        });
        small_button(r, fonts, "›", Act::Adjust(f, 1), 34.0);
    });
}

// ---------------------------------------------------------------------------
// Фон меню и интерфейс игры
// ---------------------------------------------------------------------------

/// Персонаж в окне облика: стоит на площади лицом к закатному солнцу.
#[derive(Component)]
struct LookPreview {
    shown: (Look, Option<StartKit>),
}

#[derive(Component)]
struct LookPreviewBody;

/// Где стоит персонаж окна облика и куда смотрит (единичный вектор по земле).
fn preview_spot(level: Option<&crate::collision::LevelColliders>) -> (Vec3, Vec3) {
    let p = crate::level::spawn_point(0);
    let y = level.map(|l| l.ground_height(p.x, p.z)).filter(|h| h.is_finite()).unwrap_or(0.0);
    let sun = crate::graphics::SUN_DIR;
    (Vec3::new(p.x, y, p.z), Vec3::new(sun.x, 0.0, sun.z).normalize())
}

#[allow(clippy::too_many_arguments)]
fn look_preview(
    mut commands: Commands,
    menu: Res<MenuState>,
    settings: Res<Settings>,
    time: Res<Time>,
    level: Option<Res<crate::collision::LevelColliders>>,
    models: Option<Res<crate::rig::CharacterModels>>,
    mut previews: Query<(Entity, &mut LookPreview, &mut Transform)>,
    mut bodies: Query<(Entity, &mut crate::rig::RigPose), With<LookPreviewBody>>,
    shells: Query<Entity, With<LookPreviewBody>>,
) {
    if menu.screen != Screen::Look || menu.in_game {
        for (e, _, _) in &previews {
            commands.entity(e).despawn();
        }
        return;
    }
    let (spot, face) = preview_spot(level.as_deref());
    // На вкладке снаряжения персонаж одет и вооружён по выбранному набору.
    let shown = (settings.look, menu.kit_tab.then_some(settings.kit));
    let outfit = |(look, kit): (Look, Option<StartKit>)| {
        // Оружие убрано (на поясе или за спиной), щит — в левой руке.
        let gear = kit.map(|k| crate::gear_look::Gear { holstered: true, ..k.gear(look) }).unwrap_or(crate::gear_look::Gear { look, ..default() });
        let shield = crate::client::shield_of(crate::protocol::ActorKind::Player, false, &gear);
        (crate::rig::Outfit::for_actor(crate::protocol::ActorKind::Player, 0).with_gear(&gear), crate::worn::Worn::new(crate::worn::Extras::of(&gear)), shield)
    };
    let spawn_body = |p: &mut ChildSpawnerCommands, shown: (Look, Option<StartKit>)| {
        let (outfit, worn, shield) = outfit(shown);
        p.spawn((LookPreviewBody, worn, crate::rig::NeedsRig(outfit), Transform::default(), Visibility::default()));
        if let Some(kind) = shield {
            p.spawn((LookPreviewBody, crate::rig::NeedsShield(kind), Transform::from_xyz(-0.36, 1.0, -0.12).with_rotation(Quat::from_rotation_y(1.2)), Visibility::default()));
        }
    };
    let Ok((root, mut preview, mut tf)) = previews.single_mut() else {
        commands
            .spawn((LookPreview { shown }, Transform::from_translation(spot), Visibility::default()))
            .with_children(|p| {
                spawn_body(p, shown);
            });
        return;
    };
    let t = time.elapsed_secs();
    // Медленно поворачивается, чтобы было видно и профиль.
    let yaw = f32::atan2(-face.x, -face.z) + 0.45 * (t * 0.35).sin();
    *tf = Transform::from_translation(spot).with_rotation(Quat::from_rotation_y(yaw));
    if preview.shown != shown && models.is_some() {
        preview.shown = shown;
        for e in &shells {
            commands.entity(e).despawn();
        }
        commands.entity(root).with_children(|p| {
            spawn_body(p, shown);
        });
        return;
    }
    for (_, mut pose) in &mut bodies {
        *pose = crate::rig::solve_pose(&crate::rig::PoseInput { time: t, ..default() }).pose;
    }
}

/// Пока открыто главное меню, камера медленно облетает город.
#[allow(clippy::too_many_arguments)]
fn orbit_camera(menu: Res<MenuState>, time: Res<Time>, level: Option<Res<crate::collision::LevelColliders>>, windows: Query<&Window, With<PrimaryWindow>>, mut cams: Query<&mut Transform, With<crate::client::WaitingCamera>>) {
    if menu.in_game || std::env::var_os("MRPG_CAM").is_some() {
        return;
    }
    if menu.screen == Screen::Look {
        // Камера перед персонажем; он — справа от панели облика.
        let (spot, face) = preview_spot(level.as_deref());
        let (dist, height, aim_y) = if menu.look_zoom { (0.95, 1.63, 1.6) } else { (3.0, 1.45, 1.0) };
        let aspect = windows.single().map(|w| w.width() / w.height().max(1.0)).unwrap_or(16.0 / 9.0);
        // Сдвиг взгляда влево на четверть ширины кадра (вертикальный угол обзора 70°).
        let off = dist * (35f32.to_radians()).tan() * aspect * 0.33;
        let eye = spot + face * dist + Vec3::Y * height;
        let right = (-face).cross(Vec3::Y).normalize();
        let target = spot + Vec3::Y * aim_y - right * off;
        for mut t in &mut cams {
            *t = Transform::from_translation(eye).looking_at(target, Vec3::Y);
        }
        return;
    }
    let center = crate::level::spawn_point(0) + Vec3::Y * 4.0;
    let a = time.elapsed_secs() * 0.025 + 2.2;
    for mut t in &mut cams {
        let eye = center + Vec3::new(a.cos() * 75.0, 34.0, a.sin() * 75.0);
        *t = Transform::from_translation(eye).looking_at(center, Vec3::Y);
    }
}

/// Прицел, полоски здоровья и подсказки не нужны, пока игра не началась.
fn hud_visibility(menu: Res<MenuState>, mut hud: Query<&mut Visibility, With<crate::hud::HudRoot>>) {
    let want = if menu.in_game { Visibility::Inherited } else { Visibility::Hidden };
    for mut v in &mut hud {
        v.set_if_neq(want);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stepping_through_lists() {
        assert_eq!(step_in(&DRAW_DISTANCES, 350.0, 1), 450.0);
        assert_eq!(step_in(&DRAW_DISTANCES, 350.0, -1), 275.0);
        assert_eq!(step_in(&DRAW_DISTANCES, 1000.0, 1), 1000.0);
        assert_eq!(step_in(&DRAW_DISTANCES, 150.0, -1), 150.0);
        // Значение не из списка (поправлено руками) — к ближайшему соседу.
        assert_eq!(step_in(&DRAW_DISTANCES, 400.0, 1), 450.0);
        assert_eq!(step_in(&DRAW_DISTANCES, 400.0, -1), 350.0);
        assert_eq!(step_in(&RENDER_SCALES, 100, -1), 85);
    }

    #[test]
    fn adjusting_settings_stays_in_range() {
        let mut s = Settings::default();
        for _ in 0..10 {
            adjust(&mut s, Field::Fov, 1);
            adjust(&mut s, Field::Volume, 1);
            adjust(&mut s, Field::Shadows, 1);
        }
        assert_eq!(s.fov, 110.0);
        assert_eq!(s.volume, 1.0);
        assert_eq!(s.shadows, 3);
        adjust(&mut s, Field::WindowMode, -1);
        assert_eq!(s.window_mode, 2);
    }
}


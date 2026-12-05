//! Плавность движений людей на экране: без рывков и «деревянности».
//!
//! - [`Mover`] — житель идёт за точкой своего плана не по линейке, а на пружине: разгоняется и
//!   тормозит, углы пути скругляет, корпус поворачивается с разгоном и торможением и смотрит туда,
//!   куда человек действительно идёт; стоя на месте, при повороте он переступает ногами.
//! - [`PoseFade`] — смена занятия или резкий скачок позы (взял метлу, начал говорить, остановился)
//!   не щёлкает, а перетекает за доли секунды.
//! - [`Track`] и [`SnapClock`] — интерполяция снимков сервера для бойцов: их рисуем чуть в прошлом,
//!   между двумя пришедшими снимками, а не догоняем последний (догонялка дёргала скорость шага).
//!
//! Всё это только картинка на клиенте: сервер, бой и сетевой протокол не меняются.

use crate::rig::{self, RigPose};
use bevy::prelude::*;
use std::collections::VecDeque;
use std::f32::consts::{PI, TAU};

/// Разница углов `b − a`, приведённая к (−π, π].
pub fn angle_diff(a: f32, b: f32) -> f32 {
    (b - a + PI).rem_euclid(TAU) - PI
}

/// Шаг критически задемпфированной пружины (без перелёта) за `dt`: точное решение, поэтому
/// поведение не зависит от частоты кадров. `omega` — жёсткость, 1/с.
pub fn spring(x: f32, v: f32, target: f32, omega: f32, dt: f32) -> (f32, f32) {
    let d = x - target;
    let e = (-omega * dt).exp();
    let j = v + omega * d;
    (target + (d + j * dt) * e, (v - omega * j * dt) * e)
}

fn spring3(x: Vec3, v: Vec3, target: Vec3, omega: f32, dt: f32) -> (Vec3, Vec3) {
    let d = x - target;
    let e = (-omega * dt).exp();
    let j = v + omega * d;
    (target + (d + j * dt) * e, (v - omega * j * dt) * e)
}

/// Куда смотрит поворот `yaw` (как `daily_life::forward`).
fn forward(yaw: f32) -> Vec3 {
    Vec3::new(-yaw.sin(), 0.0, -yaw.cos())
}

fn smooth01(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// Жёсткость пружины положения: отстаёт от плана на ~0,25 м на ходу, разгон и остановка — ~0,3 с.
const POS_OMEGA: f32 = 10.0;
/// Дальше этого от точки плана по горизонтали фигура не отстаёт (не срезает углы сквозь стены).
const MAX_LAG: f32 = 0.4;
/// Жёсткость пружины поворота: разворот на 180° — около 0,6 с, с разгоном и торможением.
const YAW_OMEGA: f32 = 7.5;
/// Предел скорости поворота, рад/с, и её разгона, рад/с².
const MAX_YAW_RATE: f32 = 4.5;
const MAX_YAW_ACCEL: f32 = 30.0;
/// Скачок дальше этого — переносим сразу (телепорт, вход в кадр).
const SNAP_DIST: f32 = 3.0;

/// Как фигура жителя движется на экране (сглаженно за точкой плана).
#[derive(Clone, Copy, Debug, Default)]
pub struct Mover {
    pub pos: Vec3,
    vel: Vec3,
    pub yaw: f32,
    yaw_rate: f32,
    /// Фаза шага (радианы) — по пути, пройденному на экране: стопы не скользят.
    pub phase: f32,
    /// Вес походки 0..1 — растёт с разгоном и спадает при остановке.
    pub walk: f32,
    /// Сглаженное ускорение вдоль взгляда, м/с² (для наклона корпуса).
    accel: f32,
    ready: bool,
}

impl Mover {
    /// Поставить сразу в точку (первый кадр, скачок).
    pub fn snap(&mut self, pos: Vec3, yaw: f32, phase: f32) {
        *self = Mover { pos, yaw, phase, ready: true, ..default() };
    }

    /// Ещё не поставлен — следующий `follow` поставит сразу.
    pub fn reset(&mut self) {
        self.ready = false;
    }

    /// Горизонтальная скорость на экране, м/с.
    pub fn speed(&self) -> f32 {
        Vec2::new(self.vel.x, self.vel.z).length()
    }

    /// Наклон корпуса от разгона (вперёд) и торможения (назад), для `PoseInput::lean`.
    pub fn lean(&self) -> f32 {
        -0.07 * (self.accel / 1.6).clamp(-1.0, 1.0)
    }

    /// Скорость поворота, рад/с.
    #[cfg(test)]
    pub fn yaw_rate(&self) -> f32 {
        self.yaw_rate
    }

    /// Шаг за точкой плана `target` с поворотом `target_yaw`. `walking` — по плану идёт (тогда
    /// смотрит туда, куда движется). `phase0` — фаза шага для первого кадра.
    pub fn follow(&mut self, target: Vec3, target_yaw: f32, walking: bool, phase0: f32, dt: f32) {
        if !self.ready || self.pos.distance(target) > SNAP_DIST {
            self.snap(target, target_yaw, phase0);
            return;
        }
        if dt <= 0.0 {
            return;
        }
        let prev_vel = self.vel;
        let (pos, vel) = spring3(self.pos, self.vel, target, POS_OMEGA, dt);
        self.pos = pos;
        self.vel = vel;
        // Не даём отстать сильнее MAX_LAG: на крутых углах пути не срезаем сквозь стену.
        let lag = Vec2::new(target.x - pos.x, target.z - pos.z);
        if lag.length() > MAX_LAG {
            let keep = lag.normalize() * MAX_LAG;
            self.pos.x = target.x - keep.x;
            self.pos.z = target.z - keep.y;
        }
        let speed = self.speed();
        // Куда смотреть: на ходу — по движению (углы пути скруглены, и тело поворачивает вместе
        // с ними), стоя — как велит план.
        let want = if walking && speed > 0.35 { (-self.vel.x).atan2(-self.vel.z) } else { target_yaw };
        // Пружина задаёт желаемую скорость поворота; человек не крутится быстрее MAX_YAW_RATE и
        // не набирает её мгновенно (MAX_YAW_ACCEL) — разворот начинается мягко.
        let (_, rate) = spring(0.0, self.yaw_rate, angle_diff(self.yaw, want), YAW_OMEGA, dt);
        let rate = rate.clamp(self.yaw_rate - MAX_YAW_ACCEL * dt, self.yaw_rate + MAX_YAW_ACCEL * dt).clamp(-MAX_YAW_RATE, MAX_YAW_RATE);
        self.yaw = (self.yaw + 0.5 * (self.yaw_rate + rate) * dt).rem_euclid(TAU);
        self.yaw_rate = rate;
        // Ускорение вдоль взгляда — сглаженно, иначе наклон дрожит.
        let a = (self.vel - prev_vel).dot(forward(self.yaw)) / dt;
        self.accel += (a.clamp(-6.0, 6.0) - self.accel) * (1.0 - (-8.0 * dt).exp());
        // Походка: вес — по скорости (от медленного шага уже полный, иначе стопы скользят);
        // стоя на месте при развороте человек переступает ногами.
        let turn_step = (self.yaw_rate.abs() / 3.0).min(0.45) * (1.0 - smooth01(speed / 0.6));
        let walk_want = (speed / 0.8).min(1.0).max(turn_step);
        self.walk += (walk_want - self.walk) * (1.0 - (-9.0 * dt).exp());
        self.phase += speed * dt / rig::step_cycle(speed.max(0.8)) * TAU + turn_step * self.yaw_rate.abs() * dt * 0.8;
        self.phase = self.phase.rem_euclid(TAU * 64.0);
    }
}

/// Сколько длится перетекание из позы в позу, с.
const FADE_SECS: f32 = 0.32;

/// Мягкие переходы между позами: при смене занятия или резком скачке поза перетекает.
#[derive(Clone, Copy, Debug, Default)]
pub struct PoseFade {
    from: Option<RigPose>,
    k: f32,
    /// Что показали в прошлый раз и какую цель тогда считали.
    shown: Option<RigPose>,
    last_target: Option<RigPose>,
}

/// Наибольший угол (рад) между суставами двух поз.
pub fn pose_gap(a: &RigPose, b: &RigPose) -> f32 {
    a.rot.iter().zip(b.rot.iter()).map(|(x, y)| x.angle_between(*y)).fold(0.0, f32::max)
}

impl PoseFade {
    /// Забыть прошлую позу: следующая встанет сразу (первый кадр, легла в постель).
    pub fn reset(&mut self) {
        *self = PoseFade::default();
    }

    /// Начать перетекание из того, что видно сейчас.
    pub fn restart(&mut self) {
        if let Some(s) = self.shown {
            self.from = Some(s);
            self.k = 0.0;
        }
    }

    /// Идёт ли перетекание (доля 0..1), для предметов в руках.
    pub fn progress(&self) -> Option<f32> {
        self.from.map(|_| smooth01(self.k))
    }

    /// Поза на экран: цель `target`, `dt` — время с прошлого вызова. Резкий скачок цели
    /// (сустав повернулся быстрее, чем может рука человека) сам запускает перетекание.
    pub fn apply(&mut self, target: RigPose, dt: f32) -> RigPose {
        if let Some(last) = self.last_target
            && self.from.is_none()
            && pose_gap(&last, &target) > (14.0 * dt).max(0.3)
        {
            self.restart();
        }
        self.last_target = Some(target);
        let out = match self.from {
            Some(from) => {
                self.k = (self.k + dt / FADE_SECS).min(1.0);
                let e = smooth01(self.k);
                if self.k >= 1.0 {
                    self.from = None;
                }
                rig::blend(&from, &target, e)
            }
            None => target,
        };
        self.shown = Some(out);
        out
    }
}

// ---------------------------------------------------------------------------------------------
// Интерполяция снимков сервера

/// На столько секунд в прошлом рисуем бойцов: три снимка по 1/30 с — с запасом на потерянный пакет.
pub const INTERP_DELAY: f64 = 0.1;
/// Дальше последнего снимка продолжаем движение не дольше этого, потом стоим.
const MAX_EXTRAP: f64 = 0.15;

/// Сопоставление времени сервера (по номеру снимка) и времени клиента.
#[derive(Resource, Default)]
pub struct SnapClock {
    /// Время клиента минус время сервера для самого быстрого пакета.
    offset: Option<f64>,
}

impl SnapClock {
    /// Пришёл снимок с временем сервера `server_t` в момент `now` (время клиента).
    pub fn note(&mut self, now: f64, server_t: f64) {
        let sample = now - server_t;
        self.offset = Some(match self.offset {
            // Сервер перезапустился или сильно отстал — начинаем заново.
            Some(o) if (sample - o).abs() > 1.0 => sample,
            // Пакет пришёл быстрее прежних — принимаем сразу; медленнее — подстраиваемся понемногу
            // (дрожь доставки этим отсекается, а дрейф часов — нет).
            Some(o) if sample < o => sample,
            Some(o) => o + (sample - o) * 0.01,
            None => sample,
        });
    }

    /// Какое время сервера рисовать сейчас.
    pub fn render_time(&self, now: f64) -> Option<f64> {
        self.offset.map(|o| now - o - INTERP_DELAY)
    }
}

/// Последние положения бойца из снимков: (время сервера, место, поворот).
#[derive(Clone, Debug, Default)]
pub struct Track {
    pts: VecDeque<(f64, Vec3, f32)>,
}

impl Track {
    pub fn push(&mut self, t: f64, pos: Vec3, yaw: f32) {
        if let Some(&(last, _, _)) = self.pts.back() {
            if t <= last && t > last - 1.0 {
                // Запоздавший или повторный снимок.
                return;
            }
            if t <= last - 1.0 || t > last + 5.0 {
                self.pts.clear();
            }
        }
        self.pts.push_back((t, pos, yaw));
        while self.pts.len() > 10 {
            self.pts.pop_front();
        }
    }

    /// Место и поворот в момент `t` времени сервера.
    pub fn sample(&self, t: f64) -> Option<(Vec3, f32)> {
        let &(t1, p1, y1) = self.pts.back()?;
        if t >= t1 {
            // Новее последнего снимка: чуть продолжаем движение, если оно было.
            if self.pts.len() >= 2 {
                let &(t0, p0, _) = &self.pts[self.pts.len() - 2];
                let span = t1 - t0;
                if span > 1e-4 && span < 0.5 {
                    let ahead = (t - t1).min(MAX_EXTRAP) / span;
                    return Some((p1 + (p1 - p0) * ahead as f32, y1));
                }
            }
            return Some((p1, y1));
        }
        let &(t0, p0, y0) = self.pts.front()?;
        if t <= t0 {
            return Some((p0, y0));
        }
        let i = self.pts.partition_point(|&(pt, _, _)| pt <= t);
        let (ta, pa, ya) = self.pts[i - 1];
        let (tb, pb, yb) = self.pts[i];
        let k = ((t - ta) / (tb - ta).max(1e-6)) as f32;
        Some((pa.lerp(pb, k), ya + angle_diff(ya, yb) * k))
    }
}

// ---------------------------------------------------------------------------------------------
// Сцена для серии кадров: `MRPG_MOTION_SHOWCASE=x,y,z` (с `MRPG_CAM` в режиме host)

/// Двое одинаковых горожан идут один и тот же путь (стоят, идут, поворачивают за угол,
/// останавливаются и оборачиваются): дальний — как раньше (рывками), ближний — с плавностью.
/// Время сцены идёт ровно по 1/30 с за кадр (на программном рендере кадры медленные), каждые
/// `MRPG_MOTION_EVERY` кадров (по умолчанию 6 = 0,2 с) — снимок `MRPG_MOTION_DIR/motion_NNN.png`;
/// снимать начинают через `MRPG_MOTION_WAIT` настоящих секунд (пока собираются шейдеры).
pub struct MotionShowcasePlugin;

impl Plugin for MotionShowcasePlugin {
    fn build(&self, app: &mut App) {
        if std::env::var_os("MRPG_MOTION_SHOWCASE").is_some() {
            app.add_systems(Update, (spawn_showcase, step_showcase).chain().in_set(rig::PoseSet));
        }
    }
}

#[derive(Component)]
struct ShowFigure {
    smooth: bool,
    origin: Vec3,
    mover: Mover,
    fade: PoseFade,
    yaw: f32,
}

/// Путь сцены в момент `t`: место (относительно начала), поворот, идёт ли, сколько прошёл.
fn script(t: f32) -> (Vec3, f32, bool, f32) {
    use std::f32::consts::FRAC_PI_2;
    const V: f32 = 1.3;
    let (t0, leg1, leg2) = (0.6, 2.6, 1.1);
    let (t1, t2) = (t0 + leg1 / V, t0 + (leg1 + leg2) / V);
    if t < t0 {
        (Vec3::ZERO, -FRAC_PI_2, false, 0.0)
    } else if t < t1 {
        let d = (t - t0) * V;
        (Vec3::X * d, -FRAC_PI_2, true, d)
    } else if t < t2 {
        let d = (t - t1) * V;
        (Vec3::X * leg1 + Vec3::Z * d, PI, true, leg1 + d)
    } else {
        // Пришёл и оборачивается к собеседнику слева.
        let yaw = if t < t2 + 0.5 { PI } else { FRAC_PI_2 };
        (Vec3::X * leg1 + Vec3::Z * leg2, yaw, false, leg1 + leg2)
    }
}

const SCRIPT_END: f32 = 5.4;

fn spawn_showcase(mut commands: Commands, mut cams: Query<&mut Transform, With<crate::client::WaitingCamera>>, mut done: Local<bool>) {
    if *done {
        return;
    }
    let Ok(mut cam) = cams.single_mut() else { return };
    *done = true;
    let v: Vec<f32> = std::env::var("MRPG_MOTION_SHOWCASE").unwrap_or_default().split(',').filter_map(|s| s.trim().parse().ok()).collect();
    let o = if v.len() == 3 { Vec3::new(v[0], v[1], v[2]) } else { crate::level::place_pos("agora").unwrap_or_default() + Vec3::new(4.0, 0.0, 4.0) };
    // `MRPG_MOTION_ONLY=old|new` — один горожанин (для снимков «было / стало» рядом).
    let only = std::env::var("MRPG_MOTION_ONLY").ok();
    let lanes: Vec<(bool, f32)> = match only.as_deref() {
        Some("old") => vec![(false, 0.0)],
        Some("new") => vec![(true, 0.0)],
        _ => vec![(false, -1.9), (true, 0.0)],
    };
    for (smooth, lane) in lanes {
        let origin = o + Vec3::new(-1.6, 0.0, lane);
        let outfit = crate::residents::outfit(crate::level::Role::Householder, 107);
        let (p, yaw, _, _) = script(0.0);
        commands
            .spawn((
                ShowFigure { smooth, origin, mover: Mover::default(), fade: PoseFade::default(), yaw },
                Transform::from_translation(origin + p).with_rotation(Quat::from_rotation_y(yaw)),
                Visibility::default(),
            ))
            .with_children(|c| {
                c.spawn((crate::client::BodyRig, rig::NeedsRig(outfit), Transform::default(), Visibility::default()));
            });
    }
    if std::env::var("MRPG_CAM").is_err() || std::env::var("MRPG_CAM").is_ok_and(|s| s.split(',').count() != 6) {
        *cam = Transform::from_translation(o + Vec3::new(0.0, 1.9, 4.6)).looking_at(o + Vec3::new(0.0, 0.8, -0.8), Vec3::Y);
    }
}

#[allow(clippy::type_complexity)]
fn step_showcase(
    mut commands: Commands,
    real: Res<Time<Real>>,
    mut figures: Query<(&mut ShowFigure, &mut Transform, &Children)>,
    mut poses: Query<&mut RigPose>,
    mut state: Local<(u32, u32)>,
    mut exit: MessageWriter<AppExit>,
) {
    let wait: f32 = std::env::var("MRPG_MOTION_WAIT").ok().and_then(|s| s.parse().ok()).unwrap_or(0.0);
    let every: u32 = std::env::var("MRPG_MOTION_EVERY").ok().and_then(|s| s.parse().ok()).unwrap_or(6).max(1);
    let dir = std::env::var("MRPG_MOTION_DIR").unwrap_or_else(|_| ".".into());
    let running = real.elapsed_secs() >= wait;
    let (frame, shots) = &mut *state;
    let dt = 1.0 / 30.0;
    let t = *frame as f32 * dt;
    for (mut f, mut tf, children) in &mut figures {
        let (p, plan_yaw, walking, walked) = script(t);
        let target = f.origin + p;
        let mut input = rig::PoseInput { time: t + 3.0, ..default() };
        let pose = if f.smooth {
            f.mover.follow(target, plan_yaw, walking, 0.0, if running { dt } else { 0.0 });
            input.walk = f.mover.walk;
            input.walk_phase = f.mover.phase;
            input.speed = f.mover.speed().max(0.8);
            input.lean += f.mover.lean();
            *tf = Transform::from_translation(f.mover.pos).with_rotation(Quat::from_rotation_y(f.mover.yaw));
            f.fade.apply(rig::solve_pose(&input).pose, dt)
        } else {
            // Как было: точно по плану, поворот с постоянной скоростью, шаг включается сразу.
            if running {
                let d = angle_diff(f.yaw, plan_yaw);
                f.yaw += d.clamp(-5.0 * dt, 5.0 * dt);
            }
            input.walk = if walking { 1.0 } else { 0.0 };
            input.walk_phase = walked / rig::step_cycle(1.3) * TAU;
            *tf = Transform::from_translation(target).with_rotation(Quat::from_rotation_y(f.yaw));
            rig::solve_pose(&input).pose
        };
        for c in children.iter() {
            if let Ok(mut rp) = poses.get_mut(c) {
                *rp = pose;
            }
        }
    }
    if !running {
        return;
    }
    if frame.is_multiple_of(every) {
        info!("сцена движений: снимок {} (t = {t:.2} с)", *shots);
        commands
            .spawn(bevy::render::view::screenshot::Screenshot::primary_window())
            .observe(bevy::render::view::screenshot::save_to_disk(format!("{dir}/motion_{:03}.png", *shots)));
        *shots += 1;
    }
    *frame += 1;
    if t > SCRIPT_END + 0.5 {
        exit.write(AppExit::Success);
    }
}

/// Студия для серии кадров без загрузки города (на программном рендере город не помещается в
/// память): `medieval_rpg motion-shots [папка]` — двое горожан на мощёной площадке, свет дня.
/// Окно не забирает фокус и не захватывает мышь.
pub fn run_studio(dir: &str) {
    use bevy::window::{WindowPosition, WindowResolution};
    // SAFETY: других потоков ещё нет.
    unsafe {
        std::env::set_var("MRPG_MOTION_SHOWCASE", "0,0,0");
        std::env::set_var("MRPG_MOTION_DIR", dir);
        if std::env::var_os("MRPG_MOTION_WAIT").is_none() {
            std::env::set_var("MRPG_MOTION_WAIT", "20");
        }
    }
    let _ = std::fs::create_dir_all(dir);
    App::new()
        .add_plugins(
            DefaultPlugins
                .set(WindowPlugin {
                    primary_window: Some(Window {
                        title: "Движения людей".into(),
                        resolution: WindowResolution::new(1600, 900),
                        focused: false,
                        position: WindowPosition::At(IVec2::new(40, 40)),
                        ..default()
                    }),
                    ..default()
                }),
        )
        .add_plugins((rig::RigPlugin, MotionShowcasePlugin))
        .add_systems(Startup, setup_studio)
        .run();
}

fn setup_studio(mut commands: Commands, server: Res<AssetServer>, mut meshes: ResMut<Assets<Mesh>>, mut materials: ResMut<Assets<StandardMaterial>>) {
    use bevy::image::{ImageAddressMode, ImageLoaderSettings, ImageSampler, ImageSamplerDescriptor};
    fn repeat(s: &mut ImageLoaderSettings) {
        s.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor { address_mode_u: ImageAddressMode::Repeat, address_mode_v: ImageAddressMode::Repeat, ..ImageSamplerDescriptor::linear() });
    }
    let albedo: Handle<Image> = server.load_builder().with_settings(repeat).load("textures/surface/flagstone_albedo.jpg");
    let normal: Handle<Image> = server
        .load_builder()
        .with_settings(|s: &mut ImageLoaderSettings| {
            repeat(s);
            s.is_srgb = false;
        })
        .load("textures/surface/flagstone_nrm.jpg");
    let mut ground = Plane3d::default().mesh().size(30.0, 30.0).build();
    if let Some(bevy::mesh::VertexAttributeValues::Float32x2(uv)) = ground.attribute_mut(Mesh::ATTRIBUTE_UV_0) {
        for t in uv.iter_mut() {
            *t = [t[0] * 12.0, t[1] * 12.0];
        }
    }
    let _ = ground.generate_tangents();
    commands.spawn((
        Mesh3d(meshes.add(ground)),
        MeshMaterial3d(materials.add(StandardMaterial { base_color_texture: Some(albedo), normal_map_texture: Some(normal), perceptual_roughness: 0.9, ..default() })),
    ));
    commands.spawn((
        DirectionalLight { illuminance: 18000.0, shadow_maps_enabled: true, color: Color::srgb(1.0, 0.95, 0.88), ..default() },
        Transform::from_xyz(-5.0, 8.0, 3.0).looking_at(Vec3::ZERO, Vec3::Y),
    ));
    commands.insert_resource(GlobalAmbientLight { color: Color::srgb(0.75, 0.8, 0.95), brightness: 900.0, ..default() });
    commands.insert_resource(ClearColor(Color::srgb(0.62, 0.72, 0.84)));
    commands.spawn((Camera3d::default(), Transform::default(), crate::client::WaitingCamera));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spring_settles_without_overshoot() {
        let (mut x, mut v) = (0.0, 0.0);
        let mut max: f32 = 0.0;
        for _ in 0..300 {
            (x, v) = spring(x, v, 1.0, 10.0, 1.0 / 60.0);
            max = max.max(x);
        }
        assert!((x - 1.0).abs() < 1e-3);
        assert!(max <= 1.0 + 1e-4, "перелёт {max}");
    }

    #[test]
    fn spring_does_not_depend_on_frame_rate() {
        let run = |steps: usize| {
            let (mut x, mut v) = (0.0, 0.0);
            for _ in 0..steps {
                (x, v) = spring(x, v, 1.0, 8.0, 0.5 / steps as f32);
            }
            x
        };
        assert!((run(15) - run(240)).abs() < 1e-4);
    }

    /// Житель на ходу: скорость на экране та же, что по плану, стопы не скользят (фаза идёт по
    /// пройденному пути), без рывков скорости; на остановке — плавное торможение.
    #[test]
    fn mover_walks_smoothly_and_stops() {
        let mut m = Mover::default();
        let dt = 1.0 / 60.0;
        let mut target = Vec3::ZERO;
        m.follow(target, 0.0, false, 0.0, dt);
        let mut last_speed = 0.0;
        let mut max_jerk: f32 = 0.0;
        for i in 0..240 {
            let walking = i < 180;
            if walking {
                target += Vec3::NEG_Z * 1.3 * dt;
            }
            m.follow(target, 0.0, walking, 0.0, dt);
            let s = m.speed();
            max_jerk = max_jerk.max((s - last_speed).abs() / dt);
            last_speed = s;
            if i == 170 {
                assert!((s - 1.3).abs() < 0.05, "скорость на ходу {s}");
                assert!(m.walk > 0.95);
                assert!(target.distance(m.pos) <= MAX_LAG + 1e-3);
            }
        }
        // Разгон с места не быстрее ~10 м/с² (без рывка).
        assert!(max_jerk < 11.0, "рывок скорости {max_jerk}");
        assert!(m.speed() < 0.05);
        assert!(m.walk < 0.15);
        assert!(m.pos.distance(target) < 0.02);
    }

    #[test]
    fn mover_turns_with_ease() {
        let mut m = Mover::default();
        let dt = 1.0 / 60.0;
        m.follow(Vec3::ZERO, 0.0, false, 0.0, dt);
        let mut rates = Vec::new();
        for _ in 0..90 {
            m.follow(Vec3::ZERO, PI * 0.9, false, 0.0, dt);
            rates.push(m.yaw_rate());
        }
        // Поворот начинается мягко (не мгновенной скоростью) и почти закончен за 1,5 с.
        assert!(rates[0].abs() < 1.0, "старт поворота {}", rates[0]);
        assert!(rates.iter().all(|r| r.abs() <= MAX_YAW_RATE + 1e-4));
        assert!(angle_diff(m.yaw, PI * 0.9).abs() < 0.05, "не довернулся: {}", m.yaw);
        // Стоя на месте при повороте переступает ногами.
        let mut m2 = Mover::default();
        m2.follow(Vec3::ZERO, 0.0, false, 0.0, dt);
        let mut stepped: f32 = 0.0;
        for _ in 0..30 {
            m2.follow(Vec3::ZERO, PI * 0.9, false, 0.0, dt);
            stepped = stepped.max(m2.walk);
        }
        assert!(stepped > 0.1);
    }

    #[test]
    fn fade_hides_pose_pops() {
        let a = RigPose::default();
        let mut b = RigPose::default();
        b.rot[3] = Quat::from_rotation_x(1.4);
        let mut f = PoseFade::default();
        f.apply(a, 1.0 / 60.0);
        let first = f.apply(b, 1.0 / 60.0);
        // Рука не прыгает на 1,4 рад за кадр.
        assert!(pose_gap(&a, &first) < 0.1);
        let mut out = first;
        for _ in 0..30 {
            out = f.apply(b, 1.0 / 60.0);
        }
        assert!(pose_gap(&out, &b) < 3e-3);
        // Плавное движение (ходьба) не задерживается.
        let mut g = PoseFade::default();
        for i in 0..60 {
            let mut p = RigPose::default();
            p.rot[3] = Quat::from_rotation_x((i as f32 * 0.15).sin() * 0.5);
            let shown = g.apply(p, 1.0 / 60.0);
            assert!(pose_gap(&shown, &p) < 2e-3);
        }
    }

    #[test]
    fn track_interpolates_between_snapshots() {
        let mut tr = Track::default();
        for i in 0..5 {
            tr.push(i as f64 / 30.0, Vec3::X * i as f32 * 0.1, 0.0);
        }
        let (p, _) = tr.sample(1.5 / 30.0).unwrap();
        assert!((p.x - 0.15).abs() < 1e-4);
        // Старый пакет не откатывает.
        tr.push(1.0 / 30.0, Vec3::splat(9.0), 0.0);
        assert!((tr.sample(4.0 / 30.0).unwrap().0.x - 0.4).abs() < 1e-4);
        // Дальше последнего — недолго продолжаем движение и останавливаемся.
        let far = tr.sample(10.0).unwrap().0.x;
        assert!(far > 0.4 && far < 0.4 + 0.1 * (MAX_EXTRAP * 30.0) as f32 + 1e-3);
        // Поворот через ±π идёт коротким путём.
        let mut ty = Track::default();
        ty.push(0.0, Vec3::ZERO, PI - 0.1);
        ty.push(1.0, Vec3::ZERO, -PI + 0.1);
        let y = ty.sample(0.5).unwrap().1;
        assert!(angle_diff(y, PI).abs() < 1e-3);
    }

    #[test]
    fn clock_ignores_late_packets() {
        let mut c = SnapClock::default();
        c.note(10.0, 0.0);
        c.note(10.1, 0.0333); // пришёл с опозданием
        c.note(10.0667, 0.0667);
        let r = c.render_time(10.0667).unwrap();
        assert!((r - (0.0667 - INTERP_DELAY)).abs() < 0.01, "{r}");
    }
}

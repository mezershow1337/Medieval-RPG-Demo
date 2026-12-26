//! Подгрузка текстур моделей по расстоянию: в видеокарте у текстуры модели только те
//! мип-уровни, до которых видеокарта может дойти на экране сейчас.
//!
//! Текстуры моделей — 2048 (люди, одежда, доспехи, щиты, камни, предметы). Все вместе с
//! мип-уровнями в BC7 это 5–6 ГБ, а на экране крупные уровни нужны только вещам рядом с
//! камерой: предмет в двадцати метрах занимает на экране сотню пикселей, и видеокарта
//! берёт у его текстуры уровень 256, сколько бы ни лежало выше. Поэтому:
//!
//! - загрузчик (`model_textures`) сразу отдаёт уровни до [`START`] (512) — с диска читается
//!   только эта часть файла кэша;
//! - раз в [`PLAN_EVERY`] здесь для каждой текстуры считается, какой уровень нужен: по
//!   ближайшей к камере модели с этой текстурой — её радиусу на экране в пикселях с запасом
//!   ×[`MARGIN`]. Для самой «плотной» модели (шар, кувшин, шлем: текстура разложена по всей
//!   поверхности) видеокарта выбирает уровень около 4× радиуса на экране, у вытянутых
//!   (клинок, древко) — много мельче; ×8 — ещё уровень сверху на анизотропную выборку под
//!   острым углом и на быстрое приближение. Направление взгляда не учитывается: обернулся —
//!   вещи за спиной уже с полной текстурой;
//! - недостающие уровни читаются из кэша на диске в фоне (пул сжатия) и уходят в видеокарту в
//!   пределах общего бюджета кадра (`gpu_upload`); материалы с этой текстурой отмечаются
//!   изменёнными, чтобы видеокарта взяла новую;
//! - лишние уровни отпускаются, только если нужда в них пропала дольше чем на [`DROP_AFTER`].
//!
//! Картинка на экране та же, что и с полными текстурами: видеокарта и так не выбирает уровни
//! крупнее нужного. Без сжатия BC7 или без кэша на диске (`MRPG_TEX_CACHE=off`) подгрузки нет —
//! текстуры грузятся целиком, как раньше. `MRPG_STREAM=0` — выключить подгрузку.

use bevy::asset::{AssetEvent, AssetEventSystems};
use bevy::camera::primitives::Aabb;
use bevy::prelude::*;
use bevy::tasks::Task;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

/// Уровни, которые грузятся сразу (большая сторона). 512 в BC7 с мипами — 0,35 МБ.
pub const START: u32 = 512;
/// Меньше этого текстура не опускается.
const MIN_SIDE: u32 = 512;
/// Запас к радиусу модели на экране: ×4 — уровень, который видеокарта выберет у самой
/// «плотной» модели, ×8 — ещё уровень сверху.
const MARGIN: f32 = 8.0;
/// Как часто пересчитывать, какие уровни нужны.
const PLAN_EVERY: f32 = 0.1;
/// Сколько нужда в крупных уровнях должна отсутствовать, чтобы их отпустить.
const DROP_AFTER: f32 = 4.0;
/// Сколько байт крупных уровней уходит в видеокарту за кадр в игре. Общий бюджет кадра (`gpu_upload`,
/// 128 МБ) рассчитан на экран загрузки, а на ходу такая порция — рывок: у прилавка крупные уровни
/// просят десятки текстур сразу. Запас [`MARGIN`] даёт им время прийти по частям.
const PER_FRAME: u64 = 12 << 20;
/// Не чаще чем раз в столько секунд заново сопоставлять материалы и текстуры (когда материалы
/// или текстуры появились, пропали или изменились).
const REMAP_EVERY: f32 = 1.0;

/// Что нужно знать о текстуре, чтобы подгружать её уровни: ключ файла в кэше и полный размер.
#[derive(Clone, Copy, Debug)]
pub struct StreamInfo {
    key: crate::tex_compress::Key,
    width: u32,
    height: u32,
    /// Предел по настройке «Текстуры» и полному размеру.
    max_side: u32,
}

impl StreamInfo {
    /// `None` — текстура и так не крупнее [`START`]: подгружать нечего.
    pub fn new(key: crate::tex_compress::Key, width: u32, height: u32) -> Option<Self> {
        let cap = crate::textures::texture_cap();
        let full = width.max(height);
        let max_side = if cap == 0 { full } else { full.min(cap) };
        (max_side > START).then_some(Self { key, width, height, max_side })
    }

    fn bytes(&self, side: u32) -> u64 {
        // Уровни от `side` и мельче: каждая сторона уменьшена одинаково.
        let full = self.width.max(self.height);
        let mut shift = 0;
        while (full >> shift) > side && shift < 15 {
            shift += 1;
        }
        let (mut w, mut h) = ((self.width >> shift).max(1), (self.height >> shift).max(1));
        let mut total = 0u64;
        loop {
            total += crate::tex_compress::bc7_level_bytes(w, h) as u64;
            if w == 1 && h == 1 {
                return total;
            }
            (w, h) = ((w / 2).max(1), (h / 2).max(1));
        }
    }
}

/// Включена ли подгрузка: нужны сжатие BC7 и кэш на диске (уровни читаются из него).
pub fn enabled() -> bool {
    crate::tex_compress::enabled() && crate::tex_compress::cache_dir().is_some() && !std::env::var("MRPG_STREAM").is_ok_and(|v| v == "0" || v.eq_ignore_ascii_case("off"))
}

/// Загрузчик кладёт сюда сведения по пути ассета, система забирает их по событию «добавлена».
static REGISTRY: Mutex<Option<HashMap<String, StreamInfo>>> = Mutex::new(None);

pub fn register(path: &str, info: StreamInfo) {
    REGISTRY.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).insert(path.to_string(), info);
}

fn take_registered(path: &str) -> Option<StreamInfo> {
    REGISTRY.lock().unwrap_or_else(|e| e.into_inner()).as_mut()?.remove(path)
}

static PENDING: AtomicUsize = AtomicUsize::new(0);
static COUNT: AtomicUsize = AtomicUsize::new(0);
static RESIDENT: AtomicU64 = AtomicU64::new(0);
static FULL: AtomicU64 = AtomicU64::new(0);

/// Сколько текстур ждут подгрузки крупных уровней (экран загрузки ждёт и их).
pub fn pending() -> usize {
    PENDING.load(Ordering::Relaxed)
}

/// Для отчёта о видеопамяти: сколько текстур подгружается, сколько байт их уровней в
/// видеокарте сейчас и сколько было бы целиком.
pub fn stats() -> (usize, u64, u64) {
    (COUNT.load(Ordering::Relaxed), RESIDENT.load(Ordering::Relaxed), FULL.load(Ordering::Relaxed))
}

pub struct TexStreamPlugin;

impl Plugin for TexStreamPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Streamer>().add_systems(PostUpdate, (track, forget, watch.run_if(plan_due), plan, apply).chain().after(AssetEventSystems).after(crate::gpu_upload::UploadPacing));
    }
}

struct Tex {
    info: StreamInfo,
    /// Большая сторона верхнего уровня в видеокарте сейчас.
    resident: u32,
    /// Сколько нужно по последнему расчёту.
    want: u32,
    /// Сколько уже длится нужда меньше половины того, что в видеокарте.
    low_for: f32,
    /// Идёт чтение уровней с диска.
    loading: bool,
    /// Файла в кэше нет (удалили) — остаётся как есть.
    failed: bool,
}

/// Сущность с `StandardMaterial`: центр и радиус в мире и материал.
struct Watch {
    entity: Entity,
    center: Vec3,
    radius: f32,
    mat: AssetId<StandardMaterial>,
    /// Номер материала в [`Streamer::mats`]; `u32::MAX` — у материала нет подгружаемых текстур.
    mi: u32,
}

#[derive(Resource, Default)]
struct Streamer {
    tex: HashMap<AssetId<Image>, Tex>,
    /// Материалы с подгружаемыми текстурами (по номеру) и их текстуры.
    mats: Vec<(AssetId<StandardMaterial>, Vec<AssetId<Image>>)>,
    mat_index: HashMap<AssetId<StandardMaterial>, u32>,
    /// Текстура → материалы с ней (их надо отметить изменёнными после подмены уровней).
    users: HashMap<AssetId<Image>, Vec<AssetId<StandardMaterial>>>,
    /// Сущности с материалами. Обновляются по изменениям (новые, сдвинутые, убранные), а не
    /// перебором всего мира при каждом расчёте: в мире десятки тысяч сущностей.
    watch: Vec<Watch>,
    watch_at: HashMap<Entity, u32>,
    /// Материалы или текстуры поменялись — сопоставить заново (не чаще [`REMAP_EVERY`]).
    remap_due: bool,
    remap_in: f32,
    /// Материалы, которые отметил изменёнными сам [`apply`]: их событие «изменён» — не повод
    /// сопоставлять заново.
    touched: HashSet<AssetId<StandardMaterial>>,
    /// Когда считали в прошлый раз (секунды с запуска).
    last_plan: Option<f32>,
    tasks: Vec<(AssetId<Image>, u32, Task<Option<crate::tex_compress::Tail>>)>,
    ready: VecDeque<(AssetId<Image>, u32, crate::tex_compress::Tail)>,
}

/// Новые текстуры моделей — в учёт; материалы — к текстурам.
fn track(
    mut events: MessageReader<AssetEvent<Image>>,
    mut mat_events: MessageReader<AssetEvent<StandardMaterial>>,
    server: Res<AssetServer>,
    materials: Res<Assets<StandardMaterial>>,
    images: Res<Assets<Image>>,
    time: Res<Time>,
    mut s: ResMut<Streamer>,
) {
    for ev in events.read() {
        match ev {
            AssetEvent::Added { id } => {
                let Some(path) = server.get_path(*id) else { continue };
                let path = path.path().to_string_lossy().replace('\\', "/");
                let Some(info) = take_registered(&path) else { continue };
                let Some(img) = images.get(*id) else { continue };
                let size = img.texture_descriptor.size;
                s.tex.insert(*id, Tex { info, resident: size.width.max(size.height), want: MIN_SIDE, low_for: 0.0, loading: false, failed: false });
                s.remap_due = true;
            }
            AssetEvent::Removed { id } | AssetEvent::Unused { id } => {
                if s.tex.remove(id).is_some() {
                    s.users.remove(id);
                    s.remap_due = true;
                }
            }
            _ => {}
        }
    }
    for ev in mat_events.read() {
        match ev {
            AssetEvent::Modified { id } if s.touched.contains(id) => {}
            AssetEvent::Added { .. } | AssetEvent::Modified { .. } | AssetEvent::Removed { .. } | AssetEvent::Unused { .. } => s.remap_due = true,
            AssetEvent::LoadedWithDependencies { .. } => {}
        }
    }
    s.touched.clear();
    s.remap_in -= time.delta_secs();
    if !s.remap_due || s.remap_in > 0.0 {
        return;
    }
    s.remap_due = false;
    s.remap_in = REMAP_EVERY;
    let Streamer { tex, mats, mat_index, users, watch, .. } = &mut *s;
    mats.clear();
    mat_index.clear();
    users.clear();
    for (mid, m) in materials.iter() {
        let list: Vec<AssetId<Image>> = [&m.base_color_texture, &m.normal_map_texture, &m.metallic_roughness_texture, &m.occlusion_texture, &m.emissive_texture]
            .into_iter()
            .flatten()
            .map(Handle::id)
            .filter(|id| tex.contains_key(id))
            .collect();
        if list.is_empty() {
            continue;
        }
        for img in &list {
            users.entry(*img).or_default().push(mid);
        }
        mat_index.insert(mid, mats.len() as u32);
        mats.push((mid, list));
    }
    for w in watch.iter_mut() {
        w.mi = mat_index.get(&w.mat).copied().unwrap_or(u32::MAX);
    }
}

/// Сущности, у которых материала больше нет, — вон из учёта. Каждый кадр: сообщения об этом живут
/// всего два.
fn forget(mut removed: RemovedComponents<MeshMaterial3d<StandardMaterial>>, mut s: ResMut<Streamer>) {
    let Streamer { watch, watch_at, .. } = &mut *s;
    for e in removed.read() {
        let Some(i) = watch_at.remove(&e) else { continue };
        watch.swap_remove(i as usize);
        if let Some(moved) = watch.get(i as usize) {
            watch_at.insert(moved.entity, i);
        }
    }
}

/// Пора ли считать, какие уровни нужны.
fn plan_due(time: Res<Time>, s: Res<Streamer>) -> bool {
    s.last_plan.is_none_or(|t| time.elapsed_secs() - t >= PLAN_EVERY)
}

/// Сущности с материалами: новые и сдвинутые с прошлого раза — в учёт (центр и радиус в мире).
/// Только перед расчётом: искать их среди всех моделей мира каждый кадр незачем.
#[allow(clippy::type_complexity)]
fn watch(
    changed: Query<
        (Entity, &MeshMaterial3d<StandardMaterial>, &GlobalTransform, Option<&Aabb>),
        Or<(Changed<GlobalTransform>, Changed<MeshMaterial3d<StandardMaterial>>, Changed<Aabb>)>,
    >,
    mut s: ResMut<Streamer>,
) {
    let Streamer { watch, watch_at, mat_index, .. } = &mut *s;
    for (entity, mat, tf, aabb) in &changed {
        let (center, half) = aabb.map_or((Vec3::ZERO, Vec3::splat(0.5)), |a| (Vec3::from(a.center), Vec3::from(a.half_extents)));
        // Масштаб по осям — длины столбцов матрицы (без полного разложения на поворот).
        let m = tf.affine().matrix3;
        let scale = Vec3::new(m.x_axis.length(), m.y_axis.length(), m.z_axis.length());
        let w = Watch {
            entity,
            center: tf.transform_point(center),
            radius: (half * scale).length().max(0.01),
            mat: mat.id(),
            mi: mat_index.get(&mat.id()).copied().unwrap_or(u32::MAX),
        };
        match watch_at.get(&entity) {
            Some(&i) => watch[i as usize] = w,
            None => {
                watch_at.insert(entity, watch.len() as u32);
                watch.push(w);
            }
        }
    }
}

/// Какая большая сторона текстуры нужна модели радиусом `radius` на расстоянии `dist` (от
/// центра) при фокусном расстоянии камеры `focal_px` в пикселях.
#[cfg(test)]
fn need_side(radius: f32, dist: f32, focal_px: f32, max_side: u32) -> u32 {
    clamp_side(need_px(radius, dist, focal_px), max_side)
}

/// Нужная сторона без предела текстуры: степень двойки; камера внутри модели — `u32::MAX`.
fn need_px(radius: f32, dist: f32, focal_px: f32) -> u32 {
    if dist <= radius * 1.05 {
        return u32::MAX;
    }
    let px = radius / (dist - radius) * focal_px * MARGIN;
    (px.ceil().clamp(1.0, 65536.0) as u32).next_power_of_two()
}

fn clamp_side(side: u32, max_side: u32) -> u32 {
    side.clamp(MIN_SIDE.min(max_side), max_side)
}

fn plan(cameras: Query<(&Camera, &GlobalTransform, &Projection), With<Camera3d>>, time: Res<Time>, mut s: ResMut<Streamer>) {
    let now = time.elapsed_secs();
    let dt = s.last_plan.map_or(PLAN_EVERY, |t| now - t);
    if dt < PLAN_EVERY && s.last_plan.is_some() {
        return;
    }
    s.last_plan = Some(now);
    // Камеры: положение и фокусное расстояние в пикселях (по высоте кадра).
    let eyes: Vec<(Vec3, f32)> = cameras
        .iter()
        .filter(|(c, ..)| c.is_active)
        .filter_map(|(c, t, p)| {
            let Projection::Perspective(p) = p else { return None };
            let h = c.physical_viewport_size().map_or(1080.0, |v| v.y as f32);
            Some((t.translation(), h * 0.5 / (p.fov * 0.5).tan()))
        })
        .collect();
    if eyes.is_empty() || s.tex.is_empty() {
        return;
    }
    // Сначала по материалам (самая близкая к экрану сущность с ним), потом по их текстурам.
    let mut need = vec![0u32; s.mats.len()];
    for w in &s.watch {
        let Some(n) = need.get_mut(w.mi as usize) else { continue };
        let side = eyes.iter().map(|(eye, focal)| need_px(w.radius, eye.distance(w.center), *focal)).max().unwrap_or(0);
        *n = (*n).max(side);
    }
    let mut want: HashMap<AssetId<Image>, u32> = HashMap::with_capacity(s.tex.len());
    for ((_, list), &n) in s.mats.iter().zip(&need) {
        if n == 0 {
            continue;
        }
        for img in list {
            let Some(t) = s.tex.get(img) else { continue };
            let w = want.entry(*img).or_insert(MIN_SIDE);
            *w = (*w).max(clamp_side(n, t.info.max_side));
        }
    }
    let Streamer { tex, tasks, .. } = &mut *s;
    let mut resident = 0u64;
    let mut full = 0u64;
    for (id, t) in tex.iter_mut() {
        t.want = want.get(id).copied().unwrap_or(MIN_SIDE).min(t.info.max_side);
        resident += t.info.bytes(t.resident);
        full += t.info.bytes(t.info.max_side);
        if t.loading || t.failed {
            continue;
        }
        let target = if t.want > t.resident {
            t.low_for = 0.0;
            t.want
        } else if t.want * 2 <= t.resident {
            t.low_for += dt;
            if t.low_for < DROP_AFTER {
                continue;
            }
            t.want
        } else {
            t.low_for = 0.0;
            continue;
        };
        t.loading = true;
        t.low_for = 0.0;
        let key = t.info.key;
        tasks.push((*id, target, crate::tex_compress::pool().spawn(async move { crate::tex_compress::load_tail(key, target) })));
    }
    COUNT.store(tex.len(), Ordering::Relaxed);
    RESIDENT.store(resident, Ordering::Relaxed);
    FULL.store(full, Ordering::Relaxed);
}

/// Прочитанные уровни — в картинки (в пределах бюджета выгрузки кадра), материалы — отметить.
fn apply(
    mut images: ResMut<Assets<Image>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut s: ResMut<Streamer>,
    loading: Option<Res<crate::loading::Loading>>,
) {
    let room = if loading.is_none_or(|l| l.active()) { u64::MAX } else { PER_FRAME };
    let mut sent = 0;
    let Streamer { tex, users, tasks, ready, touched, .. } = &mut *s;
    tasks.retain_mut(|(id, side, task)| {
        if !task.is_finished() {
            return true;
        }
        match bevy::tasks::block_on(task) {
            Some(tail) => ready.push_back((*id, *side, tail)),
            None => {
                if let Some(t) = tex.get_mut(id) {
                    t.loading = false;
                    t.failed = true;
                    warn!("текстура модели: нет файла в кэше, крупные уровни не подгружаются");
                }
            }
        }
        false
    });
    while let Some((_, _, tail)) = ready.front() {
        let bytes = tail.cached.data.len() as u64;
        if !fits(sent, bytes, room) || !crate::gpu_upload::try_spend(bytes) {
            break;
        }
        sent += bytes;
        let Some((id, side, tail)) = ready.pop_front() else { break };
        let Some(t) = tex.get_mut(&id) else { continue };
        t.loading = false;
        let Some(mut img) = images.get_mut(id) else { continue };
        let c = tail.cached;
        // Сэмплер, назначение (только видеокарта) и прочее остаются прежними.
        img.texture_descriptor.size = c.size;
        img.texture_descriptor.mip_level_count = c.levels;
        img.texture_descriptor.format = c.format;
        img.data = Some(c.data);
        t.resident = side.min(c.size.width.max(c.size.height));
        // Материал держит прежнюю текстуру, пока его не пересоберут. `get_mut` сам по себе
        // ничего не отмечает (только запись через него), поэтому `into_inner`.
        for m in users.get(&id).into_iter().flatten() {
            materials.get_mut(*m).map(|m| m.into_inner());
            touched.insert(*m);
        }
    }
    let waiting = tex.values().filter(|t| !t.failed && (t.loading || t.want > t.resident)).count();
    PENDING.store(waiting, Ordering::Relaxed);
}

/// Можно ли отдать ещё `bytes`, если за кадр их не больше `room` и `sent` уже ушло. Первая текстура уходит всегда.
fn fits(sent: u64, bytes: u64, room: u64) -> bool {
    sent == 0 || sent.saturating_add(bytes) <= room
}

#[cfg(test)]
mod tests {
    use super::*;

    /// В игре за кадр уходит две полные текстуры, под экраном загрузки — сколько есть; крупнее бюджета — одна.
    #[test]
    fn textures_stream_in_portions() {
        let full = (2048u64 * 2048 * 4).div_ceil(3);
        let in_frame = |bytes: u64, room: u64| (0..50).scan(0, |sent, _| fits(*sent, bytes, room).then(|| *sent += bytes)).count();
        assert_eq!(in_frame(full, PER_FRAME), 2);
        assert_eq!(in_frame(PER_FRAME * 2, PER_FRAME), 1);
        assert_eq!(in_frame(full, u64::MAX), 50);
    }

    /// Нужный уровень: вплотную — полный; дальше — по радиусу на экране ×8; вдали — не меньше
    /// [`MIN_SIDE`]; предел по настройке соблюдается.
    #[test]
    fn need_follows_screen_size() {
        let focal = 1080.0 * 0.5 / (70f32.to_radians() * 0.5).tan(); // ≈ 771 px
        assert_eq!(need_side(0.5, 0.4, focal, 2048), 2048, "камера внутри модели");
        // Кувшин радиусом 0,25 м в 5 м: 0,25 / 4,75 × 771 ≈ 41 px, ×8 = 325 → 512.
        assert_eq!(need_side(0.25, 5.0, focal, 2048), 512);
        // Предмет радиусом 0,5 м в 2,5 м: ≈ 193 px, ×8 = 1542 → 2048.
        assert_eq!(need_side(0.5, 2.5, focal, 2048), 2048);
        // Человек (радиус ~1 м) в 12 м: ≈ 70 px, ×8 = 561 → 1024.
        assert_eq!(need_side(1.0, 12.0, focal, 2048), 1024);
        // Далеко — не ниже 512; предел по настройке.
        assert_eq!(need_side(0.2, 80.0, focal, 2048), 512);
        assert_eq!(need_side(0.5, 1.0, focal, 1024), 1024);
    }

    #[test]
    fn bytes_of_partial_chain() {
        let k = crate::tex_compress::key(&[b"x"], "t");
        let i = StreamInfo { key: k, width: 2048, height: 2048, max_side: 2048 };
        let full = i.bytes(2048);
        // 2048² BC7 = 4 МБ, вся цепочка — ~5,33 МБ.
        assert_eq!(full, (0..12).map(|l| crate::tex_compress::bc7_level_bytes((2048u32 >> l).max(1), (2048u32 >> l).max(1)) as u64).sum::<u64>());
        assert_eq!(i.bytes(512), full - 4 * 1024 * 1024 - 1024 * 1024);
        // Неквадратная: 2048×1024, уровень «512» по большой стороне — 512×256.
        let r = StreamInfo { key: k, width: 2048, height: 1024, max_side: 2048 };
        assert_eq!(r.bytes(512), (0..10).map(|l| crate::tex_compress::bc7_level_bytes((512u32 >> l).max(1), (256u32 >> l).max(1)) as u64).sum::<u64>());
    }
}

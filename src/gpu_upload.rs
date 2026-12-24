//! Порционная выгрузка в видеокарту: меши и картинки уходят туда не все в одном кадре, а по
//! [`BYTES_PER_FRAME`] за кадр.
//!
//! Уровень строится сразу целиком: тысячи мешей (стены, утварь, земля — больше гигабайта
//! вершин) появляются в одном кадре, следом сотни текстур из кэша, и Bevy отправлял всё это в
//! видеокарту тоже в одном кадре. Каждая выгрузка идёт через промежуточный буфер в общей
//! памяти, который освобождается, только когда видеокарта закончит этот кадр, — и к
//! гигабайтам в видеопамяти добавлялись ещё гигабайты в общей памяти разом. На 8 ГБ
//! видеопамяти игра падала уже на первом кадре.
//!
//! Здесь новые крупные меши и картинки, которым не хватило бюджета кадра, прячутся от видеокарты
//! (без `RENDER_WORLD` их не извлекают в мир отрисовки), а потом отпускаются по очереди в пределах
//! бюджета. Данные всё это время лежат в основном мире, как и раньше до выгрузки. Экран загрузки
//! ждёт, пока очередь не опустеет (см. `textures::mips_pending`).
//!
//! Кому бюджета хватило, того не задерживаем: спрятанный меш попадает на экран только через два
//! кадра, а то, чему он на смену (участок дальних гор, копия детали), к этому времени уже убрано, —
//! на его месте мигала дыра.

use bevy::asset::{AssetEvent, AssetEventSystems, RenderAssetUsages};
use bevy::prelude::*;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

/// Сколько байт мешей и текстур отдаём видеокарте за кадр (всего, на всех).
pub const BYTES_PER_FRAME: u64 = 128 << 20;

/// Меньше этого уходит сразу: мелочи много (вспышки, полоски интерфейса), а весит она мало.
const SMALL_MESH: u64 = 64 << 10;
const SMALL_IMAGE: u64 = 1 << 20;

static PENDING: AtomicUsize = AtomicUsize::new(0);
/// Сколько байт уже отдано в этом кадре.
static SPENT: AtomicU64 = AtomicU64::new(0);
/// Отдана ли в этом кадре картинка или меш крупнее всего бюджета кадра.
static BIG: AtomicBool = AtomicBool::new(false);

/// Сколько мешей и картинок ещё ждут своей очереди в видеокарту.
pub fn uploads_pending() -> usize {
    PENDING.load(Ordering::Relaxed)
}

/// Можно ли отдать в видеокарту ещё `bytes` в этом кадре. Первое в кадре — всегда можно;
/// дальше — пока хватает бюджета. Крупнее всего бюджета (массивы фотоматериалов 2048 —
/// по 245 МБ) — одна такая в кадр сверх бюджета: «первой в кадре» её всегда опережала бы
/// мелочь других очередей (уровни текстур моделей подгружаются каждый кадр), и массив
/// не уходил в видеокарту никогда — стены и земля оставались без материала.
pub fn try_spend(bytes: u64) -> bool {
    let big = bytes > BYTES_PER_FRAME;
    if big {
        if BIG.swap(true, Ordering::Relaxed) {
            return false;
        }
    } else if !fits(SPENT.load(Ordering::Relaxed), bytes) {
        return false;
    }
    SPENT.fetch_add(bytes.max(1), Ordering::Relaxed);
    true
}

/// Очереди этого модуля отпускаются первыми в кадре (раньше подгрузки уровней текстур).
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct UploadPacing;

fn fits(spent: u64, bytes: u64) -> bool {
    spent == 0 || spent + bytes <= BYTES_PER_FRAME
}

pub struct GpuUploadPlugin;

impl Plugin for GpuUploadPlugin {
    fn build(&self, app: &mut App) {
        // После рассылки событий ассетов и до извлечения в мир отрисовки: то, что добавлено в
        // этом кадре, прячем раньше, чем его увидит извлечение.
        app.init_resource::<UploadQueue>()
            .add_systems(First, || {
                SPENT.store(0, Ordering::Relaxed);
                BIG.store(false, Ordering::Relaxed);
            })
            .add_systems(PostUpdate, (pace_meshes, pace_images).chain().in_set(UploadPacing).after(AssetEventSystems));
    }
}

/// Отложенные меши и картинки: (ассет, его настоящее `asset_usage`, байт).
#[derive(Resource, Default)]
struct UploadQueue {
    meshes: VecDeque<(AssetId<Mesh>, RenderAssetUsages, u64)>,
    images: VecDeque<(AssetId<Image>, RenderAssetUsages, u64)>,
}

/// Сколько байт уйдёт в видеокарту: вершины, индексы и цели формы.
pub fn mesh_upload_bytes(m: &Mesh) -> Option<u64> {
    let verts = m.try_attributes().ok()?.next().map(|(_, v)| v.len())? as u64;
    let stride: u64 = m.try_attributes().ok()?.map(|(a, _)| a.format.size()).sum();
    let idx = match m.try_indices_option().ok()? {
        Some(bevy::mesh::Indices::U16(i)) => i.len() as u64 * 2,
        Some(bevy::mesh::Indices::U32(i)) => i.len() as u64 * 4,
        None => 0,
    };
    let morph = m.get_morph_targets().map_or(0, |t| std::mem::size_of_val(t) as u64);
    Some(verts * stride + idx + morph)
}

/// Отпускает первых в очереди, пока хватает бюджета кадра; возвращает отпущенных.
fn release<A: Asset>(queue: &mut VecDeque<(AssetId<A>, RenderAssetUsages, u64)>, spend: &mut dyn FnMut(u64) -> bool) -> Vec<(AssetId<A>, RenderAssetUsages)> {
    let mut out = Vec::new();
    while let Some(&(id, usage, bytes)) = queue.front() {
        if !spend(bytes) {
            break;
        }
        queue.pop_front();
        out.push((id, usage));
    }
    out
}

fn pace_meshes(mut events: MessageReader<AssetEvent<Mesh>>, mut meshes: ResMut<Assets<Mesh>>, mut queue: ResMut<UploadQueue>) {
    // Сначала отпускаем отложенные в прошлых кадрах: событие «изменён» уйдёт в следующем
    // кадре, и тогда меш извлекут.
    for (id, usage) in release(&mut queue.meshes, &mut try_spend) {
        if let Some(mut m) = meshes.get_mut(id) {
            m.asset_usage = usage;
        }
    }
    for ev in events.read() {
        let AssetEvent::Added { id } = ev else { continue };
        let Some(m) = meshes.get(*id) else { continue };
        if !m.asset_usage.contains(RenderAssetUsages::RENDER_WORLD) {
            continue;
        }
        let Some(bytes) = mesh_upload_bytes(m) else { continue };
        if bytes < SMALL_MESH || (queue.meshes.is_empty() && try_spend(bytes)) {
            continue;
        }
        let usage = m.asset_usage;
        // Без отметки об изменении: событие «добавлен» уже разослано, извлечение в этом кадре
        // проверит `asset_usage` и пропустит меш.
        if let Some(m) = meshes.get_mut_untracked(*id) {
            m.asset_usage = RenderAssetUsages::MAIN_WORLD;
            queue.meshes.push_back((*id, usage, bytes));
        }
    }
}

/// Картинки так же: готовые текстуры из кэша, массивы фотоматериалов, атласы растительности.
fn pace_images(mut events: MessageReader<AssetEvent<Image>>, mut images: ResMut<Assets<Image>>, mut queue: ResMut<UploadQueue>) {
    for (id, usage) in release(&mut queue.images, &mut try_spend) {
        if let Some(mut img) = images.get_mut(id) {
            img.asset_usage = usage;
        }
    }
    for ev in events.read() {
        let AssetEvent::Added { id } = ev else { continue };
        let Some(img) = images.get(*id) else { continue };
        if !img.asset_usage.contains(RenderAssetUsages::RENDER_WORLD) {
            continue;
        }
        let bytes = img.data.as_ref().map_or(0, |d| d.len() as u64);
        if bytes < SMALL_IMAGE || (queue.images.is_empty() && try_spend(bytes)) {
            continue;
        }
        let usage = img.asset_usage;
        if let Some(img) = images.get_mut_untracked(*id) {
            img.asset_usage = RenderAssetUsages::MAIN_WORLD;
            queue.images.push_back((*id, usage, bytes));
        }
    }
    PENDING.store(queue.meshes.len() + queue.images.len(), Ordering::Relaxed);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn q(sizes: &[u64]) -> VecDeque<(AssetId<Mesh>, RenderAssetUsages, u64)> {
        sizes.iter().map(|&b| (AssetId::<Mesh>::default(), RenderAssetUsages::RENDER_WORLD, b)).collect()
    }

    /// Бюджет кадра: первое — всегда (даже больше бюджета), дальше — пока хватает, порядок
    /// очереди сохраняется.
    /// Бюджет одного кадра (свой счётчик, не общий на процесс) — те же правила, что у `try_spend`.
    fn frame() -> impl FnMut(u64) -> bool {
        let (mut spent, mut big) = (0u64, false);
        move |bytes| {
            if bytes > BYTES_PER_FRAME {
                if big {
                    return false;
                }
                big = true;
            } else if !fits(spent, bytes) {
                return false;
            }
            spent += bytes.max(1);
            true
        }
    }

    /// Массив крупнее бюджета уходит, даже если в кадре уже ушла мелочь другой очереди
    /// (раньше он ждал «первого места в кадре» вечно), но только один такой за кадр.
    #[test]
    fn oversized_item_is_not_starved_by_small_uploads() {
        let mut budget = frame();
        assert!(budget(5 << 20), "уровни текстуры модели");
        assert!(budget(BYTES_PER_FRAME * 2), "массив фотоматериалов");
        assert!(!budget(BYTES_PER_FRAME * 2), "второй крупный — в следующем кадре");
        assert!(!budget(10), "бюджет кадра исчерпан");
    }

    #[test]
    fn budget_lets_through_at_least_one_and_stops_before_overflow() {
        let mut queue = q(&[BYTES_PER_FRAME * 3, 10, 10]);
        assert_eq!(release(&mut queue, &mut frame()).len(), 1, "первое уходит, даже если больше бюджета");
        assert_eq!(queue.len(), 2);
        assert_eq!(release(&mut queue, &mut frame()).len(), 2);
        assert!(queue.is_empty());
        let part = BYTES_PER_FRAME * 2 / 5;
        let mut queue = q(&[part, part, part, part]);
        assert_eq!(release(&mut queue, &mut frame()).len(), 2);
        assert_eq!(queue.len(), 2);
    }

    /// Меш и картинка, которым хватило бюджета, уходят в видеокарту в кадре добавления; которым не
    /// хватило — прячутся и отпускаются в следующем.
    #[test]
    fn assets_wait_only_when_budget_is_spent() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, bevy::asset::AssetPlugin::default()));
        app.init_asset::<Mesh>().init_asset::<Image>();
        app.add_plugins(GpuUploadPlugin);
        #[derive(Resource, Default)]
        struct Greedy(bool);
        app.init_resource::<Greedy>().add_systems(Update, |greedy: Res<Greedy>| {
            if greedy.0 {
                assert!(try_spend(BYTES_PER_FRAME));
            }
        });
        // Ручки держим: без них ассет удаляется.
        let add = |app: &mut App| {
            let big = Sphere::new(1.0).mesh().uv(256, 256);
            assert!(mesh_upload_bytes(&big).unwrap() > SMALL_MESH);
            let mesh = app.world_mut().resource_mut::<Assets<Mesh>>().add(big);
            let pic = Image::new_fill(
                bevy::render::render_resource::Extent3d { width: 1024, height: 1024, depth_or_array_layers: 1 },
                bevy::render::render_resource::TextureDimension::D2,
                &[128, 128, 128, 255],
                bevy::render::render_resource::TextureFormat::Rgba8UnormSrgb,
                RenderAssetUsages::RENDER_WORLD,
            );
            (mesh, app.world_mut().resource_mut::<Assets<Image>>().add(pic))
        };
        let usage = |app: &App, (mesh, image): &(Handle<Mesh>, Handle<Image>)| {
            let world = app.world();
            (world.resource::<Assets<Mesh>>().get(mesh).unwrap().asset_usage, world.resource::<Assets<Image>>().get(image).unwrap().asset_usage)
        };
        let ready = (RenderAssetUsages::default(), RenderAssetUsages::RENDER_WORLD);
        // Бюджет свободен: извлечение этого же кадра их увидит.
        let first = add(&mut app);
        app.update();
        assert_eq!(usage(&app, &first), ready);
        assert_eq!(uploads_pending(), 0);
        // Бюджет потрачен: спрятаны.
        app.world_mut().resource_mut::<Greedy>().0 = true;
        let second = add(&mut app);
        app.update();
        assert_eq!(usage(&app, &second), (RenderAssetUsages::MAIN_WORLD, RenderAssetUsages::MAIN_WORLD));
        assert_eq!(uploads_pending(), 2);
        // Следующий кадр: отпущены с отметкой «изменён» и уйдут в видеокарту.
        app.world_mut().resource_mut::<Greedy>().0 = false;
        app.update();
        assert_eq!(usage(&app, &second), ready);
        assert_eq!(uploads_pending(), 0);
    }
}

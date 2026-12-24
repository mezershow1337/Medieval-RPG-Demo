//! Сжатие текстур для видеокарты (BC7) и кэш сжатых текстур на диске.
//!
//! Текстуры игры — 2048×2048. Несжатая картинка 2048² с мип-уровнями занимает в видеопамяти
//! 22 МБ, а их у людей, одежды, предметов, растений и фотоматериалов сотни: на видеокарте с
//! 4 ГБ они не помещаются, и FPS падает из-за подкачки. BC7 хранит каждый блок 4×4 пикселя в
//! 16 байтах — вчетверо меньше RGBA8, и видеокарта читает его прямо так (меньше трафика памяти —
//! быстрее выборка). Картинка 2048 в BC7 занимает столько же, сколько прежняя 1024 без сжатия,
//! а деталей в ней вчетверо больше. Погрешность BC7 на текстурах игры — 42–56 дБ PSNR (кожа,
//! ткань, камень, нормали), на глаз её не видно; прежний предел 1024 давал 34–41 дБ.
//!
//! Сжимаем при загрузке кодировщиком Intel ISPC (`intel_tex_2`: SSE4/AVX2, десятки мегапикселей
//! в секунду на поток) в своём пуле потоков с пониженным приоритетом — кадрам игры он не мешает.
//! Результат кладём в кэш на диске (см. [`cache_dir`]): со второго запуска готовая сжатая
//! текстура читается с диска, без мип-уровней и сжатия. Кэш сам удаляет старое сверх 10 ГБ
//! (все текстуры игры в 2048 — около 6,5 ГБ). Уровни лежат в файле подряд, от крупного к
//! мелкому, поэтому младшие уровни читаются отдельно ([`load_tail`]) — так подгружает текстуры
//! моделей `tex_stream`.
//!
//! Видеокарта без BC (редкие старые, OpenGL без расширений) получает текстуры без сжатия,
//! как раньше, с прежними пределами размера (см. [`crate::textures::texture_cap`]).
//! `MRPG_BC7=0` — выключить сжатие, `MRPG_TEX_CACHE=off` — без кэша (или свой путь к папке).

use bevy::image::{CompressedImageFormatSupport, CompressedImageFormats};
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::tasks::{TaskPool, TaskPoolBuilder};
use intel_tex_2::{RgbaSurface, bc7};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};

/// Версия сжатия и мип-уровней: сменилась — старый кэш не подходит (у ключа другой «соль»).
const PIPELINE_VERSION: u32 = 1;
/// Предел кэша на диске; сверх него удаляются давно не нужные файлы до [`CACHE_KEEP`].
/// Все текстуры игры в 2048 с мип-уровнями — около 6,5 ГБ на одно качество сжатия: при
/// меньшем пределе кэш вытеснял бы сам себя и при каждом запуске часть текстур сжималась заново.
const CACHE_LIMIT: u64 = 10 << 30;
const CACHE_KEEP: u64 = 8 << 30;

static SUPPORT: AtomicU8 = AtomicU8::new(0);

/// Запомнить, умеет ли видеокарта BC-сжатие (`CompressedImageFormatSupport` появляется в
/// основном мире, когда устройство отрисовки готово; пока его нет — ничего не решаем).
pub fn detect(world: &World) {
    detect_from(world.get_resource::<CompressedImageFormatSupport>());
}

pub fn detect_from(support: Option<&CompressedImageFormatSupport>) {
    if SUPPORT.load(Ordering::Relaxed) != 0 {
        return;
    }
    let Some(support) = support else { return };
    let bc = support.0.contains(CompressedImageFormats::BC);
    let off = std::env::var("MRPG_BC7").is_ok_and(|v| v == "0" || v.eq_ignore_ascii_case("off"));
    let on = bc && !off;
    SUPPORT.store(if on { 1 } else { 2 }, Ordering::Relaxed);
    match (bc, off) {
        (true, false) => info!("Текстуры: сжатие BC7 включено, кэш: {}", cache_dir().map_or("выключен".into(), |d| d.display().to_string())),
        (true, true) => info!("Текстуры: сжатие BC7 выключено (MRPG_BC7=0)"),
        (false, _) => info!("Текстуры: видеокарта не поддерживает BC-сжатие — текстуры без сжатия"),
    }
    if on {
        std::thread::spawn(trim_cache);
    }
}

/// Сжимать ли текстуры (видеокарта умеет BC и сжатие не выключено).
pub fn enabled() -> bool {
    SUPPORT.load(Ordering::Relaxed) == 1
}

/// Насколько тщательно сжимать.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Quality {
    /// Быстро (низкие и средние текстуры): цвет 47–55 дБ, нормали ~42 дБ.
    Fast,
    /// Тщательнее (высокие): нормали и шероховатость на 4–5 дБ точнее, сжатие вдесятеро дольше —
    /// один раз, дальше из кэша.
    Fine,
}

/// Качество сжатия по настройке «Текстуры» (читается при запуске).
pub fn quality() -> Quality {
    if crate::settings::startup().textures >= 2 { Quality::Fine } else { Quality::Fast }
}

/// Пул потоков сжатия: по потоку на ядро, приоритет ниже обычного — в игре он берёт только
/// свободное время процессора, а при загрузке (процессор почти простаивает) работает в полную силу.
pub fn pool() -> &'static TaskPool {
    static POOL: std::sync::OnceLock<TaskPool> = std::sync::OnceLock::new();
    POOL.get_or_init(|| {
        TaskPoolBuilder::new()
            .num_threads(bevy::tasks::available_parallelism().max(1))
            .thread_name("Сжатие текстур".into())
            .on_thread_spawn(lower_thread_priority)
            .build()
    })
}

/// Поток, который вызвал, — фоновый: берёт только время процессора, свободное от потоков кадра.
pub fn lower_thread_priority() {
    #[cfg(windows)]
    // SAFETY: псевдо-дескриптор текущего потока, вызов только меняет его приоритет.
    unsafe {
        use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL};
        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
    }
    #[cfg(target_os = "linux")]
    // SAFETY: меняет «nice» только текущего потока (tid), ошибки не важны.
    unsafe {
        libc::setpriority(libc::PRIO_PROCESS, libc::gettid() as libc::id_t, 10);
    }
}

// ---------------------------------------------------------------------------------------------
// Сжатие

/// Байт на мип-уровень в BC7 (блоки 4×4 по 16 байт, мелкие уровни — один блок).
pub fn bc7_level_bytes(w: u32, h: u32) -> usize {
    (w.div_ceil(4) * h.div_ceil(4) * 16) as usize
}

/// Байт на мип-уровень для форматов, которые встречаются у текстур игры.
pub fn level_bytes(format: TextureFormat, w: u32, h: u32) -> usize {
    if is_bc7(format) { bc7_level_bytes(w, h) } else { (w * h * 4) as usize }
}

pub fn is_bc7(format: TextureFormat) -> bool {
    matches!(format, TextureFormat::Bc7RgbaUnorm | TextureFormat::Bc7RgbaUnormSrgb)
}

/// Сжимает RGBA8-картинку с готовыми мип-уровнями (2D или массив слоёв) в BC7 на месте.
/// `false` — формат или размер не подходят (картинка остаётся как была).
pub fn compress(img: &mut Image, q: Quality) -> bool {
    let srgb = match img.texture_descriptor.format {
        TextureFormat::Rgba8UnormSrgb => true,
        TextureFormat::Rgba8Unorm => false,
        _ => return false,
    };
    let size = img.texture_descriptor.size;
    let (w, h, layers) = (size.width, size.height, size.depth_or_array_layers as usize);
    // Основной уровень сжатой текстуры видеокарта принимает только кратным блоку 4×4.
    if w == 0 || h == 0 || w % 4 != 0 || h % 4 != 0 {
        return false;
    }
    let levels = img.texture_descriptor.mip_level_count.max(1);
    let Some(data) = img.data.as_ref() else { return false };
    let dims: Vec<(u32, u32)> = (0..levels).map(|l| ((w >> l).max(1), (h >> l).max(1))).collect();
    let per_layer: usize = dims.iter().map(|&(x, y)| (x * y * 4) as usize).sum();
    if data.len() != per_layer * layers {
        return false;
    }
    // Прозрачность есть (листва, рельеф в альфе фотослоёв) — режимы BC7 с альфой, иначе альфа = 255.
    let alpha = data.chunks_exact(4).any(|p| p[3] != 255);
    let settings = match (alpha, q) {
        (false, Quality::Fast) => bc7::opaque_ultra_fast_settings(),
        (false, Quality::Fine) => bc7::opaque_very_fast_settings(),
        (true, Quality::Fast) => bc7::alpha_ultra_fast_settings(),
        (true, Quality::Fine) => bc7::alpha_very_fast_settings(),
    };
    let out_per_layer: usize = dims.iter().map(|&(x, y)| bc7_level_bytes(x, y)).sum();
    let mut out = vec![0u8; out_per_layer * layers];
    let (mut src_at, mut dst_at) = (0, 0);
    for _ in 0..layers {
        for &(lw, lh) in &dims {
            let n = (lw * lh * 4) as usize;
            let dn = bc7_level_bytes(lw, lh);
            encode_level(&data[src_at..src_at + n], lw, lh, &settings, &mut out[dst_at..dst_at + dn]);
            src_at += n;
            dst_at += dn;
        }
    }
    img.data = Some(out);
    img.texture_descriptor.format = if srgb { TextureFormat::Bc7RgbaUnormSrgb } else { TextureFormat::Bc7RgbaUnorm };
    true
}

/// Один мип-уровень. Уровни мельче блока (2×2, 1×1) и не кратные 4 дополняем повтором края.
fn encode_level(src: &[u8], w: u32, h: u32, settings: &bc7::EncodeSettings, dst: &mut [u8]) {
    if w % 4 == 0 && h % 4 == 0 {
        bc7::compress_blocks_into(settings, &RgbaSurface { data: src, width: w, height: h, stride: w * 4 }, dst);
        return;
    }
    let (pw, ph) = (w.div_ceil(4) * 4, h.div_ceil(4) * 4);
    let mut pad = vec![0u8; (pw * ph * 4) as usize];
    for y in 0..ph {
        for x in 0..pw {
            let s = ((y.min(h - 1) * w + x.min(w - 1)) * 4) as usize;
            let d = ((y * pw + x) * 4) as usize;
            pad[d..d + 4].copy_from_slice(&src[s..s + 4]);
        }
    }
    bc7::compress_blocks_into(settings, &RgbaSurface { data: &pad, width: pw, height: ph, stride: pw * 4 }, dst);
}

// ---------------------------------------------------------------------------------------------
// Кэш на диске

/// Ключ кэша: хеш исходных данных (байты файла или пиксели картинки) и всего, что влияет на
/// результат (вид текстуры, качество сжатия, версия).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Key(u128);

pub fn key(parts: &[&[u8]], salt: &str) -> Key {
    let mut h = twox_hash::XxHash3_128::new();
    for p in parts {
        h.write(&(p.len() as u64).to_le_bytes());
        h.write(p);
    }
    h.write(salt.as_bytes());
    h.write(&PIPELINE_VERSION.to_le_bytes());
    Key(h.finish_128())
}

/// Папка кэша: `%LOCALAPPDATA%\MedievalRPG\texcache` в Windows, `~/.cache/medieval_rpg/texcache`
/// в Linux. `MRPG_TEX_CACHE=off` — без кэша, `MRPG_TEX_CACHE=путь` — своя папка.
pub fn cache_dir() -> Option<PathBuf> {
    static DIR: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    DIR.get_or_init(|| {
        match std::env::var("MRPG_TEX_CACHE") {
            Ok(v) if v == "0" || v.eq_ignore_ascii_case("off") => return None,
            Ok(v) if !v.trim().is_empty() => return Some(PathBuf::from(v.trim())),
            _ => {}
        }
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            return Some(Path::new(&local).join("MedievalRPG").join("texcache"));
        }
        let base = std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| Path::new(&h).join(".cache")))?;
        Some(base.join("medieval_rpg").join("texcache"))
    })
    .clone()
}

const MAGIC: &[u8; 8] = b"MRPGBC7\x01";
const HEADER: usize = 32;

/// Сжатая текстура из кэша.
pub struct Cached {
    pub format: TextureFormat,
    pub size: Extent3d,
    pub levels: u32,
    pub data: Vec<u8>,
}

impl Cached {
    /// Подставить данные в уже загруженную картинку (сэмплер и прочее остаются её).
    pub fn apply(self, img: &mut Image) {
        img.texture_descriptor.format = self.format;
        img.texture_descriptor.size = self.size;
        img.texture_descriptor.mip_level_count = self.levels;
        img.texture_descriptor.dimension = TextureDimension::D2;
        img.data = Some(self.data);
    }

    pub fn into_image(self) -> Image {
        let mut img = Image::new_uninit(self.size, TextureDimension::D2, self.format, bevy::asset::RenderAssetUsages::RENDER_WORLD);
        img.texture_descriptor.mip_level_count = self.levels;
        img.data = Some(self.data);
        img
    }
}

fn entry(k: Key) -> Option<PathBuf> {
    Some(cache_dir()?.join(format!("{:032x}.bc7", k.0)))
}

/// Готовая сжатая текстура из кэша (и отметка, что она нужна: старые удаляются первыми).
pub fn load(k: Key) -> Option<Cached> {
    let path = entry(k)?;
    let bytes = std::fs::read(&path).ok()?;
    let c = parse(&bytes)?;
    touch(&path);
    Some(c)
}

fn touch(path: &Path) {
    if let Ok(f) = std::fs::File::options().write(true).open(path) {
        let _ = f.set_modified(std::time::SystemTime::now());
    }
}

/// Заголовок файла кэша: формат, ширина, высота, слои, мип-уровни.
fn parse_header(bytes: &[u8]) -> Option<(TextureFormat, u32, u32, u32, u32)> {
    if bytes.len() < HEADER || &bytes[..8] != MAGIC {
        return None;
    }
    let u = |i: usize| u32::from_le_bytes(bytes[8 + i * 4..12 + i * 4].try_into().unwrap());
    let format = match u(0) {
        0 => TextureFormat::Bc7RgbaUnormSrgb,
        1 => TextureFormat::Bc7RgbaUnorm,
        _ => return None,
    };
    let (w, h, layers, levels) = (u(1), u(2), u(3), u(4));
    if w == 0 || h == 0 || layers == 0 || levels == 0 || levels > 16 {
        return None;
    }
    Some((format, w, h, layers, levels))
}

fn chain_bytes(w: u32, h: u32, levels: std::ops::Range<u32>) -> usize {
    levels.map(|l| bc7_level_bytes((w >> l).max(1), (h >> l).max(1))).sum()
}

fn parse(bytes: &[u8]) -> Option<Cached> {
    let (format, w, h, layers, levels) = parse_header(bytes)?;
    if bytes.len() != HEADER + chain_bytes(w, h, 0..levels) * layers as usize {
        return None;
    }
    Some(Cached { format, size: Extent3d { width: w, height: h, depth_or_array_layers: layers }, levels, data: bytes[HEADER..].to_vec() })
}

/// Младшие уровни текстуры из кэша и полный размер, который лежит в файле.
pub struct Tail {
    /// Уровни, начиная с первого, у которого большая сторона не больше запрошенной.
    pub cached: Cached,
    pub full_width: u32,
    pub full_height: u32,
    pub full_levels: u32,
}

/// Из кэша — только уровни, у которых большая сторона не больше `max_side` (0 — все): с диска
/// читается лишь эта часть файла. Только для текстур в один слой (модели).
pub fn load_tail(k: Key, max_side: u32) -> Option<Tail> {
    let path = entry(k)?;
    let t = load_tail_from(&path, max_side)?;
    touch(&path);
    Some(t)
}

fn load_tail_from(path: &Path, max_side: u32) -> Option<Tail> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path).ok()?;
    let mut head = [0u8; HEADER];
    f.read_exact(&mut head).ok()?;
    let (format, w, h, layers, levels) = parse_header(&head)?;
    if layers != 1 || f.metadata().ok()?.len() != (HEADER + chain_bytes(w, h, 0..levels)) as u64 {
        return None;
    }
    let mut skip = 0;
    while max_side > 0 && skip + 1 < levels && (w >> skip).max(h >> skip) > max_side {
        skip += 1;
    }
    f.seek(SeekFrom::Start((HEADER + chain_bytes(w, h, 0..skip)) as u64)).ok()?;
    let mut data = vec![0u8; chain_bytes(w, h, skip..levels)];
    f.read_exact(&mut data).ok()?;
    let size = Extent3d { width: (w >> skip).max(1), height: (h >> skip).max(1), depth_or_array_layers: 1 };
    Some(Tail { cached: Cached { format, size, levels: levels - skip, data }, full_width: w, full_height: h, full_levels: levels })
}

/// Положить сжатую (BC7) текстуру в кэш. Пишем во временный файл и переименовываем — при
/// обрыве на диске не останется половины файла. `true` — файл на месте.
pub fn store(k: Key, img: &Image) -> bool {
    let Some(path) = entry(k) else { return false };
    let Some(data) = img.data.as_ref() else { return false };
    let fmt = match img.texture_descriptor.format {
        TextureFormat::Bc7RgbaUnormSrgb => 0u32,
        TextureFormat::Bc7RgbaUnorm => 1,
        _ => return false,
    };
    let size = img.texture_descriptor.size;
    let mut bytes = Vec::with_capacity(HEADER + data.len());
    bytes.extend_from_slice(MAGIC);
    for v in [fmt, size.width, size.height, size.depth_or_array_layers, img.texture_descriptor.mip_level_count, 0] {
        bytes.extend_from_slice(&v.to_le_bytes());
    }
    bytes.extend_from_slice(data);
    let Some(dir) = path.parent() else { return false };
    if std::fs::create_dir_all(dir).is_err() {
        return false;
    }
    // У каждого потока свой временный файл: одну текстуру могут сжимать два потока сразу.
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let tmp = path.with_extension(format!("tmp{}-{}", std::process::id(), SEQ.fetch_add(1, Ordering::Relaxed)));
    if std::fs::write(&tmp, &bytes).is_err() {
        let _ = std::fs::remove_file(&tmp);
        return false;
    }
    if std::fs::rename(&tmp, &path).is_err() {
        let _ = std::fs::remove_file(&tmp);
        return path.exists();
    }
    true
}

/// Кэш больше предела — удаляем самые давно нужные файлы.
fn trim_cache() {
    let Some(dir) = cache_dir() else { return };
    let Ok(rd) = std::fs::read_dir(&dir) else { return };
    let mut files: Vec<(std::time::SystemTime, u64, PathBuf)> = rd
        .flatten()
        .filter_map(|e| {
            let m = e.metadata().ok()?;
            let p = e.path();
            // Обрывки записи (игру закрыли посреди) — сразу в удаление.
            if p.extension().is_some_and(|x| x.to_string_lossy().starts_with("tmp")) {
                let _ = std::fs::remove_file(&p);
                return None;
            }
            m.is_file().then(|| (m.modified().unwrap_or(std::time::UNIX_EPOCH), m.len(), p))
        })
        .collect();
    let mut total: u64 = files.iter().map(|f| f.1).sum();
    if total <= CACHE_LIMIT {
        return;
    }
    files.sort_by_key(|f| f.0);
    for (_, len, p) in files {
        if total <= CACHE_KEEP {
            break;
        }
        if std::fs::remove_file(&p).is_ok() {
            total -= len;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::asset::RenderAssetUsages;

    fn rgba(w: u32, h: u32, layers: u32, f: impl Fn(u32, u32) -> [u8; 4]) -> Image {
        let mut data = Vec::new();
        for _ in 0..layers {
            for y in 0..h {
                for x in 0..w {
                    data.extend_from_slice(&f(x, y));
                }
            }
        }
        Image::new(Extent3d { width: w, height: h, depth_or_array_layers: layers }, TextureDimension::D2, data, TextureFormat::Rgba8UnormSrgb, RenderAssetUsages::default())
    }

    fn decode(blocks: &[u8], w: u32, h: u32) -> Vec<u8> {
        let mut out = vec![0u8; (w * h * 4) as usize];
        let bw = w.div_ceil(4);
        for (i, blk) in blocks.chunks_exact(16).enumerate() {
            let (bx, by) = (i as u32 % bw, i as u32 / bw);
            let mut px = [0u8; 64];
            bcdec_rs::bc7(blk, &mut px, 16);
            for y in 0..4 {
                for x in 0..4 {
                    let (gx, gy) = (bx * 4 + x, by * 4 + y);
                    if gx < w && gy < h {
                        let s = ((y * 4 + x) * 4) as usize;
                        let d = ((gy * w + gx) * 4) as usize;
                        out[d..d + 4].copy_from_slice(&px[s..s + 4]);
                    }
                }
            }
        }
        out
    }

    #[test]
    fn bc7_keeps_picture_and_mips_layout() {
        // Плавный градиент с мелкой рябью — как фактура ткани (рябь в несколько ступеней
        // яркости, как у настоящих текстур; не шахматный шум во весь диапазон).
        let mut img = rgba(64, 32, 2, |x, y| [(x * 4) as u8, (y * 8) as u8, (60 + (x * 7 + y * 13) % 5 * 2) as u8, 255]);
        crate::textures::generate_mips(&mut img, false);
        let src = img.data.clone().unwrap();
        assert!(compress(&mut img, Quality::Fast));
        assert_eq!(img.texture_descriptor.format, TextureFormat::Bc7RgbaUnormSrgb);
        let levels = img.texture_descriptor.mip_level_count;
        assert_eq!(levels, 7);
        let per_layer: usize = (0..levels).map(|l| bc7_level_bytes((64 >> l).max(1), (32 >> l).max(1))).sum();
        let data = img.data.as_ref().unwrap();
        assert_eq!(data.len(), per_layer * 2, "все уровни обоих слоёв");
        // Нулевой уровень второго слоя совпадает с исходником с точностью сжатия.
        let back = decode(&data[per_layer..per_layer + bc7_level_bytes(64, 32)], 64, 32);
        let orig = &src[src.len() / 2..src.len() / 2 + 64 * 32 * 4];
        let mse: f64 = back.iter().zip(orig).map(|(a, b)| (*a as f64 - *b as f64).powi(2)).sum::<f64>() / back.len() as f64;
        let psnr = 10.0 * (65025.0 / mse.max(1e-9)).log10();
        assert!(psnr > 38.0, "PSNR {psnr:.1} дБ");
    }

    #[test]
    fn alpha_survives_compression() {
        // Лист: непрозрачный круг на прозрачном фоне.
        let mut img = rgba(32, 32, 1, |x, y| {
            let d = (x as i32 - 16).pow(2) + (y as i32 - 16).pow(2);
            [40, 120, 30, if d < 100 { 255 } else { 0 }]
        });
        assert!(compress(&mut img, Quality::Fast));
        let back = decode(img.data.as_ref().unwrap(), 32, 32);
        assert!(back[(16 * 32 + 16) * 4 + 3] > 240, "центр листа непрозрачный");
        assert!(back[3] < 15, "угол прозрачный");
    }

    #[test]
    fn odd_sizes_are_left_alone() {
        let mut img = rgba(30, 30, 1, |_, _| [1, 2, 3, 255]);
        assert!(!compress(&mut img, Quality::Fast));
        assert_eq!(img.texture_descriptor.format, TextureFormat::Rgba8UnormSrgb);
    }

    #[test]
    fn cache_roundtrip_and_rejects_garbage() {
        let dir = std::env::temp_dir().join(format!("mrpg_texcache_test_{}", std::process::id()));
        let mut img = rgba(16, 16, 1, |x, y| [x as u8 * 16, y as u8 * 16, 0, 255]);
        crate::textures::generate_mips(&mut img, false);
        assert!(compress(&mut img, Quality::Fast));
        let k = key(&[b"abc"], "test");
        assert_ne!(k, key(&[b"abd"], "test"));
        assert_ne!(k, key(&[b"abc"], "other"));
        // Запись и чтение мимо общего кэша: через те же функции разбора.
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("x.bc7");
        let mut bytes = MAGIC.to_vec();
        for v in [0u32, 16, 16, 1, img.texture_descriptor.mip_level_count, 0] {
            bytes.extend_from_slice(&v.to_le_bytes());
        }
        bytes.extend_from_slice(img.data.as_ref().unwrap());
        std::fs::write(&path, &bytes).unwrap();
        let c = parse(&std::fs::read(&path).unwrap()).expect("читается");
        assert_eq!(c.levels, 5);
        assert_eq!(c.data, *img.data.as_ref().unwrap());
        assert!(parse(&bytes[..bytes.len() - 1]).is_none(), "обрезанный файл не принимается");
        // Младшие уровни: с 4×4 (третий уровень из пяти) — ровно хвост цепочки.
        let t = load_tail_from(&path, 4).expect("хвост читается");
        assert_eq!((t.full_width, t.full_height, t.full_levels), (16, 16, 5));
        assert_eq!((t.cached.size.width, t.cached.size.height, t.cached.levels), (4, 4, 3));
        let skip = bc7_level_bytes(16, 16) + bc7_level_bytes(8, 8);
        assert_eq!(t.cached.data, img.data.as_ref().unwrap()[skip..]);
        // Без предела — вся цепочка; предел меньше самого мелкого уровня — последний уровень.
        assert_eq!(load_tail_from(&path, 0).unwrap().cached.data, *img.data.as_ref().unwrap());
        assert_eq!(load_tail_from(&path, 0).unwrap().cached.levels, 5);
        let last = load_tail_from(&path, 0).map(|_| load_tail_from(&path, 1).unwrap().cached).unwrap();
        assert_eq!((last.size.width, last.levels), (1, 1));
        std::fs::write(&path, &bytes[..bytes.len() - 1]).unwrap();
        assert!(load_tail_from(&path, 4).is_none(), "обрезанный файл не принимается");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

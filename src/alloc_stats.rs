//! Куча игры: память выдаёт mimalloc, а не система. За кадр игра просит и отдаёт память десятки
//! тысяч раз из всех потоков сразу; у mimalloc у каждого потока свой запас, и потоки друг друга не
//! ждут.
//!
//! И учёт кучи: сколько байт сейчас выделено и какими кусками. Нужен, чтобы по отчёту
//! (`vram_report.rs`) отличить, чья это оперативная память: если частная память процесса
//! намного больше живой кучи, её держит не игра, а драйвер видеокарты или система.
//!
//! Включается вместе с отчётом о видеопамяти ([`enable`] в начале `main`); выключенный стоит
//! одну проверку флага на выделение. Счётчики разнесены по потокам (по адресу стека), чтобы
//! потоки не толкались на одной строке кэша.

use mimalloc::MiMalloc;
use std::alloc::{GlobalAlloc, Layout};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};

pub struct CountingAlloc;

const HEAP: MiMalloc = MiMalloc;

#[global_allocator]
static GLOBAL: CountingAlloc = CountingAlloc;

static ENABLED: AtomicBool = AtomicBool::new(false);

/// Классы размеров: <64 Б, <256 Б, <1 КБ, … , <64 МБ, ≥64 МБ.
pub const CLASSES: usize = 12;
const SHARDS: usize = 32;

#[repr(align(64))]
struct Shard {
    bytes: [AtomicI64; CLASSES],
    count: [AtomicI64; CLASSES],
}

#[allow(clippy::declare_interior_mutable_const)]
const ZERO: AtomicI64 = AtomicI64::new(0);
#[allow(clippy::declare_interior_mutable_const)]
const SHARD: Shard = Shard { bytes: [ZERO; CLASSES], count: [ZERO; CLASSES] };
static STATS: [Shard; SHARDS] = [SHARD; SHARDS];

/// Начать учёт (до этого куча не считается).
pub fn enable() {
    ENABLED.store(true, Ordering::Relaxed);
}

fn class(size: usize) -> usize {
    let bits = (usize::BITS - size.leading_zeros()) as usize;
    (bits.saturating_sub(5) / 2).min(CLASSES - 1)
}

/// Поток выбирает свою ячейку по адресу стека: стеки потоков лежат в разных местах (по
/// 16 МБ, см. `RUST_MIN_STACK` в `main`), номер четырёхмегабайтного куска перемешиваем.
#[inline(always)]
fn shard() -> &'static Shard {
    let marker = 0u8;
    let at = std::hint::black_box(&marker) as *const u8 as u64;
    let mixed = (at >> 22).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    &STATS[(mixed >> 59) as usize % SHARDS]
}

#[inline(always)]
fn note(size: usize, sign: i64) {
    if ENABLED.load(Ordering::Relaxed) {
        let s = shard();
        let c = class(size);
        s.bytes[c].fetch_add(sign * size as i64, Ordering::Relaxed);
        s.count[c].fetch_add(sign, Ordering::Relaxed);
    }
}

// SAFETY: всё делает mimalloc, здесь только счётчики.
unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: те же требования, что у вызывающего.
        let p = unsafe { HEAP.alloc(layout) };
        if !p.is_null() {
            note(layout.size(), 1);
        }
        p
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // SAFETY: те же требования, что у вызывающего.
        let p = unsafe { HEAP.alloc_zeroed(layout) };
        if !p.is_null() {
            note(layout.size(), 1);
        }
        p
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: указатель выделен этим же распределителем с этим `layout`.
        unsafe { HEAP.dealloc(ptr, layout) };
        note(layout.size(), -1);
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        // SAFETY: те же требования, что у вызывающего.
        let p = unsafe { HEAP.realloc(ptr, layout, new_size) };
        if !p.is_null() {
            note(layout.size(), -1);
            note(new_size, 1);
        }
        p
    }
}

/// Живая куча: (байт, штук) по классам размеров.
pub fn snapshot() -> [(i64, i64); CLASSES] {
    let mut out = [(0, 0); CLASSES];
    for s in &STATS {
        for (c, o) in out.iter_mut().enumerate() {
            o.0 += s.bytes[c].load(Ordering::Relaxed);
            o.1 += s.count[c].load(Ordering::Relaxed);
        }
    }
    out
}

pub fn enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

/// Подпись класса размеров.
pub fn class_name(c: usize) -> &'static str {
    ["<64 Б", "<256 Б", "<1 КБ", "<4 КБ", "<16 КБ", "<64 КБ", "<256 КБ", "<1 МБ", "<4 МБ", "<16 МБ", "<64 МБ", "≥64 МБ"][c]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn size_classes() {
        assert_eq!(class(1), 0);
        assert_eq!(class(63), 0);
        assert_eq!(class(64), 1);
        assert_eq!(class(255), 1);
        assert_eq!(class(256), 2);
        assert_eq!(class(1 << 20), 8);
        assert_eq!(class((1 << 26) - 1), 10);
        assert_eq!(class(1 << 26), 11);
        assert_eq!(class(usize::MAX), 11);
        for c in 0..CLASSES {
            assert!(!class_name(c).is_empty());
        }
    }

    #[test]
    fn counts_live_bytes() {
        enable();
        let before: i64 = snapshot().iter().map(|c| c.0).sum();
        // black_box: иначе компилятор выкинет неиспользуемое выделение целиком. Гигабайт только
        // заказан, а не записан: памяти он не занимает.
        let big = std::hint::black_box(Vec::<u8>::with_capacity(1 << 30));
        let during: i64 = snapshot().iter().map(|c| c.0).sum();
        drop(big);
        let after: i64 = snapshot().iter().map(|c| c.0).sum();
        // Другие тесты в параллельных потоках тоже выделяют и освобождают (меши — десятками
        // мегабайт) — сравниваем с запасом.
        assert!(during - before > 700 << 20, "{before} → {during}");
        assert!(during - after > 700 << 20, "{during} → {after}");
    }
}

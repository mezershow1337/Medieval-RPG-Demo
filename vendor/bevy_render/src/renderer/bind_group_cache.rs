//! Medieval RPG patch: identical bind groups are reused instead of being
//! created again every frame.
//!
//! Many render systems rebuild all of their bind groups every frame, even when
//! the buffers, textures and samplers behind them haven't changed: the GPU
//! preprocessing alone creates about a thousand per frame in a large scene. A
//! bind group is fully defined by its layout and the resources it binds, so an
//! identical request can return the bind group that was made earlier.
//!
//! The key holds clones of the bound resources, so they stay alive while the
//! entry exists and their identities can't be taken by new resources. The
//! layout is keyed by its [`BindGroupLayoutId`], which is never reused either.
//! Entries that aren't requested for a frame are dropped: [`flip`] runs once
//! per frame.
//!
//! `MRPG_BG_CACHE=0` turns the cache off, for measurements.

use core::num::NonZeroU64;
use std::sync::{Mutex, OnceLock};

use bevy_platform::collections::HashMap;
use wgpu::{BindGroupEntry, BindingResource};

use crate::render_resource::{BindGroup, BindGroupLayoutId};

#[derive(PartialEq, Eq, Hash)]
enum Bound {
    Buffer(wgpu::Buffer, u64, Option<NonZeroU64>),
    Buffers(Vec<(wgpu::Buffer, u64, Option<NonZeroU64>)>),
    Sampler(wgpu::Sampler),
    Samplers(Vec<wgpu::Sampler>),
    View(wgpu::TextureView),
    Views(Vec<wgpu::TextureView>),
}

/// What a bind group is made of: its layout and everything it binds.
#[derive(PartialEq, Eq, Hash)]
pub(crate) struct Key {
    layout: BindGroupLayoutId,
    entries: Vec<(u32, Bound)>,
}

#[derive(Default)]
struct Cache {
    /// Requested since the last [`flip`].
    current: HashMap<Key, BindGroup>,
    /// Requested in the frame before; dropped at the next [`flip`] unless
    /// requested again.
    previous: HashMap<Key, BindGroup>,
}

static CACHE: Mutex<Option<Cache>> = Mutex::new(None);

/// For the log: hits, misses by label, bind groups the cache can't handle.
#[derive(Default)]
struct Stats {
    hits: u64,
    misses: HashMap<String, u64>,
    skipped: u64,
    /// Frames since the last log line.
    frames: u64,
}

/// All frames so far: with `MRPG_PERF=1` the log line comes at frames 10 and
/// 30, then every 600.
static FRAMES: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

static STATS: Mutex<Option<Stats>> = Mutex::new(None);

/// Counts a request (for the log, once every 600 frames).
pub(crate) fn count(label: Option<&str>, hit: Option<bool>) {
    let mut guard = STATS.lock().unwrap();
    let stats = guard.get_or_insert_with(Stats::default);
    match hit {
        Some(true) => stats.hits += 1,
        Some(false) => *stats.misses.entry(label.unwrap_or("?").to_owned()).or_default() += 1,
        None => stats.skipped += 1,
    }
}

fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| !std::env::var("MRPG_BG_CACHE").is_ok_and(|value| value.trim() == "0"))
}

/// The key for a bind group, or `None` if it binds something the cache doesn't
/// handle (or the cache is off).
pub(crate) fn key(layout: BindGroupLayoutId, entries: &[BindGroupEntry]) -> Option<Key> {
    if !enabled() {
        return None;
    }
    let mut bound = Vec::with_capacity(entries.len());
    for entry in entries {
        let resource = match &entry.resource {
            BindingResource::Buffer(binding) => {
                Bound::Buffer(binding.buffer.clone(), binding.offset, binding.size)
            }
            BindingResource::BufferArray(bindings) => Bound::Buffers(
                bindings
                    .iter()
                    .map(|binding| (binding.buffer.clone(), binding.offset, binding.size))
                    .collect(),
            ),
            BindingResource::Sampler(sampler) => Bound::Sampler((*sampler).clone()),
            BindingResource::SamplerArray(samplers) => {
                Bound::Samplers(samplers.iter().map(|sampler| (*sampler).clone()).collect())
            }
            BindingResource::TextureView(view) => Bound::View((*view).clone()),
            BindingResource::TextureViewArray(views) => {
                Bound::Views(views.iter().map(|view| (*view).clone()).collect())
            }
            _ => return None,
        };
        bound.push((entry.binding, resource));
    }
    Some(Key {
        layout,
        entries: bound,
    })
}

/// The bind group made earlier for this key, if any.
pub(crate) fn get(key: &Key) -> Option<BindGroup> {
    let mut guard = CACHE.lock().unwrap();
    let cache = guard.get_or_insert_with(Cache::default);
    if let Some(bind_group) = cache.current.get(key) {
        return Some(bind_group.clone());
    }
    let (key, bind_group) = cache.previous.remove_entry(key)?;
    cache.current.insert(key, bind_group.clone());
    Some(bind_group)
}

/// Remembers a newly made bind group.
pub(crate) fn insert(key: Key, bind_group: &BindGroup) {
    let mut guard = CACHE.lock().unwrap();
    guard
        .get_or_insert_with(Cache::default)
        .current
        .insert(key, bind_group.clone());
}

/// Called once per frame: drops the entries that weren't requested since the
/// previous call.
pub(crate) fn flip() {
    {
        let mut guard = STATS.lock().unwrap();
        let stats = guard.get_or_insert_with(Stats::default);
        stats.frames += 1;
        let total = FRAMES.fetch_add(1, core::sync::atomic::Ordering::Relaxed) + 1;
        static LOG: OnceLock<bool> = OnceLock::new();
        let log = *LOG.get_or_init(|| std::env::var_os("MRPG_PERF").is_some_and(|value| value != "0"));
        if log && (matches!(total, 10 | 30) || total % 600 == 0) {
            let frames = stats.frames as f64;
            let mut misses: Vec<_> = stats.misses.iter().collect();
            misses.sort_by_key(|(_, count)| core::cmp::Reverse(**count));
            let total: u64 = misses.iter().map(|(_, count)| **count).sum();
            let top: Vec<String> = misses
                .iter()
                .take(8)
                .map(|(label, count)| format!("{label} {:.1}", **count as f64 / frames))
                .collect();
            use core::sync::atomic::Ordering::Relaxed;
            let sets = crate::render_phase::NEXT_BATCH_SET_TOKEN.load(Relaxed);
            let slots = crate::batching::gpu_preprocessing::NEW_METADATA_SLOTS.load(Relaxed);
            bevy_log::info!(
                "Кэш групп привязок за кадр: попаданий {:.1}, новых {:.1}, мимо кэша {:.1}; новые: {}; групп мешей создано всего {}, новых мест данных всего {}",
                stats.hits as f64 / frames,
                total as f64 / frames,
                stats.skipped as f64 / frames,
                top.join(", "),
                sets - 1,
                slots
            );
            *stats = Stats::default();
        }
    }
    let stale = {
        let mut guard = CACHE.lock().unwrap();
        let Some(cache) = guard.as_mut() else {
            return;
        };
        let current = core::mem::take(&mut cache.current);
        core::mem::replace(&mut cache.previous, current)
    };
    drop(stale);
}

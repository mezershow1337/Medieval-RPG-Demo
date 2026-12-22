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
//! Entries that aren't requested for [`KEEP_FRAMES`] frames are dropped:
//! [`flip`] runs once per frame. One frame isn't enough, because the per-phase
//! buffers of the GPU preprocessing come in two sets that take turns every
//! frame (`collect_buffers_for_phase`).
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

/// How many frames an entry lives without being requested.
const KEEP_FRAMES: u64 = 4;

struct Entry {
    bind_group: BindGroup,
    /// The frame it was last requested in.
    last_used: u64,
}

/// How well the cache works, in total since the last [`take_bind_group_stats`].
#[derive(Default)]
pub struct BindGroupStats {
    /// The number of frames in these totals.
    pub frames: u64,
    /// Bind groups that were reused.
    pub reused: u64,
    /// Bind groups that had to be created, by label.
    pub created: HashMap<String, u64>,
}

#[derive(Default)]
struct Cache {
    entries: HashMap<Key, Entry>,
    /// The current frame, advanced by [`flip`].
    frame: u64,
    stats: BindGroupStats,
}

static CACHE: Mutex<Option<Cache>> = Mutex::new(None);

/// Returns the totals collected so far and starts over.
pub fn take_bind_group_stats() -> BindGroupStats {
    let mut guard = CACHE.lock().unwrap();
    guard
        .as_mut()
        .map(|cache| core::mem::take(&mut cache.stats))
        .unwrap_or_default()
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
    let entry = cache.entries.get_mut(key)?;
    entry.last_used = cache.frame;
    cache.stats.reused += 1;
    Some(entry.bind_group.clone())
}

/// Remembers a newly made bind group (`key` is `None` if the cache can't
/// handle it: then it's only counted).
pub(crate) fn insert(key: Option<Key>, bind_group: &BindGroup, label: Option<&str>) {
    let mut guard = CACHE.lock().unwrap();
    let cache = guard.get_or_insert_with(Cache::default);
    *cache
        .stats
        .created
        .entry_ref(label.unwrap_or("?"))
        .or_default() += 1;
    if let Some(key) = key {
        let entry = Entry {
            bind_group: bind_group.clone(),
            last_used: cache.frame,
        };
        cache.entries.insert(key, entry);
    }
}

/// Called once per frame: drops the entries that weren't requested for
/// [`KEEP_FRAMES`] frames.
pub(crate) fn flip() {
    // Dropped after the lock is released.
    let stale: Vec<_> = {
        let mut guard = CACHE.lock().unwrap();
        let Some(cache) = guard.as_mut() else {
            return;
        };
        cache.stats.frames += 1;
        cache.frame += 1;
        let frame = cache.frame;
        cache
            .entries
            .extract_if(|_, entry| frame - entry.last_used > KEEP_FRAMES)
            .collect()
    };
    drop(stale);
}

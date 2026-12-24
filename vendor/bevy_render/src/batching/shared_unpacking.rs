//! Medieval RPG patch: the bins and the mesh instances of all batch sets in
//! three shared GPU buffers.
//!
//! Bevy keeps separate buffers for every batch set and runs separate compute
//! dispatches for it (`allocate_uniforms` and `unpack_bins`). With a dozen views
//! and up to sixty batch sets in each, that's 400–500 dispatches a frame, and
//! since they write to the same buffers, the GPU finishes each one before it
//! starts the next: 1–2.5 ms a frame on an RX 580 for a tiny amount of work.
//! When everything lies in shared buffers, one dispatch serves all the batch
//! sets of a phase. The game records those dispatches itself
//! (`src/batch_lists.rs`); Bevy's systems have nothing left to do.
//!
//! A batch set keeps its place in the buffers from frame to frame, and only the
//! batch sets that changed are uploaded.
//!
//! `MRPG_BATCH_LISTS=bevy` — Bevy's own buffers and dispatches.

use super::gpu_preprocessing::SceneUnpackingBuffersKey;
use crate::{
    render_phase::RenderMultidrawableBatchSetGpuBuffers,
    render_resource::{Buffer, BufferDescriptor, BufferUsages, CommandEncoderDescriptor, RawBufferVec},
    renderer::{RenderDevice, RenderQueue},
};
use bevy_platform::collections::HashMap;
use bytemuck::{Pod, Zeroable};
use core::any::TypeId;

/// The number of bins or mesh instances that one workgroup of the game's
/// compute shader handles.
pub const SHARED_UNPACKING_WORKGROUP_SIZE: u32 = 64;

/// Whether batch sets go to the shared buffers (`MRPG_BATCH_LISTS=bevy` turns
/// that off).
pub fn enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !std::env::var("MRPG_BATCH_LISTS").is_ok_and(|v| v.trim() == "bevy"))
}

/// Where a batch set lies in the shared buffers and in the buffers that the
/// compute shader fills in (`BatchSet` in `batch_lists.wesl`).
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
#[repr(C)]
pub struct GpuBatchSet {
    /// The index of this batch set in the `IndirectBatchSet` array.
    pub batch_set_index: u32,
    /// The number of bins (i.e. draws).
    pub bin_count: u32,
    /// The index of the first set of indirect parameters.
    pub first_indirect_parameters_index: u32,
    /// The index of the first `MeshUniform`.
    pub first_output_mesh_uniform_index: u32,
    /// The number of mesh instances.
    pub instance_count: u32,
    /// The index of the first `PreprocessWorkItem`.
    pub first_work_item_index: u32,
    /// The index of the first set of indirect parameters, as the work items
    /// refer to it.
    pub base_indirect_parameters_index: u32,
    /// Where the batch set starts in [`SharedUnpackingBuffers::bins`].
    pub first_bin: u32,
    /// Where it starts in [`SharedUnpackingBuffers::bin_metadata_indices`].
    pub first_bin_metadata_index: u32,
    /// Where it starts in [`SharedUnpackingBuffers::instances`].
    pub first_instance: u32,
    /// Padding.
    pub pad: [u32; 2],
}

/// A buffer in which each batch set has a range of its own.
pub struct SharedBuffer {
    label: &'static str,
    /// Bytes per element.
    stride: u64,
    buffer: Option<Buffer>,
    /// The elements that fit in the buffer.
    capacity: u32,
    /// The elements handed out so far, including the freed ones.
    end: u32,
    /// Freed ranges, by size: range `n` is `1 << n` elements long.
    free: [Vec<u32>; 32],
}

/// A range of `1 << size` elements in a [`SharedBuffer`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Range {
    start: u32,
    size: u32,
}

/// Ranges are never shorter than this (as a power of two), so that a growing
/// batch set doesn't move every other frame.
const MIN_RANGE: u32 = 4;
/// The initial capacity of the buffers, in elements.
const INITIAL_CAPACITY: u32 = 1 << 16;

impl SharedBuffer {
    fn new(label: &'static str, stride: u64) -> Self {
        SharedBuffer { label, stride, buffer: None, capacity: 0, end: 0, free: Default::default() }
    }

    /// The GPU buffer, if anything has been written to it.
    pub fn buffer(&self) -> Option<&Buffer> {
        self.buffer.as_ref()
    }

    fn release(&mut self, range: Range) {
        self.free[range.size as usize].push(range.start);
    }

    /// Makes sure that `range` holds `len` elements. Returns true if the batch
    /// set moved.
    fn fit(&mut self, range: &mut Option<Range>, len: u32) -> bool {
        let size = len.next_power_of_two().trailing_zeros().max(MIN_RANGE);
        // Don't shrink right away: the batch set may grow back.
        if range.is_some_and(|r| r.size >= size && r.size <= size + 2) {
            return false;
        }
        if let Some(old) = range.take() {
            self.release(old);
        }
        let start = self.free[size as usize].pop().unwrap_or_else(|| {
            let start = self.end;
            self.end += 1 << size;
            start
        });
        *range = Some(Range { start, size });
        true
    }

    /// Uploads the elements of a batch set.
    fn write(&mut self, start: u32, bytes: &[u8], device: &RenderDevice, queue: &RenderQueue) {
        if self.end > self.capacity || self.buffer.is_none() {
            let capacity = self.end.next_power_of_two().max(INITIAL_CAPACITY);
            let buffer = device.create_buffer(&BufferDescriptor {
                label: Some(self.label),
                size: u64::from(capacity) * self.stride,
                usage: BufferUsages::STORAGE | BufferUsages::COPY_DST | BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            });
            if let Some(old) = self.buffer.take() {
                // The submission also flushes everything written to the old
                // buffer this frame.
                let mut encoder = device.create_command_encoder(&CommandEncoderDescriptor { label: Some(self.label) });
                encoder.copy_buffer_to_buffer(&old, 0, &buffer, 0, u64::from(self.capacity) * self.stride);
                queue.submit([encoder.finish()]);
            }
            self.buffer = Some(buffer);
            self.capacity = capacity;
        }
        if let Some(buffer) = self.buffer.as_ref().filter(|_| !bytes.is_empty()) {
            queue.write_buffer(buffer, u64::from(start) * self.stride, bytes);
        }
    }
}

/// The ranges of one batch set in the three shared buffers.
#[derive(Clone, Copy, Default)]
struct Slot {
    /// The `token` of the batch set, or 0 if the slot is free.
    owner: u64,
    /// Whether the batch set was drawn this frame.
    used: bool,
    bins: Option<Range>,
    bin_metadata_indices: Option<Range>,
    instances: Option<Range>,
}

/// All batch sets in shared buffers, and what the compute shader has to process
/// this frame.
pub struct SharedUnpackingBuffers {
    /// For each bin: the offset of its indirect parameters and the number of
    /// mesh instances in the bins before it.
    pub bins: SharedBuffer,
    /// The index of each bin among [`Self::bins`] (bins move, their numbers
    /// don't).
    pub bin_metadata_indices: SharedBuffer,
    /// The mesh instances (`GpuRenderBinnedMeshInstance`).
    pub instances: SharedBuffer,
    /// The batch sets, by slot.
    pub batch_sets: RawBufferVec<GpuBatchSet>,
    /// For each phase, separately for indexed meshes and the rest: the
    /// workgroups that go through the bins, as pairs (slot, number of the
    /// workgroup within the batch set).
    pub bin_workgroups: HashMap<(TypeId, bool), Vec<[u32; 2]>>,
    /// The same for the mesh instances, for each phase of each view.
    pub instance_workgroups: HashMap<(SceneUnpackingBuffersKey, bool), Vec<[u32; 2]>>,
    slots: Vec<Slot>,
    free_slots: Vec<u32>,
    scratch: Vec<[u32; 2]>,
}

impl Default for SharedUnpackingBuffers {
    fn default() -> Self {
        let mut batch_sets = RawBufferVec::new(BufferUsages::STORAGE);
        batch_sets.set_label(Some("shared batch sets"));
        SharedUnpackingBuffers {
            bins: SharedBuffer::new("shared bins", 8),
            bin_metadata_indices: SharedBuffer::new("shared bin metadata indices", 4),
            instances: SharedBuffer::new("shared binned mesh instances", 8),
            batch_sets,
            bin_workgroups: HashMap::default(),
            instance_workgroups: HashMap::default(),
            slots: Vec::new(),
            free_slots: Vec::new(),
            scratch: Vec::new(),
        }
    }
}

impl SharedUnpackingBuffers {
    /// Prepares for a new frame: frees the places of the batch sets that weren't
    /// drawn in the last one.
    pub fn begin_frame(&mut self) {
        for (index, slot) in self.slots.iter_mut().enumerate() {
            if !slot.used && slot.owner != 0 {
                for (buffer, range) in [
                    (&mut self.bins, slot.bins),
                    (&mut self.bin_metadata_indices, slot.bin_metadata_indices),
                    (&mut self.instances, slot.instances),
                ] {
                    if let Some(range) = range {
                        buffer.release(range);
                    }
                }
                *slot = Slot::default();
                self.free_slots.push(index as u32);
            }
            slot.used = false;
        }
        self.bin_workgroups.clear();
        self.instance_workgroups.clear();
    }

    /// Adds a batch set to this frame's work, uploading it if it changed.
    /// `batch_set` holds everything but the places in the shared buffers.
    pub(crate) fn add(
        &mut self,
        key: SceneUnpackingBuffersKey,
        indexed: bool,
        mut batch_set: GpuBatchSet,
        data: &mut RenderMultidrawableBatchSetGpuBuffers,
        device: &RenderDevice,
        queue: &RenderQueue,
    ) {
        let held = data.metadata_slot.filter(|s| self.slots.get(*s as usize).is_some_and(|s| s.owner == data.token && !s.used));
        let index = held.unwrap_or_else(|| {
            let index = self.free_slots.pop().unwrap_or_else(|| {
                self.slots.push(Slot::default());
                self.batch_sets.push(GpuBatchSet::zeroed());
                self.slots.len() as u32 - 1
            });
            self.slots[index as usize].owner = data.token;
            data.metadata_slot = Some(index);
            data.changed = true;
            index
        });
        let slot = &mut self.slots[index as usize];
        slot.used = true;
        if data.changed {
            data.changed = false;

            let mut before = 0;
            self.scratch.clear();
            self.scratch.extend(data.bin_metadata_buffer.values().iter().map(|bin| {
                let out = [bin.indirect_parameters_offset, before];
                before += bin.instance_count;
                out
            }));
            for (buffer, range, bytes) in [
                (&mut self.bins, &mut slot.bins, bytemuck::must_cast_slice(&self.scratch)),
                (&mut self.bin_metadata_indices, &mut slot.bin_metadata_indices, bytemuck::must_cast_slice(data.bin_index_to_bin_metadata_index_buffer.values())),
                (&mut self.instances, &mut slot.instances, bytemuck::must_cast_slice::<_, u8>(data.render_binned_mesh_instance_buffer.values())),
            ] {
                buffer.fit(range, (bytes.len() as u64 / buffer.stride) as u32);
                buffer.write(range.map_or(0, |r| r.start), bytes, device, queue);
            }
        }
        batch_set.first_bin = slot.bins.map_or(0, |r| r.start);
        batch_set.first_bin_metadata_index = slot.bin_metadata_indices.map_or(0, |r| r.start);
        batch_set.first_instance = slot.instances.map_or(0, |r| r.start);
        batch_set.instance_count = data.render_binned_mesh_instance_buffer.len() as u32;
        batch_set.bin_count = data.bin_metadata_buffer.len() as u32;
        self.batch_sets.values_mut()[index as usize] = batch_set;

        let workgroups = |count: u32| (0..count.div_ceil(SHARED_UNPACKING_WORKGROUP_SIZE)).map(move |n| [index, n]);
        self.bin_workgroups.entry((key.phase, indexed)).or_default().extend(workgroups(batch_set.bin_count));
        self.instance_workgroups.entry((key, indexed)).or_default().extend(workgroups(batch_set.instance_count));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Ranges don't overlap, a batch set stays where it is while it fits, and a
    /// freed range is handed out again.
    #[test]
    fn ranges_do_not_overlap() {
        let mut buffer = SharedBuffer::new("test", 4);
        let mut ranges: Vec<Option<Range>> = vec![None; 40];
        let mut seed = 7u32;
        for step in 0..4000 {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let i = (seed >> 8) as usize % ranges.len();
            let len = (seed >> 16) % 900;
            let before = ranges[i];
            let moved = buffer.fit(&mut ranges[i], len);
            let now = ranges[i].unwrap();
            assert!(1 << now.size >= len, "step {step}");
            assert_eq!(moved, before != Some(now) || (moved && before == Some(now)));
            if step % 5 == 0 {
                let r = ranges[i].take().unwrap();
                buffer.release(r);
            }
            let mut taken: Vec<(u32, u32)> = ranges.iter().flatten().map(|r| (r.start, r.start + (1 << r.size))).collect();
            taken.sort();
            assert!(taken.windows(2).all(|w| w[0].1 <= w[1].0), "step {step}");
            assert!(taken.iter().all(|r| r.1 <= buffer.end));
        }
        assert!(buffer.end < 40 * 1024 * 4, "freed ranges are not reused: {}", buffer.end);
    }
}

use core::mem::{self, size_of};

use bevy_asset::{prelude::AssetChanged, AssetId, Assets};
use bevy_camera::visibility::ViewVisibility;
use bevy_ecs::prelude::*;
use bevy_math::Mat4;
use bevy_mesh::skinning::{SkinnedMesh, SkinnedMeshInverseBindposes};
use bevy_platform::collections::HashMap;
use bevy_render::render_resource::{Buffer, BufferDescriptor};
use bevy_render::settings::WgpuLimits;
use bevy_render::sync_world::{MainEntity, MainEntityHashMap};
use bevy_render::{
    batching::NoAutomaticBatching,
    render_resource::BufferUsages,
    renderer::{RenderDevice, RenderQueue},
    Extract,
};
use bevy_tasks::ComputeTaskPool;
use bevy_transform::prelude::GlobalTransform;
use offset_allocator::{Allocation, Allocator};
use smallvec::SmallVec;
use tracing::error;

/// Maximum number of joints supported for skinned meshes.
///
/// It is used to allocate buffers.
/// The correctness of the value depends on the GPU/platform.
/// The current value is chosen because it is guaranteed to work everywhere.
/// To allow for bigger values, a check must be made for the limits
/// of the GPU at runtime, which would mean not using consts anymore.
pub const MAX_JOINTS: usize = 256;

/// The total number of joints we support.
///
/// This is 256 GiB worth of joint matrices, which we will never hit under any
/// reasonable circumstances.
const MAX_TOTAL_JOINTS: u32 = 1024 * 1024 * 1024;

/// The number of joints that we allocate at a time.
///
/// Some hardware requires that uniforms be allocated on 256-byte boundaries, so
/// we need to allocate 4 64-byte matrices at a time to satisfy alignment
/// requirements.
const JOINTS_PER_ALLOCATION_UNIT: u32 = (256 / size_of::<Mat4>()) as u32;

/// The location of the first joint matrix in the skin uniform buffer.
#[derive(Clone, Copy)]
pub struct SkinByteOffset {
    /// The byte offset of the first joint matrix.
    pub byte_offset: u32,
}

impl SkinByteOffset {
    /// Index to be in address space based on the size of a skin uniform.
    const fn from_index(index: usize) -> Self {
        SkinByteOffset {
            byte_offset: (index * size_of::<Mat4>()) as u32,
        }
    }

    /// Returns this skin index in elements (not bytes).
    ///
    /// Each element is a 4x4 matrix.
    pub fn index(&self) -> u32 {
        self.byte_offset / size_of::<Mat4>() as u32
    }
}

/// The GPU buffers containing joint matrices for all skinned meshes.
///
/// This is double-buffered: we store the joint matrices of each mesh for the
/// previous frame in addition to those of each mesh for the current frame. This
/// is for motion vector calculation. Every frame, we swap buffers and overwrite
/// the joint matrix buffer from two frames ago with the data for the current
/// frame.
///
/// Notes on implementation: see comment on top of the `extract_skins` system.
#[derive(Resource)]
pub struct SkinUniforms {
    /// The CPU-side buffer that stores the joint matrices for skinned meshes in
    /// the current frame.
    pub current_staging_buffer: Vec<Mat4>,
    /// The GPU-side buffer that stores the joint matrices for skinned meshes in
    /// the current frame.
    pub current_buffer: Buffer,
    /// The GPU-side buffer that stores the joint matrices for skinned meshes in
    /// the previous frame.
    pub prev_buffer: Buffer,
    /// The offset allocator that manages the placement of the joints within the
    /// [`Self::current_buffer`].
    allocator: Allocator,
    // Medieval RPG patch: Bevy keeps a copy of the joint matrices for every skinned mesh. A person
    // here is a dozen meshes (body, hair, clothes, belt...) on one skeleton, so the same matrices
    // were computed and uploaded a dozen times. Meshes with the same joints and the same inverse
    // bindposes now share one run of matrices, a [`SharedSkin`].
    /// Index into [`Self::shared_skins`] for each visible skinned mesh.
    skin_uniform_info: MainEntityHashMap<usize>,
    /// The runs of joint matrices. `None` marks a vacant index.
    shared_skins: Vec<Option<SharedSkin>>,
    /// Vacant indices in [`Self::shared_skins`].
    vacant_skins: Vec<usize>,
    /// Finds the run for a mesh.
    skins_by_key: HashMap<SharedSkinKey, SmallVec<[usize; 1]>>,
    /// Indices into [`Self::shared_skins`] in the order of their place in the staging buffer.
    skins_in_order: Vec<usize>,
    /// Whether [`Self::skins_in_order`] has to be rebuilt.
    order_is_stale: bool,
}

pub fn skin_uniforms_from_world(device: Res<RenderDevice>, mut commands: Commands) {
    let buffer_usages = (if skins_use_uniform_buffers(&device.limits()) {
        BufferUsages::UNIFORM
    } else {
        BufferUsages::STORAGE
    }) | BufferUsages::COPY_DST;

    // Create the current and previous buffer with the minimum sizes.
    //
    // These will be swapped every frame.
    let current_buffer = device.create_buffer(&BufferDescriptor {
        label: Some("skin uniform buffer"),
        size: MAX_JOINTS as u64 * size_of::<Mat4>() as u64,
        usage: buffer_usages,
        mapped_at_creation: false,
    });
    let prev_buffer = device.create_buffer(&BufferDescriptor {
        label: Some("skin uniform buffer"),
        size: MAX_JOINTS as u64 * size_of::<Mat4>() as u64,
        usage: buffer_usages,
        mapped_at_creation: false,
    });

    let res = SkinUniforms {
        current_staging_buffer: vec![],
        current_buffer,
        prev_buffer,
        allocator: Allocator::new(MAX_TOTAL_JOINTS),
        skin_uniform_info: MainEntityHashMap::default(),
        shared_skins: vec![],
        vacant_skins: vec![],
        skins_by_key: HashMap::default(),
        skins_in_order: vec![],
        order_is_stale: false,
    };

    commands.insert_resource(res);
}

impl SkinUniforms {
    /// Returns the current offset in joints of the skin in the buffer.
    pub fn skin_index(&self, skin: MainEntity) -> Option<u32> {
        self.skin_uniform_info
            .get(&skin)
            .and_then(|&index| self.shared_skins[index].as_ref())
            .map(SharedSkin::offset)
    }

    /// Returns the current offset in bytes of the skin in the buffer.
    pub fn skin_byte_offset(&self, skin: MainEntity) -> Option<SkinByteOffset> {
        self.skin_index(skin)
            .map(|index| SkinByteOffset::from_index(index as usize))
    }

    /// Returns an iterator over all skins in the scene.
    pub fn all_skins(&self) -> impl Iterator<Item = &MainEntity> {
        self.skin_uniform_info.keys()
    }
}

/// Medieval RPG patch: meshes with an equal key most likely share their joint matrices; the joints
/// themselves are compared too.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct SharedSkinKey {
    first_joint: Option<Entity>,
    inverse_bindposes: AssetId<SkinnedMeshInverseBindposes>,
}

impl SharedSkinKey {
    fn new(skinned_mesh: &SkinnedMesh) -> Self {
        SharedSkinKey {
            first_joint: skinned_mesh.joints.first().copied(),
            inverse_bindposes: skinned_mesh.inverse_bindposes.id(),
        }
    }
}

/// Medieval RPG patch: one run of joint matrices and the meshes that use it.
struct SharedSkin {
    key: SharedSkinKey,
    /// The allocation of the joints within the [`SkinUniforms::current_buffer`].
    allocation: Allocation,
    /// The entities that comprise the joints.
    joints: Vec<Entity>,
    /// How many visible skinned meshes use this run.
    users: usize,
}

impl SharedSkin {
    /// The offset in joints within the [`SkinUniforms::current_staging_buffer`].
    fn offset(&self) -> u32 {
        self.allocation.offset * JOINTS_PER_ALLOCATION_UNIT
    }
}

/// Returns true if skinning must use uniforms (and dynamic offsets) because
/// storage buffers aren't supported on the current platform.
pub fn skins_use_uniform_buffers(limits: &WgpuLimits) -> bool {
    bevy_render::storage_buffers_are_unsupported(limits)
}

/// Uploads the buffers containing the joints to the GPU.
pub fn prepare_skins(
    render_device: Res<RenderDevice>,
    render_queue: Res<RenderQueue>,
    uniform: ResMut<SkinUniforms>,
) {
    let uniform = uniform.into_inner();

    if uniform.current_staging_buffer.is_empty() {
        return;
    }

    // Swap current and previous buffers.
    mem::swap(&mut uniform.current_buffer, &mut uniform.prev_buffer);

    // Resize the buffers if necessary. Include extra space equal to `MAX_JOINTS`
    // because we need to be able to bind a full uniform buffer's worth of data
    // if skins use uniform buffers on this platform.
    let needed_size = (uniform.current_staging_buffer.len() as u64 + MAX_JOINTS as u64)
        * size_of::<Mat4>() as u64;
    if uniform.current_buffer.size() < needed_size {
        let mut new_size = uniform.current_buffer.size();
        while new_size < needed_size {
            // 1.5× growth factor.
            new_size = (new_size + new_size / 2).next_multiple_of(4);
        }

        // Create the new buffers.
        let buffer_usages = if skins_use_uniform_buffers(&render_device.limits()) {
            BufferUsages::UNIFORM
        } else {
            BufferUsages::STORAGE
        } | BufferUsages::COPY_DST;
        uniform.current_buffer = render_device.create_buffer(&BufferDescriptor {
            label: Some("skin uniform buffer"),
            usage: buffer_usages,
            size: new_size,
            mapped_at_creation: false,
        });
        uniform.prev_buffer = render_device.create_buffer(&BufferDescriptor {
            label: Some("skin uniform buffer"),
            usage: buffer_usages,
            size: new_size,
            mapped_at_creation: false,
        });

        // We've created a new `prev_buffer` but we don't have the previous joint
        // data needed to fill it out correctly. Use the current joint data
        // instead.
        //
        // TODO: This is a bug - will cause motion blur to ignore joint movement
        // for one frame.
        render_queue.write_buffer(
            &uniform.prev_buffer,
            0,
            bytemuck::must_cast_slice(&uniform.current_staging_buffer[..]),
        );
    }

    // Write the data from `uniform.current_staging_buffer` into
    // `uniform.current_buffer`.
    render_queue.write_buffer(
        &uniform.current_buffer,
        0,
        bytemuck::must_cast_slice(&uniform.current_staging_buffer[..]),
    );

    // We don't need to write `uniform.prev_buffer` because we already wrote it
    // last frame, and the data should still be on the GPU.
}

// Notes on implementation:
// We define the uniform binding as an array<mat4x4<f32>, N> in the shader,
// where N is the maximum number of Mat4s we can fit in the uniform binding,
// which may be as little as 16kB or 64kB. But, we may not need all N.
// We may only need, for example, 10.
//
// If we used uniform buffers ‘normally’ then we would have to write a full
// binding of data for each dynamic offset binding, which is wasteful, makes
// the buffer much larger than it needs to be, and uses more memory bandwidth
// to transfer the data, which then costs frame time So @superdump came up
// with this design: just bind data at the specified offset and interpret
// the data at that offset as an array<T, N> regardless of what is there.
//
// So instead of writing N Mat4s when you only need 10, you write 10, and
// then pad up to the next dynamic offset alignment. Then write the next.
// And for the last dynamic offset binding, make sure there is a full binding
// of data after it so that the buffer is of size
// `last dynamic offset` + `array<mat4x4<f32>>`.
//
// Then when binding the first dynamic offset, the first 10 entries in the array
// are what you expect, but if you read the 11th you’re reading ‘invalid’ data
// which could be padding or could be from the next binding.
//
// In this way, we can pack ‘variable sized arrays’ into uniform buffer bindings
// which normally only support fixed size arrays. You just have to make sure
// in the shader that you only read the values that are valid for that binding.
pub fn extract_skins(
    skin_uniforms: ResMut<SkinUniforms>,
    changed_skinned_meshes: Extract<
        Query<
            (Entity, &ViewVisibility, &SkinnedMesh),
            Or<(
                Changed<ViewVisibility>,
                Changed<SkinnedMesh>,
                AssetChanged<SkinnedMesh>,
            )>,
        >,
    >,
    skinned_mesh_inverse_bindposes: Extract<Res<Assets<SkinnedMeshInverseBindposes>>>,
    changed_transforms: Extract<Query<&GlobalTransform, Changed<GlobalTransform>>>,
    joints: Extract<Query<&GlobalTransform>>,
    mut removed_skinned_meshes_query: Extract<RemovedComponents<SkinnedMesh>>,
) {
    let skin_uniforms = skin_uniforms.into_inner();

    // Find every skinned mesh that changed one of (1) visibility; (2) joint
    // entities (part of `SkinnedMesh`); (3) the associated
    // `SkinnedMeshInverseBindposes` asset, and remove its skin if it existed
    // last frame.
    //
    // Medieval RPG patch: all of them are removed before any is added back, so that a run of
    // matrices whose inverse bindposes have changed loses all of its users and is computed anew.
    for (skinned_mesh_entity, ..) in &changed_skinned_meshes {
        remove_skin(skin_uniforms, skinned_mesh_entity.into());
    }

    // Delete the skins of the meshes that are no more.
    for skinned_mesh_entity in removed_skinned_meshes_query.read() {
        remove_skin(skin_uniforms, skinned_mesh_entity.into());
    }

    // Allocate space for the skins of visible meshes.
    for (skinned_mesh_entity, view_visibility, skinned_mesh) in &changed_skinned_meshes {
        if view_visibility.get() {
            add_skin(
                skinned_mesh_entity.into(),
                skinned_mesh,
                skin_uniforms,
                &skinned_mesh_inverse_bindposes,
                &joints,
            );
        }
    }

    // Extract the transforms of the joints that have moved, and write them into
    // the staging buffer at the appropriate spot.
    update_joints(
        skin_uniforms,
        &skinned_mesh_inverse_bindposes,
        &changed_transforms,
    );
}

/// Medieval RPG patch: how many runs of joint matrices one task computes. A run is about fifty
/// joints, and every joint is a random access to the scene, so this is tens of microseconds.
const SKINS_PER_TASK: usize = 24;

/// Writes the matrices of the joints that have moved into the CPU staging buffer.
///
/// Medieval RPG patch: Bevy went through all skinned meshes of the scene, visible or not, in one
/// thread. This goes through the runs in use, in several threads.
fn update_joints(
    skin_uniforms: &mut SkinUniforms,
    skinned_mesh_inverse_bindposes: &Assets<SkinnedMeshInverseBindposes>,
    changed_transforms: &Query<&GlobalTransform, Changed<GlobalTransform>>,
) {
    let SkinUniforms {
        current_staging_buffer,
        shared_skins,
        skins_in_order,
        order_is_stale,
        ..
    } = skin_uniforms;

    if mem::take(order_is_stale) {
        skins_in_order.clear();
        skins_in_order.extend((0..shared_skins.len()).filter(|&index| shared_skins[index].is_some()));
        skins_in_order.sort_unstable_by_key(|&index| shared_skins[index].as_ref().map(SharedSkin::offset));
    }

    let shared_skins = &shared_skins[..];
    let skin_range = |index: usize| {
        let skin = shared_skins[index].as_ref()?;
        let start = skin.offset() as usize;
        Some((skin, start..start + skin.joints.len()))
    };

    // `matrices` is the part of the staging buffer that starts at `first_matrix`.
    let update = |skins: &[usize], first_matrix: usize, matrices: &mut [Mat4]| {
        for (skin, range) in skins.iter().filter_map(|&index| skin_range(index)) {
            let Some(inverse_bindposes) =
                skinned_mesh_inverse_bindposes.get(skin.key.inverse_bindposes)
            else {
                continue;
            };
            let matrices = &mut matrices[range.start - first_matrix..range.end - first_matrix];
            for ((matrix, &joint), inverse_bindpose) in matrices
                .iter_mut()
                .zip(&skin.joints)
                .zip(inverse_bindposes.iter())
            {
                // Skip if the global transform for this joint didn't change.
                if let Ok(joint_transform) = changed_transforms.get(joint) {
                    *matrix = joint_transform.affine() * *inverse_bindpose;
                }
            }
        }
    };

    if skins_in_order.len() <= SKINS_PER_TASK {
        update(skins_in_order, 0, current_staging_buffer);
        return;
    }
    ComputeTaskPool::get().scope(|scope| {
        let mut rest = &mut current_staging_buffer[..];
        let mut rest_start = 0;
        for skins in skins_in_order.chunks(SKINS_PER_TASK) {
            let (Some((_, first)), Some((_, last))) =
                (skin_range(skins[0]), skin_range(skins[skins.len() - 1]))
            else {
                continue;
            };
            let tail = mem::take(&mut rest).split_at_mut(first.start - rest_start).1;
            let (matrices, tail) = tail.split_at_mut(last.end - first.start);
            rest = tail;
            rest_start = last.end;
            let update = &update;
            scope.spawn(async move { update(skins, first.start, matrices) });
        }
    });
}

/// Finds the run of joint matrices for a skinned mesh. If there is none yet, allocates space for it
/// in the buffers, and populates its joints.
fn add_skin(
    skinned_mesh_entity: MainEntity,
    skinned_mesh: &SkinnedMesh,
    skin_uniforms: &mut SkinUniforms,
    skinned_mesh_inverse_bindposes: &Assets<SkinnedMeshInverseBindposes>,
    joints: &Query<&GlobalTransform>,
) {
    // Medieval RPG patch: another mesh of the same person may have the matrices already.
    let key = SharedSkinKey::new(skinned_mesh);
    let same_key = skin_uniforms.skins_by_key.entry(key).or_default();
    for &index in same_key.iter() {
        if let Some(skin) = &mut skin_uniforms.shared_skins[index]
            && skin.joints == skinned_mesh.joints
        {
            skin.users += 1;
            skin_uniforms
                .skin_uniform_info
                .insert(skinned_mesh_entity, index);
            return;
        }
    }

    // Allocate space for the joints.
    let Some(allocation) = skin_uniforms.allocator.allocate(
        skinned_mesh
            .joints
            .len()
            .div_ceil(JOINTS_PER_ALLOCATION_UNIT as usize) as u32,
    ) else {
        error!(
            "Out of space for skin: {:?}. Tried to allocate space for {:?} joints.",
            skinned_mesh_entity,
            skinned_mesh.joints.len()
        );
        return;
    };

    // Store that allocation.
    let shared_skin = SharedSkin {
        key,
        allocation,
        joints: skinned_mesh.joints.clone(),
        users: 1,
    };

    let skinned_mesh_inverse_bindposes =
        skinned_mesh_inverse_bindposes.get(&skinned_mesh.inverse_bindposes);

    for (joint_index, &joint) in skinned_mesh.joints.iter().enumerate() {
        // Calculate the initial joint matrix.
        let skinned_mesh_inverse_bindpose =
            skinned_mesh_inverse_bindposes.and_then(|skinned_mesh_inverse_bindposes| {
                skinned_mesh_inverse_bindposes.get(joint_index)
            });
        let joint_matrix = match (skinned_mesh_inverse_bindpose, joints.get(joint)) {
            (Some(skinned_mesh_inverse_bindpose), Ok(transform)) => {
                transform.affine() * *skinned_mesh_inverse_bindpose
            }
            _ => Mat4::IDENTITY,
        };

        // Write in the new joint matrix, growing the staging buffer if
        // necessary.
        let buffer_index = shared_skin.offset() as usize + joint_index;
        if skin_uniforms.current_staging_buffer.len() < buffer_index + 1 {
            skin_uniforms
                .current_staging_buffer
                .resize(buffer_index + 1, Mat4::IDENTITY);
        }
        skin_uniforms.current_staging_buffer[buffer_index] = joint_matrix;
    }

    let index = match skin_uniforms.vacant_skins.pop() {
        Some(index) => {
            skin_uniforms.shared_skins[index] = Some(shared_skin);
            index
        }
        None => {
            skin_uniforms.shared_skins.push(Some(shared_skin));
            skin_uniforms.shared_skins.len() - 1
        }
    };
    same_key.push(index);
    skin_uniforms.order_is_stale = true;
    skin_uniforms
        .skin_uniform_info
        .insert(skinned_mesh_entity, index);
}

/// Deallocates a skin, unless other meshes use it too, and removes it from the [`SkinUniforms`].
fn remove_skin(skin_uniforms: &mut SkinUniforms, skinned_mesh_entity: MainEntity) {
    let Some(index) = skin_uniforms.skin_uniform_info.remove(&skinned_mesh_entity) else {
        return;
    };
    let Some(shared_skin) = &mut skin_uniforms.shared_skins[index] else {
        return;
    };
    shared_skin.users -= 1;
    if shared_skin.users > 0 {
        return;
    }

    // Free the allocation.
    skin_uniforms.allocator.free(shared_skin.allocation);

    if let Some(same_key) = skin_uniforms.skins_by_key.get_mut(&shared_skin.key) {
        same_key.retain(|&mut other| other != index);
        if same_key.is_empty() {
            skin_uniforms.skins_by_key.remove(&shared_skin.key);
        }
    }
    skin_uniforms.shared_skins[index] = None;
    skin_uniforms.vacant_skins.push(index);
    skin_uniforms.order_is_stale = true;
}

// NOTE: The skinned joints uniform buffer has to be bound at a dynamic offset per
// entity and so cannot currently be batched on WebGL 2.
pub fn no_automatic_skin_batching(
    mut commands: Commands,
    query: Query<Entity, (With<SkinnedMesh>, Without<NoAutomaticBatching>)>,
    render_device: Res<RenderDevice>,
) {
    if !skins_use_uniform_buffers(&render_device.limits()) {
        return;
    }

    for entity in &query {
        commands.entity(entity).try_insert(NoAutomaticBatching);
    }
}

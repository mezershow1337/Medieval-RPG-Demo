use crate::diagnostic::internal::DiagnosticsRecorder;
use crate::render_phase::TrackedRenderPass;
use crate::render_resource::{Buffer, CommandEncoder, RenderPassDescriptor};
use crate::renderer::{wgpu_wrapper, RenderDevice};
use alloc::borrow::Cow;
use bevy_derive::{Deref, DerefMut};
use bevy_ecs::change_detection::Tick;
use bevy_ecs::component::ComponentId;
use bevy_ecs::prelude::*;
use bevy_ecs::query::{QueryData, QueryFilter, QueryState};
use bevy_ecs::system::{
    Deferred, SystemAccess, SystemBuffer, SystemMeta, SystemName, SystemParam,
    SystemParamValidationError,
};
use bevy_ecs::world::unsafe_world_cell::UnsafeWorldCell;
use bevy_ecs::world::DeferredWorld;
#[cfg(feature = "trace")]
use bevy_log::info_span;
#[cfg(not(target_arch = "wasm32"))]
use bevy_tasks::ComputeTaskPool;
use core::cell::RefCell;
use core::marker::PhantomData;
use core::time::Duration;
use std::time::Instant;
use wgpu::CommandBuffer;

#[derive(Default)]
struct PendingCommandBuffersInner {
    commands: Vec<PendingCommandBuffer>,
}

enum PendingCommandBuffer {
    Buffer(CommandBuffer),
    Encoder {
        encoder: CommandEncoder,
        #[cfg(feature = "trace")]
        name: Cow<'static, str>,
    },
}

impl PendingCommandBuffer {
    fn shared(encoder: CommandEncoder) -> Self {
        Self::Encoder {
            encoder,
            #[cfg(feature = "trace")]
            name: "share_encoder".into(),
        }
    }
}

wgpu_wrapper!(struct WgpuPendingCommandBuffersInner(PendingCommandBuffersInner));

/// Medieval RPG patch: what the systems of a one-thread schedule have recorded so far.
///
/// By default every render system records into an encoder of its own. wgpu keeps a list of all
/// buffers and textures in use per encoder, and with bindless materials that is every texture of the
/// scene: fifty such lists were built, walked at submission and freed every frame. While
/// [`share_encoder`] is on, the systems that run on this thread pass one encoder along. The commands
/// go to the GPU in the same order: on one thread the systems run in the order in which their
/// encoders would have been submitted.
///
/// The real work with the commands is in `CommandEncoder::finish`, and that one goes in parallel, an
/// encoder per task. So there is not one encoder for the whole frame but [`PIECES`] of about the same
/// size: a new one is opened as soon as the systems have spent their share of the recording time.
#[derive(Default)]
struct SharedEncoder {
    /// Finished pieces: closed encoders and ready command buffers, in the order of recording.
    done: Vec<PendingCommandBuffer>,
    open: Option<CommandEncoder>,
    /// How long the systems have been recording into `open`, and all of them since the start.
    spent: Duration,
    total: Duration,
    /// How much goes into one encoder: a share of the `total` of the last frame.
    limit: Duration,
    /// Not to close the encoder now, see [`keep_encoder_open`].
    keep: bool,
}

impl SharedEncoder {
    fn close(&mut self) {
        self.done
            .extend(self.open.take().map(PendingCommandBuffer::shared));
        self.spent = Duration::ZERO;
    }
}

/// As many as the compute pool has threads on a processor with 4 cores / 8 threads.
const PIECES: u32 = 4;

std::thread_local! {
    static SHARED: RefCell<Option<SharedEncoder>> = const { RefCell::new(None) };
}

/// Medieval RPG patch: from now on the render systems that run on this thread record into common
/// encoders. `last` is what [`stop_sharing_encoder`] returned in the last frame.
///
/// Only for schedules that run on this thread from start to end (`SingleThreadedExecutor`).
pub fn share_encoder(last: Duration) {
    SHARED.set(Some(SharedEncoder {
        limit: last / PIECES,
        ..Default::default()
    }));
}

/// Medieval RPG patch: the end of [`share_encoder`], hands over everything recorded since. Returns
/// how long the systems were recording.
pub fn stop_sharing_encoder(pending: &mut PendingCommandBuffers) -> Duration {
    pending.take_shared();
    SHARED.take().map_or(Duration::ZERO, |shared| shared.total)
}

/// Medieval RPG patch: while `keep` is on, the common encoder is not cut into pieces. Between two
/// encoders wgpu waits for everything the first one still computes and the second one reads, and
/// passes that are meant to overlap on the GPU ([`passes_overlap`]) would not.
pub fn keep_encoder_open(keep: bool) {
    SHARED.with_borrow_mut(|shared| {
        if let Some(shared) = shared {
            shared.keep = keep;
        }
    });
}

/// Medieval RPG patch: whether heavy compute work (ambient occlusion, the maps of the sky) runs on
/// the GPU at the same time as passes that only draw depth.
///
/// Depth passes are limited by the fixed-function part of the GPU: triangle setup, rasterization,
/// depth test. Its shader cores are almost idle meanwhile. A compute dispatch that isn't separated
/// from them by a barrier takes these idle cores. `MRPG_OVERLAP=0` brings back the order of Bevy.
pub fn passes_overlap() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("MRPG_OVERLAP").map_or(true, |v| v.trim() != "0"))
}

/// A resource that holds command buffers and encoders that are pending submission to the render queue.
#[derive(Resource)]
pub struct PendingCommandBuffers(WgpuPendingCommandBuffersInner);

impl Default for PendingCommandBuffers {
    fn default() -> Self {
        Self(WgpuPendingCommandBuffersInner::new(
            PendingCommandBuffersInner::default(),
        ))
    }
}

impl PendingCommandBuffers {
    /// Medieval RPG patch: what stands in the common encoder was recorded before whatever comes next.
    fn take_shared(&mut self) {
        SHARED.with_borrow_mut(|shared| {
            if let Some(shared) = shared {
                shared.close();
                self.0.commands.append(&mut shared.done);
            }
        });
    }

    pub fn push(&mut self, buffers: impl IntoIterator<Item = CommandBuffer>) {
        self.take_shared();
        self.0
            .commands
            .extend(buffers.into_iter().map(PendingCommandBuffer::Buffer));
    }

    fn append(&mut self, commands: &mut Vec<PendingCommandBuffer>) {
        self.take_shared();
        self.0.commands.append(commands);
    }

    pub fn push_encoder(&mut self, encoder: CommandEncoder, name: impl Into<Cow<'static, str>>) {
        #[cfg(not(feature = "trace"))]
        let _ = name;

        self.take_shared();
        self.0.commands.push(PendingCommandBuffer::Encoder {
            encoder,
            #[cfg(feature = "trace")]
            name: name.into(),
        });
    }

    pub fn finish(&mut self) -> impl Iterator<Item = CommandBuffer> {
        #[cfg(feature = "trace")]
        let _finish_command_buffers_span = info_span!("finish_command_buffers").entered();

        self.take_shared();
        let commands = self.0.commands.drain(..);

        #[cfg(target_arch = "wasm32")]
        {
            finish_sequential(commands)
        }

        #[cfg(not(target_arch = "wasm32"))]
        {
            finish_parallel(commands)
        }
    }

    pub fn is_empty(&self) -> bool {
        self.0.commands.is_empty()
    }

    pub fn len(&self) -> usize {
        self.0.commands.len()
    }
}

/// Finishes pending command buffers sequentially, preserving their order.
///
/// Used on wasm, where wgpu command encoders and buffers are `!Send` and so
/// cannot be finished across task pool threads.
#[cfg(target_arch = "wasm32")]
fn finish_sequential(
    commands: impl Iterator<Item = PendingCommandBuffer>,
) -> impl Iterator<Item = CommandBuffer> {
    commands.into_iter().map(|command| match command {
        PendingCommandBuffer::Buffer(command_buffer) => command_buffer,
        PendingCommandBuffer::Encoder { encoder, .. } => encoder.finish(),
    })
}

/// Finishes pending command encoders in parallel on the [`ComputeTaskPool`],
/// then reassembles the command buffers in their original order.
#[cfg(not(target_arch = "wasm32"))]
fn finish_parallel(
    commands: impl Iterator<Item = PendingCommandBuffer>,
) -> impl Iterator<Item = CommandBuffer> {
    let mut command_buffers = Vec::with_capacity(commands.size_hint().0);
    let mut finished_encoders = ComputeTaskPool::get().scope(|scope| {
        for (index, command) in commands.into_iter().enumerate() {
            match command {
                PendingCommandBuffer::Buffer(command_buffer) => {
                    command_buffers.push((index, command_buffer));
                }
                PendingCommandBuffer::Encoder {
                    encoder,
                    #[cfg(feature = "trace")]
                    name,
                } => {
                    scope.spawn(async move {
                        #[cfg(feature = "trace")]
                        let _span =
                            info_span!("finish_command_buffer", system = name.as_ref()).entered();
                        (index, encoder.finish())
                    });
                }
            }
        }
    });

    command_buffers.append(&mut finished_encoders);
    command_buffers.sort_unstable_by_key(|(index, _)| *index);
    command_buffers
        .into_iter()
        .map(|(_, command_buffer)| command_buffer)
}

#[derive(Default)]
struct RenderContextStateInner {
    command_encoder: Option<CommandEncoder>,
    commands: Vec<PendingCommandBuffer>,
    render_device: Option<RenderDevice>,
    /// Medieval RPG patch: when this system began to record into the common encoder.
    shared_since: Option<Instant>,
}

impl RenderContextStateInner {
    fn flush_encoder(&mut self) {
        if let Some(encoder) = self.command_encoder.take() {
            self.commands.push(PendingCommandBuffer::Encoder {
                encoder,
                #[cfg(feature = "trace")]
                name: "RenderContextState::flush_encoder".into(),
            });
        }
    }
}

wgpu_wrapper!(struct WgpuRenderContextStateInner(RenderContextStateInner));

/// A resource that holds the current render context state, including command encoder and command buffers.
/// This is used internally by the [`RenderContext`] system parameter. Implements [`SystemBuffer`] to
/// append command buffers and unfinished encoders in topological system order. Pending encoders are
/// finished in parallel immediately before submission.
pub struct RenderContextState(WgpuRenderContextStateInner);

impl Default for RenderContextState {
    fn default() -> Self {
        Self(WgpuRenderContextStateInner::new(
            RenderContextStateInner::default(),
        ))
    }
}

impl RenderContextState {
    fn flush_encoder(&mut self) {
        self.0.flush_encoder();
    }

    /// Medieval RPG patch: takes the common encoder, if there is one, to go on recording into it.
    fn take_shared(&mut self) {
        if self.0.command_encoder.is_some() {
            return;
        }
        SHARED.with_borrow_mut(|shared| {
            if let Some(shared) = shared {
                self.0.command_encoder = shared.open.take();
                self.0.shared_since.get_or_insert_with(Instant::now);
            }
        });
    }

    /// Medieval RPG patch: gives everything recorded back, so that the next system goes on from here.
    fn give_shared(&mut self) {
        let Some(since) = self.0.shared_since.take() else {
            return;
        };
        SHARED.with_borrow_mut(|shared| {
            let Some(shared) = shared else { return };
            let spent = since.elapsed();
            shared.total += spent;
            shared.spent += spent;
            if !self.0.commands.is_empty() {
                shared.close();
                shared.done.append(&mut self.0.commands);
            }
            if let Some(encoder) = self.0.command_encoder.take() {
                shared.open = Some(encoder);
            }
            if shared.spent > shared.limit && !shared.keep {
                shared.close();
            }
        });
    }

    fn command_encoder(&mut self, label: &str) -> &mut CommandEncoder {
        self.take_shared();
        let render_device = self
            .0
            .render_device
            .clone()
            .expect("RenderDevice must be set before accessing command_encoder");

        self.0.command_encoder.get_or_insert_with(|| {
            render_device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some(label) })
        })
    }
}

impl SystemBuffer for RenderContextState {
    fn queue(&mut self, _system_meta: &SystemMeta, mut world: DeferredWorld) {
        #[cfg(feature = "trace")]
        let _span =
            info_span!("RenderContextState::apply", system = %_system_meta.name()).entered();

        let inner = &mut *self.0;

        inner.flush_encoder();

        #[cfg(feature = "trace")]
        for command in &mut inner.commands {
            if let PendingCommandBuffer::Encoder { name, .. } = command {
                *name = _system_meta.name().clone().into();
            }
        }

        if !inner.commands.is_empty() {
            let mut pending = world.resource_mut::<PendingCommandBuffers>();
            pending.append(&mut inner.commands);
        }

        inner.render_device = None;
    }
}

/// A system parameter that provides access to a command encoder and render device for issuing
/// rendering commands inside any system running beneath the root [`super::RenderGraph`] schedule in the
/// [`super::render_system`] system.
#[derive(SystemParam)]
pub struct RenderContext<'w, 's> {
    state: Deferred<'s, RenderContextState>,
    system_name: SystemName,
    render_device: Res<'w, RenderDevice>,
    diagnostics_recorder: Option<Res<'w, DiagnosticsRecorder>>,
}

impl<'w, 's> RenderContext<'w, 's> {
    fn ensure_device(&mut self) {
        if self.state.0.render_device.is_none() {
            self.state.0.render_device = Some(self.render_device.clone());
        }
    }

    /// Returns the render device associated with this render context.
    pub fn render_device(&self) -> &RenderDevice {
        &self.render_device
    }

    /// Returns the diagnostics recorder, if available.
    pub fn diagnostic_recorder(&self) -> Option<Res<'w, DiagnosticsRecorder>> {
        self.diagnostics_recorder.as_ref().map(Res::clone)
    }

    /// Returns the current command encoder, creating one if it does not already exist.
    pub fn command_encoder(&mut self) -> &mut CommandEncoder {
        self.ensure_device();
        self.state.command_encoder(self.system_name.as_str())
    }

    /// Medieval RPG patch: puts buffers that compute shaders have just written into the state in
    /// which draws use them: `indirect` as draw parameters, `read` as read-only storage.
    ///
    /// wgpu would do it anyway, but only at the first pass that uses a buffer, and there the GPU
    /// would wait for all the compute work recorded in between.
    pub fn prepare_for_draws<'a>(
        &mut self,
        indirect: impl Iterator<Item = &'a Buffer>,
        read: impl Iterator<Item = &'a Buffer>,
    ) {
        let to = |state| move |buffer: &'a Buffer| wgpu::BufferTransition { buffer: &**buffer, state };
        self.command_encoder().transition_resources(
            indirect
                .map(to(wgpu::BufferUses::INDIRECT))
                .chain(read.map(to(wgpu::BufferUses::STORAGE_READ_ONLY))),
            core::iter::empty(),
        );
    }

    /// Begins a tracked render pass with the given descriptor.
    pub fn begin_tracked_render_pass<'a>(
        &'a mut self,
        descriptor: RenderPassDescriptor<'_>,
    ) -> TrackedRenderPass<'a> {
        self.ensure_device();
        self.state.take_shared();

        let command_encoder = self.state.0.command_encoder.get_or_insert_with(|| {
            self.render_device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some(self.system_name.as_str()),
                })
        });

        let render_pass = command_encoder.begin_render_pass(&descriptor);
        TrackedRenderPass::new(&self.render_device, render_pass)
    }

    /// Adds a finished command buffer to be submitted later.
    pub fn add_command_buffer(&mut self, command_buffer: CommandBuffer) {
        self.state.take_shared();
        self.state.flush_encoder();
        self.state
            .0
            .commands
            .push(PendingCommandBuffer::Buffer(command_buffer));
    }
}

impl Drop for RenderContext<'_, '_> {
    fn drop(&mut self) {
        self.state.give_shared();
    }
}

/// A system parameter that can be used to explicitly flush pending command buffers to the render queue.
/// This is typically not necessary, as command buffers are automatically flushed at the end of each
/// render system. However, in some cases it may be useful to flush command buffers earlier.
#[derive(SystemParam)]
pub struct FlushCommands<'w> {
    pending: ResMut<'w, PendingCommandBuffers>,
    queue: Res<'w, super::RenderQueue>,
}

impl<'w> FlushCommands<'w> {
    /// Flushes all pending command buffers to the render queue.
    pub fn flush(&mut self) {
        let mut buffers = self.pending.finish().peekable();
        if buffers.peek().is_some() {
            self.queue.submit(buffers);
        }
    }
}

/// The entity corresponding to the current view being rendered.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq, Deref, DerefMut)]
pub struct CurrentView(pub Entity);

/// A query that fetches components for the entity corresponding to the current view being rendered,
/// as defined by the [`CurrentView`] resource, equivalent to `query.get(current_view.entity())`.
pub struct ViewQuery<'w, 's, D: QueryData, F: QueryFilter = ()> {
    entity: Entity,
    item: D::Item<'w, 's>,
    _filter: PhantomData<F>,
}

impl<'w, 's, D: QueryData, F: QueryFilter> ViewQuery<'w, 's, D, F> {
    #[inline]
    pub fn entity(&self) -> Entity {
        self.entity
    }

    #[inline]
    pub fn into_inner(self) -> D::Item<'w, 's> {
        self.item
    }
}

pub struct ViewQueryState<D: QueryData, F: QueryFilter> {
    resource_id: ComponentId,
    query_state: QueryState<D, F>,
}

// SAFETY: ViewQuery accesses the CurrentView resource (read) and query components.
// Access is properly registered in init_access.
unsafe impl<'a, D: QueryData + 'static, F: QueryFilter + 'static> SystemParam
    for ViewQuery<'a, '_, D, F>
{
    type State = ViewQueryState<D, F>;
    type Item<'w, 's> = ViewQuery<'w, 's, D, F>;

    fn init_state(world: &mut World) -> Self::State {
        ViewQueryState {
            resource_id: world
                .components_registrator()
                .register_component::<CurrentView>(),
            query_state: QueryState::new(world),
        }
    }

    fn init_access(
        state: &Self::State,
        system_meta: &mut SystemMeta,
        system_access: &mut SystemAccess,
        world: &mut World,
    ) {
        let component_access_set = system_access.require_shared_access::<Self>(system_meta);
        component_access_set.add_resource_read(state.resource_id);

        <Query<'_, '_, D, F> as SystemParam>::init_access(
            &state.query_state,
            system_meta,
            system_access,
            world,
        );
    }

    #[inline]
    unsafe fn get_param<'w, 's>(
        state: &'s mut Self::State,
        _system_meta: &SystemMeta,
        world: UnsafeWorldCell<'w>,
        _change_tick: Tick,
    ) -> Result<Self::Item<'w, 's>, SystemParamValidationError> {
        // SAFETY: We have registered resource read access in init_access
        let current_view = unsafe { world.get_resource::<CurrentView>() };

        let Some(current_view) = current_view else {
            return Err(SystemParamValidationError::skipped::<Self>(
                "CurrentView resource not present",
            ));
        };

        let entity = current_view.entity();

        // SAFETY: Query state access is properly registered in init_access.
        // The caller ensures the world matches the one used in init_state.
        let item = unsafe { state.query_state.get_unchecked(world, entity) }.map_err(|_| {
            SystemParamValidationError::skipped::<Self>("Current view entity does not match query")
        })?;

        Ok(ViewQuery {
            entity,
            item,
            _filter: PhantomData,
        })
    }
}

// SAFETY: ViewQuery with ReadOnlyQueryData only reads from the world.
unsafe impl<'w, 's, D: bevy_ecs::query::ReadOnlyQueryData + 'static, F: QueryFilter + 'static>
    bevy_ecs::system::ReadOnlySystemParam for ViewQuery<'w, 's, D, F>
{
}

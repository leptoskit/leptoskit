//! Declarative Render Graph (RDG) with dead-pass culling, transient GPU
//! texture aliasing, and optional hardware timestamp profiling.
//!
//! Each frame declares its logical render and compute passes together with the
//! transient textures they read and write. [`RenderGraph::compile`] validates
//! acyclicity, culls passes whose outputs never reach an exported target,
//! computes topological execution order, and aliases non-overlapping transient
//! textures onto the smallest physical pool of [`wgpu::Texture`]s.

use std::collections::HashMap;
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::AtomicU8;
use std::sync::atomic::Ordering;
use std::time::Duration;

/// Opaque handle to a transient texture declared inside a [`RenderGraph`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ResourceId(pub u32);

/// Descriptor of a transient 2D (or 2D-array) GPU texture managed by the graph.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TransientTextureDesc {
	/// Texture width in pixels (clamped to >= 1).
	pub width: u32,
	/// Texture height in pixels (clamped to >= 1).
	pub height: u32,
	/// Array layers (1 for regular 2D textures).
	pub array_layers: u32,
	/// Mip levels (1 for non-mipmapped targets).
	pub mip_level_count: u32,
	/// MSAA sample count (1 or 4).
	pub sample_count: u32,
	/// Pixel format.
	pub format: wgpu::TextureFormat,
	/// Required texture usages across all reading and writing passes.
	pub usage: wgpu::TextureUsages,
}

impl TransientTextureDesc {
	/// Creates a single-layer, single-mip, single-sampled 2D render/sample texture descriptor.
	#[must_use]
	pub const fn render_target(width: u32, height: u32, format: wgpu::TextureFormat) -> Self {
		Self {
			width,
			height,
			array_layers: 1,
			mip_level_count: 1,
			sample_count: 1,
			format,
			usage: wgpu::TextureUsages::RENDER_ATTACHMENT
				.union(wgpu::TextureUsages::TEXTURE_BINDING),
		}
	}

	/// Creates a storage + texture-binding compute target descriptor.
	#[must_use]
	pub const fn compute_target(width: u32, height: u32, format: wgpu::TextureFormat) -> Self {
		Self {
			width,
			height,
			array_layers: 1,
			mip_level_count: 1,
			sample_count: 1,
			format,
			usage: wgpu::TextureUsages::STORAGE_BINDING
				.union(wgpu::TextureUsages::TEXTURE_BINDING)
				.union(wgpu::TextureUsages::RENDER_ATTACHMENT),
		}
	}

	/// Roughly how much memory the texture takes. Mip levels after the first
	/// are left out: they add a third at most.
	fn bytes(&self) -> u64 {
		self.format
			.theoretical_memory_footprint(wgpu::Extent3d {
				width: self.width,
				height: self.height,
				depth_or_array_layers: self.array_layers,
			})
			.saturating_mul(u64::from(self.sample_count))
	}

	fn normalized(self) -> Self {
		Self {
			width: self.width.max(1),
			height: self.height.max(1),
			array_layers: self.array_layers.max(1),
			mip_level_count: self.mip_level_count.max(1),
			sample_count: self.sample_count.max(1),
			format: self.format,
			usage: self.usage,
		}
	}
}

/// Logical pass kind recorded in a [`RenderGraph`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PassKind {
	/// Graphics render pass.
	Render,
	/// Compute dispatch pass.
	Compute,
	/// Copy / transfer pass.
	Transfer,
}

/// Errors produced when compiling an invalid [`RenderGraph`].
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum GraphError {
	/// Pass dependencies contain a directed cycle.
	#[error("render graph contains a dependency cycle involving pass `{0}`")]
	Cycle(String),
	/// A pass referenced a [`ResourceId`] that does not exist in the graph.
	#[error("render graph pass `{pass}` references unknown resource {resource:?}")]
	UnknownResource {
		/// Name of the offending pass.
		pass: String,
		/// Unknown resource handle.
		resource: ResourceId,
	},
}

struct ResourceDecl {
	_name: String,
	desc: TransientTextureDesc,
	exported: bool,
}

struct PassDecl {
	name: String,
	kind: PassKind,
	reads: Vec<ResourceId>,
	writes: Vec<ResourceId>,
	has_side_effects: bool,
}

/// Compiled execution plan produced by [`RenderGraph::compile`].
#[derive(Clone, Debug)]
pub struct CompiledGraph {
	/// Indices of live passes in topological execution order.
	pub execution_order: Vec<usize>,
	/// Names of live passes in execution order.
	pub pass_names: Vec<String>,
	/// Kinds of live passes in execution order.
	pub pass_kinds: Vec<PassKind>,
	/// Number of declared passes culled because nothing depended on their outputs.
	pub culled_passes: usize,
	/// Physical slot index assigned to each live [`ResourceId`].
	pub resource_slots: HashMap<ResourceId, usize>,
	/// Descriptor for each physical texture slot after aliasing.
	pub physical_slots: Vec<TransientTextureDesc>,
}

impl CompiledGraph {
	/// Number of distinct physical GPU textures needed after lifetime aliasing.
	#[must_use]
	pub fn physical_texture_count(&self) -> usize {
		self.physical_slots.len()
	}

	/// Number of logical resources mapped into physical texture slots.
	#[must_use]
	pub fn logical_resource_count(&self) -> usize {
		self.resource_slots.len()
	}
}

/// Declarative per-frame render graph builder.
#[derive(Default)]
pub struct RenderGraph {
	resources: Vec<ResourceDecl>,
	passes: Vec<PassDecl>,
}

impl RenderGraph {
	/// Creates an empty render graph.
	#[must_use]
	pub fn new() -> Self {
		Self::default()
	}

	/// Declares a transient GPU texture resource.
	pub fn declare_texture(
		&mut self,
		name: impl Into<String>,
		desc: TransientTextureDesc,
	) -> ResourceId {
		let id = ResourceId(self.resources.len() as u32);
		self.resources.push(ResourceDecl {
			_name: name.into(),
			desc: desc.normalized(),
			exported: false,
		});
		id
	}

	/// Marks `resource` as an external/exported sink so passes contributing to
	/// it are preserved during dead-pass culling.
	pub fn export(&mut self, resource: ResourceId) {
		if let Some(decl) = self.resources.get_mut(resource.0 as usize) {
			decl.exported = true;
		}
	}

	/// Adds a logical pass reading `reads` and writing `writes`.
	///
	/// Set `has_side_effects = true` for passes writing directly to the external
	/// swapchain/backbuffer or updating persistent temporal history.
	pub fn add_pass(
		&mut self,
		name: impl Into<String>,
		kind: PassKind,
		reads: &[ResourceId],
		writes: &[ResourceId],
		has_side_effects: bool,
	) -> usize {
		let index = self.passes.len();
		self.passes.push(PassDecl {
			name: name.into(),
			kind,
			reads: reads.to_vec(),
			writes: writes.to_vec(),
			has_side_effects,
		});
		index
	}

	/// Validates dependencies, culls dead passes, topologically sorts live
	/// passes, and aliases transient textures with non-overlapping lifetimes.
	pub fn compile(&self) -> Result<CompiledGraph, GraphError> {
		let pass_count = self.passes.len();
		let res_count = self.resources.len();

		for pass in &self.passes {
			for &res in pass.reads.iter().chain(pass.writes.iter()) {
				if (res.0 as usize) >= res_count {
					return Err(GraphError::UnknownResource {
						pass: pass.name.clone(),
						resource: res,
					});
				}
			}
		}

		let (edges, reverse_edges) = self.build_dependencies(pass_count, res_count);
		let (execution_order, live_count) = self.cull_and_toposort(&edges, &reverse_edges)?;
		let (resource_slots, physical_slots) = self.alias_resources(&execution_order, res_count);

		let pass_names = execution_order
			.iter()
			.map(|&idx| self.passes[idx].name.clone())
			.collect();
		let pass_kinds = execution_order
			.iter()
			.map(|&idx| self.passes[idx].kind)
			.collect();

		Ok(CompiledGraph {
			execution_order,
			pass_names,
			pass_kinds,
			culled_passes: pass_count.saturating_sub(live_count),
			resource_slots,
			physical_slots,
		})
	}

	fn build_dependencies(
		&self,
		pass_count: usize,
		res_count: usize,
	) -> (Vec<Vec<usize>>, Vec<Vec<usize>>) {
		let mut last_writer: Vec<Option<usize>> = vec![None; res_count];
		let mut edges: Vec<Vec<usize>> = vec![Vec::new(); pass_count];
		let mut reverse_edges: Vec<Vec<usize>> = vec![Vec::new(); pass_count];

		for (idx, pass) in self.passes.iter().enumerate() {
			for &read in &pass.reads {
				if let Some(writer) = last_writer[read.0 as usize]
					&& writer != idx
					&& !edges[writer].contains(&idx)
				{
					edges[writer].push(idx);
					reverse_edges[idx].push(writer);
				}
			}

			for &write in &pass.writes {
				if let Some(prev_writer) = last_writer[write.0 as usize]
					&& prev_writer != idx
					&& !edges[prev_writer].contains(&idx)
				{
					edges[prev_writer].push(idx);
					reverse_edges[idx].push(prev_writer);
				}
				last_writer[write.0 as usize] = Some(idx);
			}
		}

		(edges, reverse_edges)
	}

	fn cull_and_toposort(
		&self,
		edges: &[Vec<usize>],
		reverse_edges: &[Vec<usize>],
	) -> Result<(Vec<usize>, usize), GraphError> {
		let pass_count = self.passes.len();
		let mut live = vec![false; pass_count];
		let mut queue = VecDeque::new();

		for (idx, pass) in self.passes.iter().enumerate() {
			let writes_export = pass
				.writes
				.iter()
				.any(|res| self.resources[res.0 as usize].exported);

			if pass.has_side_effects || writes_export {
				live[idx] = true;
				queue.push_back(idx);
			}
		}

		while let Some(node) = queue.pop_front() {
			for &dep in &reverse_edges[node] {
				if !live[dep] {
					live[dep] = true;
					queue.push_back(dep);
				}
			}
		}

		let mut live_indegree = vec![0_usize; pass_count];

		for (u, outs) in edges.iter().enumerate() {
			if !live[u] {
				continue;
			}

			for &v in outs {
				if live[v] {
					live_indegree[v] += 1;
				}
			}
		}

		let mut ready = VecDeque::new();

		for (idx, &is_live) in live.iter().enumerate() {
			if is_live && live_indegree[idx] == 0 {
				ready.push_back(idx);
			}
		}

		let mut execution_order = Vec::new();

		while let Some(u) = ready.pop_front() {
			execution_order.push(u);

			for &v in &edges[u] {
				if !live[v] {
					continue;
				}

				live_indegree[v] -= 1;

				if live_indegree[v] == 0 {
					ready.push_back(v);
				}
			}
		}

		let live_count = live.iter().filter(|&&x| x).count();

		if execution_order.len() != live_count {
			let culprit = (0..pass_count)
				.find(|&i| live[i] && live_indegree[i] > 0)
				.map_or_else(|| "unknown".to_string(), |i| self.passes[i].name.clone());

			return Err(GraphError::Cycle(culprit));
		}

		Ok((execution_order, live_count))
	}

	fn alias_resources(
		&self,
		execution_order: &[usize],
		res_count: usize,
	) -> (HashMap<ResourceId, usize>, Vec<TransientTextureDesc>) {
		let mut lifetimes: Vec<Option<(usize, usize)>> = vec![None; res_count];

		for (step, &pass_idx) in execution_order.iter().enumerate() {
			let pass = &self.passes[pass_idx];

			for &res in pass.reads.iter().chain(pass.writes.iter()) {
				let entry = &mut lifetimes[res.0 as usize];

				match entry {
					Some((first, last)) => {
						*first = (*first).min(step);
						*last = (*last).max(step);
					}
					None => *entry = Some((step, step)),
				}
			}
		}

		let mut physical_slots: Vec<TransientTextureDesc> = Vec::new();
		let mut slot_last_use: Vec<usize> = Vec::new();
		let mut resource_slots = HashMap::new();

		let mut active_resources: Vec<(usize, usize, ResourceId)> = lifetimes
			.iter()
			.enumerate()
			.filter_map(|(i, span)| span.map(|(start, end)| (start, end, ResourceId(i as u32))))
			.collect();
		active_resources.sort_by_key(|&(start, end, id)| (start, end, id.0));

		for (start, end, res_id) in active_resources {
			let decl = &self.resources[res_id.0 as usize];
			let reusable_slot = (!decl.exported)
				.then(|| {
					physical_slots
						.iter()
						.enumerate()
						.find(|&(slot_idx, slot_desc)| {
							*slot_desc == decl.desc && slot_last_use[slot_idx] < start
						})
						.map(|(slot_idx, _)| slot_idx)
				})
				.flatten();

			let slot = if let Some(slot) = reusable_slot {
				slot_last_use[slot] = end;
				slot
			} else {
				let slot = physical_slots.len();
				physical_slots.push(decl.desc);

				slot_last_use.push(if decl.exported { usize::MAX } else { end });
				slot
			};

			resource_slots.insert(res_id, slot);
		}

		(resource_slots, physical_slots)
	}
}

struct PooledTexture {
	desc: TransientTextureDesc,
	texture: wgpu::Texture,
	view: wgpu::TextureView,
	last_used_frame: u64,
	/// What every texture of that frame held together.
	frame_bytes: u64,
}

/// Persistent physical GPU texture pool reused across frames to avoid
/// per-frame `create_texture` churn while honoring [`CompiledGraph`] aliasing.
#[derive(Default)]
pub struct TransientTexturePool {
	textures: Vec<PooledTexture>,
	frame: u64,
}

impl TransientTexturePool {
	/// What textures the frame in hand does not use may hold together, unless
	/// frames are bigger than that.
	const IDLE_BYTES: u64 = 64 << 20;
	/// How many of the biggest recent frame they may hold instead. Two let one
	/// renderer draw three views of different sizes in turn.
	const IDLE_FRAMES: u64 = 2;

	/// Creates an empty pool.
	#[must_use]
	pub fn new() -> Self {
		Self::default()
	}

	/// Realizes the physical slots of `compiled`, reusing cached GPU textures
	/// of matching descriptors.
	///
	/// Textures the frame does not use are kept for the views and sizes that
	/// come round again, up to 64 MiB or twice what the biggest recent frame
	/// used. A picture that changes size on every frame therefore costs a few
	/// pictures of memory, not one for each size.
	pub fn realize(&mut self, device: &wgpu::Device, compiled: &CompiledGraph) -> Vec<usize> {
		self.frame = self.frame.wrapping_add(1);
		let mut assigned = vec![false; self.textures.len()];
		let mut slot_to_pool = Vec::with_capacity(compiled.physical_slots.len());

		for &desc in &compiled.physical_slots {
			if let Some(pool_idx) = self
				.textures
				.iter()
				.enumerate()
				.find(|&(i, entry)| !assigned[i] && entry.desc == desc)
				.map(|(i, _)| i)
			{
				assigned[pool_idx] = true;
				self.textures[pool_idx].last_used_frame = self.frame;
				slot_to_pool.push(pool_idx);
			} else {
				let texture = device.create_texture(&wgpu::TextureDescriptor {
					label: Some("leptoskit_3d rdg transient"),
					size: wgpu::Extent3d {
						width: desc.width,
						height: desc.height,
						depth_or_array_layers: desc.array_layers,
					},
					mip_level_count: desc.mip_level_count,
					sample_count: desc.sample_count,
					dimension: wgpu::TextureDimension::D2,
					format: desc.format,
					usage: desc.usage,
					view_formats: &[],
				});

				let dimension = if desc.array_layers > 1 {
					Some(wgpu::TextureViewDimension::D2Array)
				} else {
					Some(wgpu::TextureViewDimension::D2)
				};

				let view = texture.create_view(&wgpu::TextureViewDescriptor {
					dimension,
					..wgpu::TextureViewDescriptor::default()
				});
				let pool_idx = self.textures.len();
				self.textures.push(PooledTexture {
					desc,
					texture,
					view,
					last_used_frame: self.frame,
					frame_bytes: 0,
				});
				assigned.push(true);
				slot_to_pool.push(pool_idx);
			}
		}

		self.evict(&mut slot_to_pool);
		slot_to_pool
	}

	/// Advances eviction accounting for a cached graph when idle pool textures remain.
	pub fn tick_cached(&mut self, slot_to_pool: &mut [usize]) {
		if self.textures.len() <= slot_to_pool.len() {
			return;
		}

		self.frame = self.frame.wrapping_add(1);

		for &pool_idx in &*slot_to_pool {
			self.textures[pool_idx].last_used_frame = self.frame;
		}

		self.evict(slot_to_pool);
	}

	/// Drops the longest unused textures while the idle ones hold too much, and
	/// those untouched for 60 frames once more than a few are idle.
	fn evict(&mut self, slot_to_pool: &mut [usize]) {
		let frame = self.frame;
		let used: u64 = slot_to_pool
			.iter()
			.map(|index| self.textures[*index].desc.bytes())
			.sum();

		for index in &*slot_to_pool {
			self.textures[*index].frame_bytes = used;
		}

		let biggest = self.textures.iter().map(|entry| entry.frame_bytes).max();
		let limit = biggest
			.unwrap_or(0)
			.saturating_mul(Self::IDLE_FRAMES)
			.max(Self::IDLE_BYTES);
		let held: u64 = self.textures.iter().map(|entry| entry.desc.bytes()).sum();
		let crowded = self.textures.len() > slot_to_pool.len() + 8;

		if held - used <= limit && !crowded {
			return;
		}

		let mut idle: Vec<usize> = (0..self.textures.len())
			.filter(|index| self.textures[*index].last_used_frame != frame)
			.collect();
		idle.sort_unstable_by_key(|index| std::cmp::Reverse(self.textures[*index].last_used_frame));
		let mut keep = vec![true; self.textures.len()];
		let mut idle_bytes = 0;

		for index in idle {
			let entry = &self.textures[index];
			idle_bytes += entry.desc.bytes();
			keep[index] = idle_bytes <= limit
				&& !(crowded && frame.saturating_sub(entry.last_used_frame) > 60);
		}

		let mut kept = Vec::with_capacity(self.textures.len());
		let mut moved = vec![usize::MAX; self.textures.len()];

		for (index, entry) in self.textures.drain(..).enumerate() {
			if keep[index] {
				moved[index] = kept.len();
				kept.push(entry);
			}
		}

		self.textures = kept;

		for index in slot_to_pool {
			*index = moved[*index];
		}
	}

	/// Returns the [`wgpu::Texture`] backing a realized pool index.
	#[must_use]
	pub fn texture(&self, pool_idx: usize) -> &wgpu::Texture {
		&self.textures[pool_idx].texture
	}

	/// Returns the [`wgpu::TextureView`] backing a realized pool index.
	#[must_use]
	pub fn view(&self, pool_idx: usize) -> &wgpu::TextureView {
		&self.textures[pool_idx].view
	}

	/// Total textures currently retained in the pool.
	#[must_use]
	pub fn len(&self) -> usize {
		self.textures.len()
	}

	/// Whether the pool holds no cached textures.
	#[must_use]
	pub fn is_empty(&self) -> bool {
		self.textures.is_empty()
	}
}

/// One GPU pass timing record collected from hardware timestamp queries.
#[derive(Clone, Debug, PartialEq)]
pub struct PassTiming {
	/// Pass name.
	pub name: String,
	/// Pass kind.
	pub kind: PassKind,
	/// Measured GPU duration in milliseconds.
	pub duration_ms: f64,
}

/// Summary of the most recently compiled render graph and optional GPU timings.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FrameProfile {
	/// Ordered live passes executed in the frame.
	pub pass_names: Vec<String>,
	/// Passes culled as dead.
	pub culled_passes: usize,
	/// Logical transient textures declared.
	pub logical_textures: usize,
	/// Physical GPU textures allocated after aliasing.
	pub physical_textures: usize,
	/// Hardware GPU timestamp timings per pass (empty when `TIMESTAMP_QUERY` is unavailable).
	pub gpu_timings: Vec<PassTiming>,
}

/// Hardware GPU timestamp query pool for profiling render-graph passes when
/// `wgpu::Features::TIMESTAMP_QUERY` is enabled.
pub struct GpuTimestampProfiler {
	query_set: wgpu::QuerySet,
	resolve_buffer: wgpu::Buffer,
	readback_buffer: wgpu::Buffer,
	max_passes: u32,
	#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
	timestamp_period_ns: f32,
	recorded: Vec<(String, PassKind, u32)>,
	/// Earlier frames whose timestamps come back without a wait.
	deferred: Vec<DeferredFrame>,
	/// Where the frame being recorded writes its own.
	target: Target,
}

/// How long the GPU took over one frame, and which one it was.
///
/// Measurements come back later than their frames and not for every one, so a
/// value read on each frame repeats. Count it only when [`Self::frame`] is new.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GpuFrameTime {
	/// The number of the frame that was measured. The first frame is 1.
	pub frame: u64,
	/// From its first pass starting to its last one ending.
	pub duration: Duration,
}

/// What the GPU measured for one frame.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct GpuFrameTiming {
	pub passes: Vec<PassTiming>,
	/// From the first pass starting to the last one ending. Tile-based GPUs
	/// overlap passes, so this is less than their sum.
	pub duration: Duration,
}

/// One frame's timestamps on their way to the CPU.
struct DeferredFrame {
	query_set: wgpu::QuerySet,
	resolve_buffer: wgpu::Buffer,
	readback_buffer: wgpu::Buffer,
	recorded: Vec<(String, PassKind, u32)>,
	frame: u64,
	state: Arc<AtomicU8>,
}

/// No frame is using the slot.
const SLOT_FREE: u8 = 0;
/// The GPU has yet to finish the slot's frame.
const SLOT_RUNNING: u8 = 1;
/// The frame is finished and its timestamps are final.
const SLOT_FINISHED: u8 = 2;
/// Commands that copy the timestamps out are recorded and not yet submitted.
const SLOT_COPYING: u8 = 3;
/// The GPU has yet to hand the copy over.
const SLOT_MAPPING: u8 = 4;
/// The copy is mapped and ready to read.
const SLOT_READY: u8 = 5;
/// The device could not map the copy, and will not map another.
const SLOT_FAILED: u8 = 6;

/// Where the frame being recorded writes its timestamps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Target {
	/// The query set [`GpuTimestampProfiler::readback_sync`] waits for.
	Blocking,
	/// A slot of [`GpuTimestampProfiler::deferred`].
	Deferred(usize),
	/// Nowhere: every slot is in use.
	Nothing,
}

impl DeferredFrame {
	fn new(device: &wgpu::Device, max_passes: u32) -> Self {
		let (query_set, resolve_buffer, readback_buffer) = timestamp_storage(device, max_passes);
		Self {
			query_set,
			resolve_buffer,
			readback_buffer,
			recorded: Vec::new(),
			frame: 0,
			state: Arc::new(AtomicU8::new(SLOT_FREE)),
		}
	}
}

/// A query set for `max_passes` passes, and the two buffers its timestamps go
/// through to reach the CPU.
fn timestamp_storage(
	device: &wgpu::Device,
	max_passes: u32,
) -> (wgpu::QuerySet, wgpu::Buffer, wgpu::Buffer) {
	let query_count = max_passes * 2;
	let query_set = device.create_query_set(&wgpu::QuerySetDescriptor {
		label: Some("leptoskit_3d rdg timestamps"),
		ty: wgpu::QueryType::Timestamp,
		count: query_count,
	});
	let byte_len = u64::from(query_count) * 8;
	let resolve_buffer = device.create_buffer(&wgpu::BufferDescriptor {
		label: Some("leptoskit_3d rdg timestamp resolve"),
		size: byte_len,
		usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
		mapped_at_creation: false,
	});
	let readback_buffer = device.create_buffer(&wgpu::BufferDescriptor {
		label: Some("leptoskit_3d rdg timestamp readback"),
		size: byte_len,
		usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
		mapped_at_creation: false,
	});
	(query_set, resolve_buffer, readback_buffer)
}

impl GpuTimestampProfiler {
	/// Maximum passes profiled per frame.
	pub const MAX_PASSES: u32 = 32;
	/// Frames whose timestamps can be on their way back at once. A frame past
	/// them goes unmeasured rather than waiting.
	const MAX_DEFERRED: usize = 4;

	/// Creates a profiler if `device` supports `TIMESTAMP_QUERY`, or returns `None`.
	#[must_use]
	pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Option<Self> {
		if !device.features().contains(wgpu::Features::TIMESTAMP_QUERY) {
			return None;
		}

		let max_passes = Self::MAX_PASSES;
		let (query_set, resolve_buffer, readback_buffer) = timestamp_storage(device, max_passes);

		Some(Self {
			query_set,
			resolve_buffer,
			readback_buffer,
			max_passes,
			timestamp_period_ns: queue.get_timestamp_period(),
			recorded: Vec::with_capacity(max_passes as usize),
			deferred: Vec::new(),
			target: Target::Blocking,
		})
	}

	/// Resets recorded pass slots for a new frame.
	pub fn begin_frame(&mut self) {
		self.recorded.clear();
		self.target = Target::Blocking;
	}

	/// The query set the frame being recorded writes to, and the slot in it for
	/// a pass called `name`.
	fn record(&mut self, name: String, kind: PassKind) -> Option<(&wgpu::QuerySet, u32)> {
		let slot = self.recorded.len() as u32;
		let query_set = match self.target {
			_ if slot >= self.max_passes => return None,
			Target::Blocking => &self.query_set,
			Target::Deferred(index) => &self.deferred[index].query_set,
			Target::Nothing => return None,
		};
		self.recorded.push((name, kind, slot));
		Some((query_set, slot))
	}

	/// Allocates a `(begin, end)` timestamp query pair for a render pass.
	pub fn render_pass_timestamps(
		&mut self,
		name: impl Into<String>,
	) -> Option<wgpu::RenderPassTimestampWrites<'_>> {
		let (query_set, slot) = self.record(name.into(), PassKind::Render)?;
		Some(wgpu::RenderPassTimestampWrites {
			query_set,
			beginning_of_pass_write_index: Some(slot * 2),
			end_of_pass_write_index: Some(slot * 2 + 1),
		})
	}

	/// Allocates a `(begin, end)` timestamp query pair for a compute pass.
	pub fn compute_pass_timestamps(
		&mut self,
		name: impl Into<String>,
	) -> Option<wgpu::ComputePassTimestampWrites<'_>> {
		let (query_set, slot) = self.record(name.into(), PassKind::Compute)?;
		Some(wgpu::ComputePassTimestampWrites {
			query_set,
			beginning_of_pass_write_index: Some(slot * 2),
			end_of_pass_write_index: Some(slot * 2 + 1),
		})
	}

	/// Resolves all recorded timestamps into the readback buffer. Submit it
	/// once the GPU has finished the frame: recorded beside the frame, it can
	/// run before the last pass ends and miss its timestamp.
	pub fn resolve(&self, encoder: &mut wgpu::CommandEncoder) {
		if self.recorded.is_empty() {
			return;
		}

		let count = (self.recorded.len() as u32) * 2;
		encoder.resolve_query_set(&self.query_set, 0..count, &self.resolve_buffer, 0);
		encoder.copy_buffer_to_buffer(
			&self.resolve_buffer,
			0,
			&self.readback_buffer,
			0,
			u64::from(count) * 8,
		);
	}

	/// Starts a frame whose timestamps come back later, through
	/// [`Self::collect`]. A frame that finds every slot still in use is not
	/// measured.
	pub(crate) fn begin_deferred(&mut self, device: &wgpu::Device, frame: u64) {
		self.begin_frame();
		let free = self
			.deferred
			.iter()
			.position(|slot| slot.state.load(Ordering::Acquire) == SLOT_FREE);
		self.target = match free {
			Some(index) => Target::Deferred(index),
			None if self.deferred.len() < Self::MAX_DEFERRED => {
				self.deferred
					.push(DeferredFrame::new(device, self.max_passes));
				Target::Deferred(self.deferred.len() - 1)
			}
			None => Target::Nothing,
		};

		if let Target::Deferred(index) = self.target {
			self.deferred[index].frame = frame;
		}
	}

	/// Copies out the timestamps of earlier frames the GPU has finished.
	///
	/// This frame's own are not among them. A copy may run beside the pass
	/// before it, since nothing tells the GPU that it reads what the pass
	/// writes, and Metal then misses the end of the frame's last pass.
	pub(crate) fn resolve_finished(&mut self, encoder: &mut wgpu::CommandEncoder) {
		for slot in &self.deferred {
			if slot.state.load(Ordering::Acquire) == SLOT_FINISHED {
				let count = slot.recorded.len() as u32 * 2;
				encoder.resolve_query_set(&slot.query_set, 0..count, &slot.resolve_buffer, 0);
				encoder.copy_buffer_to_buffer(
					&slot.resolve_buffer,
					0,
					&slot.readback_buffer,
					0,
					u64::from(count) * 8,
				);
				slot.state.store(SLOT_COPYING, Ordering::Release);
			}
		}
	}

	/// Follows what the commands just submitted started: this frame's passes,
	/// and the copies [`Self::resolve_finished`] recorded.
	pub(crate) fn submitted(&mut self, queue: &wgpu::Queue) {
		for slot in &self.deferred {
			if slot.state.load(Ordering::Acquire) == SLOT_COPYING {
				slot.state.store(SLOT_MAPPING, Ordering::Release);
				let state = Arc::clone(&slot.state);
				let bytes = (slot.recorded.len() * 16) as u64;
				slot.readback_buffer
					.map_async(wgpu::MapMode::Read, 0..bytes, move |result| {
						let next = if result.is_ok() {
							SLOT_READY
						} else {
							SLOT_FAILED
						};
						state.store(next, Ordering::Release);
					});
			}
		}

		if let Target::Deferred(index) = self.target
			&& !self.recorded.is_empty()
		{
			let slot = &mut self.deferred[index];
			slot.recorded.clone_from(&self.recorded);
			slot.state.store(SLOT_RUNNING, Ordering::Release);
			let state = Arc::clone(&slot.state);
			queue.on_submitted_work_done(move || state.store(SLOT_FINISHED, Ordering::Release));
		}

		self.target = Target::Blocking;
	}

	/// Takes the newest measurement that has arrived, never waiting for one, and
	/// the number [`Self::begin_deferred`] was given for its frame.
	pub(crate) fn collect(&mut self) -> Option<(u64, GpuFrameTiming)> {
		let period = self.timestamp_period_ns;
		let mut newest: Option<(u64, GpuFrameTiming)> = None;

		for slot in &self.deferred {
			if slot.state.load(Ordering::Acquire) != SLOT_READY {
				continue;
			}

			let bytes = (slot.recorded.len() * 16) as u64;

			if let Ok(mapped) = slot.readback_buffer.get_mapped_range(0..bytes)
				&& newest.as_ref().is_none_or(|(frame, _)| *frame < slot.frame)
			{
				newest = Some((slot.frame, frame_timing(&mapped, &slot.recorded, period)));
			}

			slot.readback_buffer.unmap();
			slot.state.store(SLOT_FREE, Ordering::Release);
		}

		newest
	}

	/// Synchronously reads back GPU pass timings after queue submission (native only).
	#[cfg(not(target_arch = "wasm32"))]
	pub fn readback_sync(&self, device: &wgpu::Device) -> Vec<PassTiming> {
		if self.recorded.is_empty() {
			return Vec::new();
		}

		let byte_len = (self.recorded.len() * 2 * 8) as u64;
		let (tx, rx) = std::sync::mpsc::channel();
		self.readback_buffer
			.map_async(wgpu::MapMode::Read, 0..byte_len, move |res| {
				let _ = tx.send(res);
			});
		let _ = device.poll(wgpu::PollType::wait_indefinitely());

		if rx.recv().ok().and_then(Result::ok).is_none() {
			return Vec::new();
		}

		let Ok(mapped) = self.readback_buffer.get_mapped_range(0..byte_len) else {
			self.readback_buffer.unmap();

			return Vec::new();
		};
		let timing = frame_timing(&mapped, &self.recorded, self.timestamp_period_ns);

		drop(mapped);
		self.readback_buffer.unmap();
		timing.passes
	}
}

/// Reads the `(begin, end)` tick pairs the passes in `recorded` wrote.
fn frame_timing(
	ticks: &[u8],
	recorded: &[(String, PassKind, u32)],
	period_ns: f32,
) -> GpuFrameTiming {
	let tick = |at: usize| {
		ticks
			.get(at..at + 8)
			.and_then(|bytes| bytes.try_into().ok())
			.map_or(0, u64::from_le_bytes)
	};
	let period_ns = f64::from(period_ns);
	let mut span: Option<(u64, u64)> = None;
	let passes = recorded
		.iter()
		.map(|(name, kind, slot)| {
			let base = (*slot as usize) * 16;
			let (start, end) = (tick(base), tick(base + 8));

			// A pass the driver did not time reports zero for either end.
			if start > 0 && end >= start {
				let (first, last) = span.unwrap_or((start, end));
				span = Some((first.min(start), last.max(end)));
			}

			PassTiming {
				name: name.clone(),
				kind: *kind,
				duration_ms: end.saturating_sub(start) as f64 * period_ns * 1.0e-6,
			}
		})
		.collect();
	let elapsed = span.map_or(0, |(first, last)| last - first);

	GpuFrameTiming {
		passes,
		duration: Duration::from_secs_f64(elapsed as f64 * period_ns * 1.0e-9),
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_frame_lasts_from_its_first_pass_to_its_last_not_their_sum() {
		let recorded = [
			("cull".to_owned(), PassKind::Compute, 0),
			("scene".to_owned(), PassKind::Render, 1),
			("untimed".to_owned(), PassKind::Render, 2),
		];
		let ticks: Vec<u8> = [1_000_u64, 3_000, 2_000, 6_000, 0, 0]
			.iter()
			.flat_map(|tick| tick.to_le_bytes())
			.collect();
		let timing = frame_timing(&ticks, &recorded, 1_000.0);

		assert_eq!(timing.duration, Duration::from_millis(5));
		assert_eq!(timing.passes.len(), 3);
		assert!((timing.passes[0].duration_ms - 2.0).abs() < 1.0e-9);
		assert!((timing.passes[1].duration_ms - 4.0).abs() < 1.0e-9);
		assert!(timing.passes[2].duration_ms.abs() < 1.0e-9);
		assert_eq!(
			frame_timing(&[], &recorded, 1.0).duration,
			Duration::ZERO,
			"a buffer that came back short measures nothing"
		);
	}

	#[test]
	fn culls_dead_passes_and_aliases_non_overlapping_transients() {
		let mut graph = RenderGraph::new();
		let hdr_desc =
			TransientTextureDesc::render_target(512, 512, wgpu::TextureFormat::Rgba16Float);
		let a = graph.declare_texture("hdr_scene", hdr_desc);
		let b = graph.declare_texture("bloom_tmp", hdr_desc);
		let c = graph.declare_texture("post_tmp", hdr_desc);
		let dead_tex = graph.declare_texture("unused", hdr_desc);

		graph.add_pass("scene", PassKind::Render, &[], &[a], false);
		graph.add_pass("unused_pass", PassKind::Compute, &[a], &[dead_tex], false);
		graph.add_pass("bloom", PassKind::Render, &[a], &[b], false);
		graph.add_pass("grade", PassKind::Render, &[b], &[c], false);
		graph.add_pass("present", PassKind::Render, &[c], &[], true);

		let compiled = graph.compile().expect("valid DAG");
		assert_eq!(compiled.culled_passes, 1);
		assert_eq!(
			compiled.pass_names,
			vec!["scene", "bloom", "grade", "present"]
		);
		// `a` is live during [0..=1], `b` during [1..=2], `c` during [2..=3].
		// `a` and `c` do not overlap, so 3 logical textures alias into 2 physical slots!
		assert_eq!(compiled.logical_resource_count(), 3);
		assert_eq!(compiled.physical_texture_count(), 2);
		assert_eq!(compiled.resource_slots[&a], compiled.resource_slots[&c]);
		assert_ne!(compiled.resource_slots[&a], compiled.resource_slots[&b]);
	}

	/// A frame that draws one HDR picture of `width` by `height`.
	#[cfg(not(target_arch = "wasm32"))]
	fn picture(width: u32, height: u32) -> CompiledGraph {
		let mut graph = RenderGraph::new();
		let desc =
			TransientTextureDesc::render_target(width, height, wgpu::TextureFormat::Rgba16Float);
		let hdr = graph.declare_texture("hdr", desc);
		graph.add_pass("scene", PassKind::Render, &[], &[hdr], true);
		graph.compile().unwrap()
	}

	/// Tests that need a GPU pass without one, as the renderer's do.
	#[cfg(not(target_arch = "wasm32"))]
	fn device() -> Option<crate::Gpu> {
		match crate::Gpu::headless() {
			Ok(gpu) => Some(gpu),
			Err(error) if error.is_unavailable() => None,
			Err(error) => panic!("{error}"),
		}
	}

	/// How many bytes a pool's textures hold, at eight to an HDR pixel.
	#[cfg(not(target_arch = "wasm32"))]
	fn held(pool: &TransientTexturePool) -> u64 {
		let pixels =
			|texture: &wgpu::Texture| u64::from(texture.width()) * u64::from(texture.height());
		pool.textures
			.iter()
			.map(|entry| pixels(&entry.texture) * 8)
			.sum()
	}

	#[cfg(not(target_arch = "wasm32"))]
	#[test]
	fn pictures_that_change_size_every_frame_do_not_pile_up() {
		let Some(gpu) = device() else { return };
		let mut pool = TransientTexturePool::new();
		let mut most = 0;

		for step in 0..61 {
			let slots = pool.realize(gpu.device(), &picture(2560 - step * 16, 1440 - step * 9));
			assert_eq!(pool.texture(slots[0]).width(), 2560 - step * 16);
			most = most.max(held(&pool));
		}

		let one = 2560 * 1440 * 8;
		assert!(most < one * 4, "{} MiB for one picture", most >> 20);
	}

	/// A renderer that draws a few views of its own size each frame, and one
	/// that goes back and forth between a big picture and a small one.
	#[cfg(not(target_arch = "wasm32"))]
	#[test]
	fn sizes_that_come_round_again_keep_their_textures() {
		let Some(gpu) = device() else { return };

		for sizes in [
			&[(2560, 1440), (256, 144)][..],
			&[(1280, 720), (1280, 719), (1280, 718), (1280, 717)],
			&[(3840, 2160), (3838, 2160), (3836, 2160)],
			&[(6016, 3384), (256, 144)],
		] {
			let mut pool = TransientTexturePool::new();
			let mut frame = || {
				sizes
					.iter()
					.map(|(width, height)| {
						let slots = pool.realize(gpu.device(), &picture(*width, *height));
						pool.texture(slots[0]).clone()
					})
					.collect::<Vec<_>>()
			};
			let first = frame();

			for _ in 0..100 {
				assert!(frame() == first, "{sizes:?} were made again");
			}
		}
	}

	/// Small textures never come near the pool's limit in bytes, so their
	/// number is limited too.
	#[cfg(not(target_arch = "wasm32"))]
	#[test]
	fn only_a_crowd_of_small_textures_goes_and_only_when_long_unused() {
		let Some(gpu) = device() else { return };
		let widths = |pool: &TransientTexturePool| {
			let widths = pool.textures.iter().map(|entry| entry.texture.width());
			widths.collect::<Vec<_>>()
		};

		// Eight can wait for as long as they like.
		let mut pool = TransientTexturePool::new();

		for width in 1..=8 {
			pool.realize(gpu.device(), &picture(width, 16));
		}

		for _ in 0..200 {
			pool.realize(gpu.device(), &picture(100, 16));
		}

		assert_eq!(widths(&pool), [1, 2, 3, 4, 5, 6, 7, 8, 100]);

		// Nine are a crowd, once the first has not been used for 60 frames.
		let mut pool = TransientTexturePool::new();

		for width in 1..=9 {
			pool.realize(gpu.device(), &picture(width, 16));
		}

		while pool.frame < 61 {
			let slots = pool.realize(gpu.device(), &picture(100, 16));
			assert_eq!(widths(&pool), [1, 2, 3, 4, 5, 6, 7, 8, 9, 100]);
			assert_eq!(pool.texture(slots[0]).width(), 100);
		}

		for _ in 0..200 {
			let slots = pool.realize(gpu.device(), &picture(100, 16));
			assert_eq!(widths(&pool), [2, 3, 4, 5, 6, 7, 8, 9, 100]);
			assert_eq!(pool.texture(slots[0]).width(), 100, "it moved up a place");
		}
	}

	#[test]
	fn detects_unknown_resource_and_preserves_exported_sinks() {
		let mut graph = RenderGraph::new();
		let desc = TransientTextureDesc::render_target(64, 64, wgpu::TextureFormat::Rgba8Unorm);
		let out = graph.declare_texture("shadow_map", desc);
		graph.export(out);
		graph.add_pass("csm", PassKind::Render, &[], &[out], false);
		let compiled = graph.compile().expect("exported sink kept alive");
		assert_eq!(compiled.culled_passes, 0);
		assert_eq!(compiled.pass_names, vec!["csm"]);

		let mut bad = RenderGraph::new();
		bad.add_pass("broken", PassKind::Compute, &[ResourceId(99)], &[], true);
		assert!(matches!(
			bad.compile(),
			Err(GraphError::UnknownResource { .. })
		));
	}
}

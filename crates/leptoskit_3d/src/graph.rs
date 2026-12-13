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
}

/// Persistent physical GPU texture pool reused across frames to avoid
/// per-frame `create_texture` churn while honoring [`CompiledGraph`] aliasing.
#[derive(Default)]
pub struct TransientTexturePool {
	textures: Vec<PooledTexture>,
	frame: u64,
}

impl TransientTexturePool {
	/// Creates an empty pool.
	#[must_use]
	pub fn new() -> Self {
		Self::default()
	}

	/// Realizes the physical slots of `compiled`, reusing cached GPU textures
	/// of matching descriptors and evicting unused textures after 60 frames.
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
				});
				assigned.push(true);
				slot_to_pool.push(pool_idx);
			}
		}

		// Evict textures untouched for > 60 frames when the pool grows beyond active slots.
		if self.textures.len() > compiled.physical_slots.len() + 8 {
			let current = self.frame;
			let mut remap = vec![usize::MAX; self.textures.len()];
			let mut kept = Vec::with_capacity(self.textures.len());

			for (old_idx, entry) in self.textures.drain(..).enumerate() {
				if current.saturating_sub(entry.last_used_frame) <= 60 {
					remap[old_idx] = kept.len();
					kept.push(entry);
				}
			}

			self.textures = kept;

			for pool_idx in &mut slot_to_pool {
				*pool_idx = remap[*pool_idx];
			}
		}

		slot_to_pool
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
}

impl GpuTimestampProfiler {
	/// Maximum passes profiled per frame.
	pub const MAX_PASSES: u32 = 32;

	/// Creates a profiler if `device` supports `TIMESTAMP_QUERY`, or returns `None`.
	#[must_use]
	pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Option<Self> {
		if !device.features().contains(wgpu::Features::TIMESTAMP_QUERY) {
			return None;
		}

		let max_passes = Self::MAX_PASSES;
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

		Some(Self {
			query_set,
			resolve_buffer,
			readback_buffer,
			max_passes,
			timestamp_period_ns: queue.get_timestamp_period(),
			recorded: Vec::with_capacity(max_passes as usize),
		})
	}

	/// Resets recorded pass slots for a new frame.
	pub fn begin_frame(&mut self) {
		self.recorded.clear();
	}

	/// Allocates a `(begin, end)` timestamp query pair for a render pass.
	pub fn render_pass_timestamps(
		&mut self,
		name: impl Into<String>,
	) -> Option<wgpu::RenderPassTimestampWrites<'_>> {
		let slot = self.recorded.len() as u32;

		if slot >= self.max_passes {
			return None;
		}

		self.recorded.push((name.into(), PassKind::Render, slot));
		Some(wgpu::RenderPassTimestampWrites {
			query_set: &self.query_set,
			beginning_of_pass_write_index: Some(slot * 2),
			end_of_pass_write_index: Some(slot * 2 + 1),
		})
	}

	/// Allocates a `(begin, end)` timestamp query pair for a compute pass.
	pub fn compute_pass_timestamps(
		&mut self,
		name: impl Into<String>,
	) -> Option<wgpu::ComputePassTimestampWrites<'_>> {
		let slot = self.recorded.len() as u32;

		if slot >= self.max_passes {
			return None;
		}

		self.recorded.push((name.into(), PassKind::Compute, slot));
		Some(wgpu::ComputePassTimestampWrites {
			query_set: &self.query_set,
			beginning_of_pass_write_index: Some(slot * 2),
			end_of_pass_write_index: Some(slot * 2 + 1),
		})
	}

	/// Resolves all recorded timestamps into the readback buffer.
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
		let period_ms = f64::from(self.timestamp_period_ns) * 1.0e-6;
		let mut timings = Vec::with_capacity(self.recorded.len());

		for (name, kind, slot) in &self.recorded {
			let base = (*slot as usize) * 16;
			let start = u64::from_le_bytes(mapped[base..base + 8].try_into().unwrap_or([0; 8]));
			let end = u64::from_le_bytes(mapped[base + 8..base + 16].try_into().unwrap_or([0; 8]));
			let ticks = end.saturating_sub(start);
			timings.push(PassTiming {
				name: name.clone(),
				kind: *kind,
				duration_ms: ticks as f64 * period_ms,
			});
		}

		drop(mapped);
		self.readback_buffer.unmap();
		timings
	}
}

#[cfg(test)]
mod tests {
	use super::*;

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

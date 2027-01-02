//! GPU Compute 4-Bone / 8-Bone Skinning and Morph Target Pre-Pass on `RenderTier::Modern`.
//!
//! Deforms animated primitive positions, normals, and `MikkTSpace` tangents once
//! per frame via `compute_skin.wgsl`, writing a double-buffered GPU `VERTEX | STORAGE`
//! buffer that CSM shadows, depth-first prepass, the main Forward+ pass, and
//! TAA motion vectors can all draw from without repeating vertex skinning or
//! dropping bones 4..7.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use glam::Mat4;
use wgpu::util::DeviceExt as _;

use crate::asset::SkinVertex;
use crate::asset::Vertex;
use crate::casters::CasterList;
use crate::casters::CasterRecord;
use crate::gpu::Gpu;
use crate::gpu::Shared;
use crate::morph_sums::MorphSource;
use crate::morph_sums::MorphSums;
use crate::protocol::NodeId;
use crate::renderer::Draw;
use crate::renderer::NONE;
use crate::renderer::moved::Moved;
use crate::upload::GpuAsset;
use crate::upload::Growable;
use crate::upload::InstanceRecord;

/// WGSL source of the GPU compute skinning & morph pre-pass (exposed for multi-backend validation).
#[must_use]
pub const fn compute_skin_shader_source() -> &'static str {
	include_str!("compute_skin.wgsl")
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct SkinDispatchParams {
	counts: [u32; 4],
	extra: [u32; 4],
}

/// One primitive deformation dispatch for [`ComputeSkinner::dispatch`].
#[derive(Clone, Copy, Debug)]
pub struct SkinDispatch {
	/// Number of vertices in this primitive.
	pub vertex_count: u32,
	/// First vertex index in the asset's source vertex buffer.
	pub base_vertex: u32,
	/// First index in the asset's `skin8` buffer (ignored if `!skinned`).
	pub skin_base: u32,
	/// First texel index of the posed joint matrices in the frame data texture.
	pub joints_texel: u32,
	/// First texel index of the morph target header in the frame data texture (`u32::MAX` for none).
	pub morph_header_texel: u32,
	/// Destination vertex offset inside the deformed output buffer.
	pub output_base_vertex: u32,
	/// Whether 8-bone skinning is active (`false` = morph-only deformation).
	pub skinned: bool,
}

/// GPU compute pipeline for 8-bone skinning and morph target pre-pass.
pub struct ComputeSkinner {
	pipeline: wgpu::ComputePipeline,
	bind_group_layout: wgpu::BindGroupLayout,
	output_buf: Option<wgpu::Buffer>,
	output_capacity_verts: u32,
}

impl ComputeSkinner {
	/// Creates a [`ComputeSkinner`] on `gpu`, or `None` on `Compat` devices without compute shaders.
	#[must_use]
	pub fn new(gpu: &Gpu) -> Option<Self> {
		if !gpu.capabilities().supports_compute {
			return None;
		}

		let device = gpu.device();
		let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
			label: Some("leptoskit_3d compute skin"),
			source: wgpu::ShaderSource::Wgsl(compute_skin_shader_source().into()),
		});
		let bind_group_layout = create_single_bgl(device);
		let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
			label: Some("leptoskit_3d compute skin layout"),
			bind_group_layouts: &[Some(&bind_group_layout)],
			immediate_size: 0,
		});
		let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
			label: Some("leptoskit_3d compute skin"),
			layout: Some(&layout),
			module: &shader,
			entry_point: Some("cs_skin_and_morph"),
			compilation_options: wgpu::PipelineCompilationOptions::default(),
			cache: None,
		});

		Some(Self {
			pipeline,
			bind_group_layout,
			output_buf: None,
			output_capacity_verts: 0,
		})
	}

	/// Ensures the output `VERTEX | STORAGE | COPY_SRC` deformed vertex buffer
	/// holds at least `required_vertices` vertices and returns a reference to it.
	pub fn ensure_output_buffer(
		&mut self,
		device: &wgpu::Device,
		required_vertices: u32,
	) -> &wgpu::Buffer {
		let needed = required_vertices.max(64);

		if self.output_capacity_verts < needed || self.output_buf.is_none() {
			let capacity = needed.next_power_of_two();
			let buf = create_deformed_buffer(device, capacity);
			self.output_buf = Some(buf);
			self.output_capacity_verts = capacity;
		}

		self.output_buf.as_ref().expect("allocated above")
	}

	/// Dispatches 8-bone compute skinning + morph deformation for one primitive
	/// into `self`'s deformed vertex buffer.
	#[allow(clippy::too_many_arguments)]
	pub fn dispatch(
		&mut self,
		gpu: &Gpu,
		encoder: &mut wgpu::CommandEncoder,
		src_vertices: &wgpu::Buffer,
		skin8_buf: &wgpu::Buffer,
		data_view: &wgpu::TextureView,
		morphs_view: &wgpu::TextureView,
		job: SkinDispatch,
	) -> &wgpu::Buffer {
		let device = gpu.device();
		let total_needed = job.output_base_vertex.saturating_add(job.vertex_count);
		self.ensure_output_buffer(device, total_needed);
		let dst_buf = self.output_buf.as_ref().expect("allocated above");

		let flags = u32::from(job.skinned) | 2;
		let params = SkinDispatchParams {
			counts: [
				job.vertex_count,
				job.base_vertex,
				job.skin_base,
				job.joints_texel,
			],
			extra: [job.morph_header_texel, job.output_base_vertex, flags, 0],
		};
		// Each has its own. What the queue writes to a buffer comes before the whole
		// encoder, so of one they shared, all would read the last one's.
		let params = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
			label: Some("leptoskit_3d compute skin params"),
			contents: bytemuck::bytes_of(&params),
			usage: wgpu::BufferUsages::UNIFORM,
		});

		let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
			label: Some("leptoskit_3d compute skin bg"),
			layout: &self.bind_group_layout,
			entries: &[
				wgpu::BindGroupEntry {
					binding: 0,
					resource: params.as_entire_binding(),
				},
				wgpu::BindGroupEntry {
					binding: 1,
					resource: src_vertices.as_entire_binding(),
				},
				wgpu::BindGroupEntry {
					binding: 2,
					resource: skin8_buf.as_entire_binding(),
				},
				wgpu::BindGroupEntry {
					binding: 3,
					resource: dst_buf.as_entire_binding(),
				},
				wgpu::BindGroupEntry {
					binding: 4,
					resource: wgpu::BindingResource::TextureView(data_view),
				},
				wgpu::BindGroupEntry {
					binding: 5,
					resource: wgpu::BindingResource::TextureView(morphs_view),
				},
			],
		});

		let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
			label: Some("leptoskit_3d compute skin"),
			timestamp_writes: None,
		});
		pass.set_pipeline(&self.pipeline);
		pass.set_bind_group(0, &bind_group, &[]);
		pass.dispatch_workgroups(job.vertex_count.div_ceil(64), 1, 1);
		drop(pass);

		dst_buf
	}

	/// Uploads `joint_matrices`, dispatches 8-bone GPU compute skinning for
	/// `asset`'s `(mesh_index, primitive_index)` directly from its uploaded
	/// `GpuAsset` buffers, and returns `(deformed_buffer, vertex_count)` for
	/// reuse across shadows, main forward pass, outlines, or GPU readback.
	pub fn deform_asset_primitive(
		&mut self,
		gpu: &Gpu,
		encoder: &mut wgpu::CommandEncoder,
		asset: &Arc<crate::Asset>,
		mesh_index: usize,
		primitive_index: usize,
		joint_matrices: &[Mat4],
	) -> Option<(&wgpu::Buffer, u32)> {
		let prim = asset
			.meshes
			.get(mesh_index)?
			.primitives
			.get(primitive_index)?;
		let skin_base = prim.skin_base?;
		let shared = gpu.shared();
		let gpu_asset = shared.asset(gpu.device(), gpu.queue(), gpu.capabilities(), asset);
		let skin8_buf = gpu_asset.skin8(gpu.device(), asset)?;
		let morphs_view = gpu_asset
			.morphs_view
			.as_ref()
			.unwrap_or(&shared.no_morphs_view);

		let width = crate::upload::DATA_WIDTH;
		let texel_count = (joint_matrices.len() * 3).max(1);
		let rows = (texel_count as u32).div_ceil(width);
		let mut texels = vec![[0.0_f32; 4]; (rows * width) as usize];

		for (i, mat) in joint_matrices.iter().enumerate() {
			let cols = mat.to_cols_array_2d();
			// Store the three affine rows, matching `joint_mat()` in `compute_skin.wgsl`.
			texels[i * 3] = [cols[0][0], cols[1][0], cols[2][0], cols[3][0]];
			texels[i * 3 + 1] = [cols[0][1], cols[1][1], cols[2][1], cols[3][1]];
			texels[i * 3 + 2] = [cols[0][2], cols[1][2], cols[2][2], cols[3][2]];
		}

		let data_tex = gpu.device().create_texture(&wgpu::TextureDescriptor {
			label: Some("leptoskit_3d compute skin joints"),
			size: wgpu::Extent3d {
				width,
				height: rows,
				depth_or_array_layers: 1,
			},
			mip_level_count: 1,
			sample_count: 1,
			dimension: wgpu::TextureDimension::D2,
			format: wgpu::TextureFormat::Rgba32Float,
			usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
			view_formats: &[],
		});
		gpu.queue().write_texture(
			wgpu::TexelCopyTextureInfo {
				texture: &data_tex,
				mip_level: 0,
				origin: wgpu::Origin3d::ZERO,
				aspect: wgpu::TextureAspect::All,
			},
			bytemuck::cast_slice(&texels),
			wgpu::TexelCopyBufferLayout {
				offset: 0,
				bytes_per_row: Some(width * 16),
				rows_per_image: None,
			},
			data_tex.size(),
		);
		let data_view = data_tex.create_view(&wgpu::TextureViewDescriptor::default());

		let buf = self.dispatch(
			gpu,
			encoder,
			&gpu_asset.vertices,
			skin8_buf,
			&data_view,
			morphs_view,
			SkinDispatch {
				vertex_count: prim.vertex_count,
				base_vertex: prim.base_vertex,
				skin_base,
				joints_texel: 0,
				morph_header_texel: u32::MAX,
				output_base_vertex: 0,
				skinned: true,
			},
		);
		Some((buf, prim.vertex_count))
	}
}

/// Unique deduplication key for one deformed primitive instance in a frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct SkinJobKey {
	asset_slot: usize,
	base_vertex: u32,
	skin_base: u32,
	vertex_count: u32,
	joints_texel: u32,
	morph_header_texel: u32,
	morph_source: MorphSource,
}

/// Stable part identifier across frames for ping-pong TAA motion matching.
type PartKey = (NodeId, usize, u32, usize);

/// Cache key for a batched compute-skinning bind group.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct BatchBgKey {
	asset_id: u64,
	use_skin8: bool,
	morph_source: MorphSource,
	data_gen: u64,
	morph_sums_gen: u64,
	dst_buf_gen: u64,
	jobs_gen: u64,
}

/// One compute dispatch covering all instances sharing `(asset_slot, use_skin8, morph_source)`.
#[derive(Clone, Copy, Debug)]
struct SkinBatch {
	asset_slot: usize,
	use_skin8: bool,
	morph_source: MorphSource,
	first_job: u32,
	job_count: u32,
	max_verts: u32,
}

/// Unsorted pending job entry paired with its batch grouping metadata.
#[derive(Clone, Copy, Debug)]
struct PendingJob {
	asset_slot: usize,
	use_skin8: bool,
	morph_source: MorphSource,
	params: SkinDispatchParams,
}

/// Read-only view of this frame's GPU compute-skinned vertex buffers and draw mappings.
#[derive(Clone, Copy)]
pub(crate) struct DeformedFrame<'a> {
	/// Current frame deformed vertices (`VERTEX | STORAGE`).
	pub cur_buf: &'a wgpu::Buffer,
	/// Previous frame deformed vertices for zero-skin TAA motion vectors.
	pub prev_buf: Option<&'a wgpu::Buffer>,
	/// True on a still frame (`!changed`) where every deformed mesh is at rest
	/// (`prev_base == cur_base` inside `cur_buf`).
	pub resting: bool,
	/// Per-instance records with `params[1] = NONE` for compute-skinned draws.
	pub instances_buf: &'a wgpu::Buffer,
	/// Single permanent 64-byte identity `CasterRecord` for shadow passes.
	pub identity_caster_buf: &'a wgpu::Buffer,
	draw_ranges: &'a [Option<Range<usize>>],
	draw_items: &'a [(u32, u32)],
	caster_ranges: &'a [Option<Range<usize>>],
	caster_bases: &'a [u32],
	moved_ranges: &'a [Option<Range<usize>>],
	moved_items: &'a [(u32, u32, u32)],
}

impl<'a> DeformedFrame<'a> {
	/// `(output_base_vertex, deformed_instance)` entries for main/depth-first draw `draw_idx`.
	#[inline]
	pub fn draw_items(&self, draw_idx: usize) -> Option<&'a [(u32, u32)]> {
		let range = self.draw_ranges.get(draw_idx)?.as_ref()?;
		Some(&self.draw_items[range.clone()])
	}

	/// `output_base_vertex` entries for shadow caster draw `draw_idx`.
	#[inline]
	pub fn caster_bases(&self, draw_idx: usize) -> Option<&'a [u32]> {
		let range = self.caster_ranges.get(draw_idx)?.as_ref()?;
		Some(&self.caster_bases[range.clone()])
	}

	/// `(cur_base_vertex, prev_base_vertex, moved_instance)` entries for motion draw `draw_idx`.
	#[inline]
	pub fn moved_items(&self, draw_idx: usize) -> Option<&'a [(u32, u32, u32)]> {
		let range = self.moved_ranges.get(draw_idx)?.as_ref()?;
		Some(&self.moved_items[range.clone()])
	}
}

/// Persistent batched GPU compute-skinning state owned by [`crate::Renderer`].
///
/// Reuses double-buffered deformed vertex buffers, dynamic uniform batch offsets,
/// a single packed jobs storage buffer, and cached compute bind groups so steady-state
/// frames incur zero per-frame GPU object allocations.
pub(crate) struct FrameSkinner {
	batch_pipeline: wgpu::ComputePipeline,
	batch_bgl: wgpu::BindGroupLayout,
	batch_offsets_buf: Growable,
	batch_offsets_stride: usize,
	batch_offsets_staging: Vec<u8>,
	jobs_buf: Growable,
	jobs_gen: u64,
	deformed_instances: Growable,
	identity_caster_buf: wgpu::Buffer,
	frame_bufs: [Option<(wgpu::Buffer, u32)>; 2],
	buf_gens: [u64; 2],
	next_buf_gen: u64,
	active_slot: usize,
	cached_bgs: [HashMap<BatchBgKey, wgpu::BindGroup>; 2],
	cached_gens: [(u64, u64, u64, u64); 2],
	dedup: HashMap<SkinJobKey, u32>,
	pending: Vec<PendingJob>,
	jobs: Vec<SkinDispatchParams>,
	batches: Vec<SkinBatch>,
	instance_records: Vec<InstanceRecord>,
	draw_ranges: Vec<Option<Range<usize>>>,
	draw_items: Vec<(u32, u32)>,
	caster_ranges: Vec<Option<Range<usize>>>,
	caster_bases: Vec<u32>,
	moved_ranges: Vec<Option<Range<usize>>>,
	moved_items: Vec<(u32, u32, u32)>,
	cur_by_part: HashMap<PartKey, u32>,
	prev_by_part: HashMap<PartKey, u32>,
	total_verts: u32,
	has_active: bool,
	needs_dispatch: bool,
	resting: bool,
}

impl FrameSkinner {
	/// Creates a [`FrameSkinner`] on `gpu`, or `None` when compute shaders are unavailable.
	#[must_use]
	pub fn new(gpu: &Gpu) -> Option<Self> {
		if !gpu.capabilities().supports_compute {
			return None;
		}

		let device = gpu.device();
		let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
			label: Some("leptoskit_3d compute skin batch"),
			source: wgpu::ShaderSource::Wgsl(compute_skin_shader_source().into()),
		});
		let batch_bgl = create_batch_bgl(device);
		let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
			label: Some("leptoskit_3d compute skin batch layout"),
			bind_group_layouts: &[Some(&batch_bgl)],
			immediate_size: 0,
		});
		let batch_pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
			label: Some("leptoskit_3d compute skin batch"),
			layout: Some(&layout),
			module: &shader,
			entry_point: Some("cs_skin_batch"),
			compilation_options: wgpu::PipelineCompilationOptions::default(),
			cache: None,
		});
		let align = device.limits().min_uniform_buffer_offset_alignment.max(32) as usize;
		let batch_offsets_stride = size_of::<SkinDispatchParams>().next_multiple_of(align);
		let identity = CasterRecord::new(&Mat4::IDENTITY, [NONE, NONE]);
		let identity_caster_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
			label: Some("leptoskit_3d identity caster"),
			contents: bytemuck::bytes_of(&identity),
			usage: wgpu::BufferUsages::VERTEX,
		});

		Some(Self {
			batch_pipeline,
			batch_bgl,
			batch_offsets_buf: Growable::new(
				"leptoskit_3d skin batch offsets",
				wgpu::BufferUsages::UNIFORM,
			),
			batch_offsets_stride,
			batch_offsets_staging: Vec::new(),
			jobs_buf: Growable::new("leptoskit_3d skin jobs", wgpu::BufferUsages::STORAGE),
			jobs_gen: 0,
			deformed_instances: Growable::new(
				"leptoskit_3d deformed instances",
				wgpu::BufferUsages::VERTEX,
			),
			identity_caster_buf,
			frame_bufs: [None, None],
			buf_gens: [0, 0],
			next_buf_gen: 0,
			active_slot: 0,
			cached_bgs: [HashMap::new(), HashMap::new()],
			cached_gens: [(0, 0, 0, 0); 2],
			dedup: HashMap::new(),
			pending: Vec::new(),
			jobs: Vec::new(),
			batches: Vec::new(),
			instance_records: Vec::new(),
			draw_ranges: Vec::new(),
			draw_items: Vec::new(),
			caster_ranges: Vec::new(),
			caster_bases: Vec::new(),
			moved_ranges: Vec::new(),
			moved_items: Vec::new(),
			cur_by_part: HashMap::new(),
			prev_by_part: HashMap::new(),
			total_verts: 0,
			has_active: false,
			needs_dispatch: false,
			resting: false,
		})
	}

	/// Clears live state when compute skinning is inactive for the current frame.
	pub fn clear(&mut self) {
		self.has_active = false;
		self.needs_dispatch = false;
		self.resting = false;
		self.draw_ranges.clear();
		self.caster_ranges.clear();
		self.moved_ranges.clear();
		self.cur_by_part.clear();
		self.prev_by_part.clear();
	}

	/// Whether a compute dispatch is queued for the current frame.
	#[inline]
	pub fn needs_dispatch(&self) -> bool {
		self.needs_dispatch
	}

	/// Whether main/depth-first draw `draw_idx` will be drawn from deformed vertices.
	#[inline]
	pub fn is_draw_deformed(&self, draw_idx: usize) -> bool {
		self.has_active && self.draw_ranges.get(draw_idx).is_some_and(Option::is_some)
	}

	/// Collects deduplicated compute-skinning jobs across main draws, shadow casters,
	/// and motion vectors, uploading the compact job/instance buffers once.
	#[allow(clippy::too_many_arguments)]
	pub fn prepare(
		&mut self,
		gpu: &Gpu,
		assets: &[Arc<GpuAsset>],
		draws: &[Draw],
		draw_record: impl Fn(usize) -> InstanceRecord,
		casters: &CasterList,
		moved: &Moved,
		prefer_compute: bool,
		changed: bool,
		spares: bool,
	) {
		if !changed && spares && self.has_active && self.frame_bufs[self.active_slot].is_some() {
			self.needs_dispatch = false;
			self.resting = true;
			return;
		}

		self.resting = false;

		std::mem::swap(&mut self.cur_by_part, &mut self.prev_by_part);
		self.cur_by_part.clear();
		self.active_slot = 1 - self.active_slot;
		self.dedup.clear();
		self.pending.clear();
		self.jobs.clear();
		self.batches.clear();
		self.instance_records.clear();
		self.draw_ranges.clear();
		self.draw_items.clear();
		self.caster_ranges.clear();
		self.caster_bases.clear();
		self.moved_ranges.clear();
		self.moved_items.clear();
		self.total_verts = 0;

		self.collect_draws(assets, draws, draw_record, prefer_compute);
		self.collect_casters(assets, casters, prefer_compute);
		self.collect_moved(moved);

		if self.pending.is_empty() {
			self.has_active = false;
			self.needs_dispatch = false;
			return;
		}

		self.build_batches_and_upload(gpu);
		self.has_active = true;
		self.needs_dispatch = true;
	}

	/// Records a single compute pass dispatching all skinned batches into the active
	/// deformed vertex buffer.
	#[allow(clippy::too_many_arguments)]
	pub fn record(
		&mut self,
		gpu: &Gpu,
		shared: &Shared,
		encoder: &mut wgpu::CommandEncoder,
		assets: &[Arc<GpuAsset>],
		data_view: &wgpu::TextureView,
		data_gen: u64,
		morph_sums: &MorphSums,
		timestamp_writes: Option<wgpu::ComputePassTimestampWrites<'_>>,
	) {
		if !self.needs_dispatch {
			return;
		}

		self.needs_dispatch = false;
		let slot = self.active_slot;
		let (sums_view, sums_gen) = morph_sums.view_with_gen(shared);
		let dst_gen = self.buf_gens[slot];

		self.ensure_batch_bind_groups(
			gpu.device(),
			shared,
			assets,
			data_view,
			sums_view,
			(data_gen, sums_gen, dst_gen, self.jobs_gen),
		);

		let slot_bgs = &self.cached_bgs[slot];
		let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
			label: Some("leptoskit_3d compute skin"),
			timestamp_writes,
		});
		pass.set_pipeline(&self.batch_pipeline);

		for (batch_idx, batch) in self.batches.iter().enumerate() {
			let key = BatchBgKey {
				asset_id: assets[batch.asset_slot].id,
				use_skin8: batch.use_skin8,
				morph_source: batch.morph_source,
				data_gen,
				morph_sums_gen: sums_gen,
				dst_buf_gen: dst_gen,
				jobs_gen: self.jobs_gen,
			};
			let bind_group = &slot_bgs[&key];
			let dynamic_offset = (batch_idx * self.batch_offsets_stride) as u32;
			pass.set_bind_group(0, bind_group, &[dynamic_offset]);
			pass.dispatch_workgroups(batch.max_verts.div_ceil(64), batch.job_count, 1);
		}
	}

	/// Populates the per-slot compute bind-group cache for all active batches,
	/// flushing only when underlying buffer or data-texture generations advance.
	fn ensure_batch_bind_groups(
		&mut self,
		device: &wgpu::Device,
		shared: &Shared,
		assets: &[Arc<GpuAsset>],
		data_view: &wgpu::TextureView,
		sums_view: &wgpu::TextureView,
		gens: (u64, u64, u64, u64),
	) {
		let slot = self.active_slot;
		let (data_gen, sums_gen, dst_gen, jobs_gen) = gens;

		if self.cached_gens[slot] != gens {
			self.cached_bgs[slot].clear();
			self.cached_gens[slot] = gens;
		}

		let dst_buf = &self.frame_bufs[slot]
			.as_ref()
			.expect("allocated in prepare")
			.0;
		let offsets_buf = self
			.batch_offsets_buf
			.buffer
			.as_ref()
			.expect("uploaded in prepare");
		let jobs_buf = self.jobs_buf.buffer.as_ref().expect("uploaded in prepare");
		let slot_bgs = &mut self.cached_bgs[slot];

		for batch in &self.batches {
			let asset = &assets[batch.asset_slot];
			let key = BatchBgKey {
				asset_id: asset.id,
				use_skin8: batch.use_skin8,
				morph_source: batch.morph_source,
				data_gen,
				morph_sums_gen: sums_gen,
				dst_buf_gen: dst_gen,
				jobs_gen,
			};

			if slot_bgs.contains_key(&key) {
				continue;
			}

			let (skin_buf, _) = asset.skin_storage().expect("checked in collect");
			let morphs_view = match batch.morph_source {
				MorphSource::Sums => sums_view,
				MorphSource::Asset => asset.morphs_view.as_ref().unwrap_or(&shared.no_morphs_view),
				MorphSource::None => &shared.no_morphs_view,
			};
			let bind_group = create_batch_bg(
				device,
				&self.batch_bgl,
				offsets_buf,
				&asset.vertices,
				skin_buf,
				dst_buf,
				data_view,
				morphs_view,
				jobs_buf,
			);
			slot_bgs.insert(key, bind_group);
		}
	}

	/// Borrows the current frame's deformed vertex state for downstream render passes.
	#[must_use]
	pub fn frame(&self) -> Option<DeformedFrame<'_>> {
		if !self.has_active {
			return None;
		}

		let cur_buf = &self.frame_bufs[self.active_slot].as_ref()?.0;
		let prev_buf = if self.resting {
			Some(cur_buf)
		} else {
			self.frame_bufs[1 - self.active_slot]
				.as_ref()
				.map(|(buf, _)| buf)
		};
		let instances_buf = self
			.deformed_instances
			.buffer
			.as_ref()
			.unwrap_or(&self.identity_caster_buf);

		Some(DeformedFrame {
			cur_buf,
			prev_buf,
			resting: self.resting,
			instances_buf,
			identity_caster_buf: &self.identity_caster_buf,
			draw_ranges: &self.draw_ranges,
			draw_items: &self.draw_items,
			caster_ranges: &self.caster_ranges,
			caster_bases: &self.caster_bases,
			moved_ranges: &self.moved_ranges,
			moved_items: &self.moved_items,
		})
	}

	fn intern_job(&mut self, key: SkinJobKey, use_skin8: bool) -> u32 {
		if let Some(&output_base) = self.dedup.get(&key) {
			return output_base;
		}

		let output_base = self.total_verts;
		self.total_verts = self.total_verts.saturating_add(key.vertex_count);
		let flags = 1 | (u32::from(use_skin8) << 1);
		self.pending.push(PendingJob {
			asset_slot: key.asset_slot,
			use_skin8,
			morph_source: key.morph_source,
			params: SkinDispatchParams {
				counts: [
					key.vertex_count,
					key.base_vertex,
					key.skin_base,
					key.joints_texel,
				],
				extra: [key.morph_header_texel, output_base, flags, 0],
			},
		});
		self.dedup.insert(key, output_base);
		output_base
	}

	fn collect_draws(
		&mut self,
		assets: &[Arc<GpuAsset>],
		draws: &[Draw],
		draw_record: impl Fn(usize) -> InstanceRecord,
		prefer_compute: bool,
	) {
		self.draw_ranges.resize(draws.len(), None);

		for (draw_idx, draw) in draws.iter().enumerate() {
			let Some(skin_offset) = draw.skin_offset.filter(|_| draw.variant.skinned) else {
				continue;
			};
			let asset = &assets[draw.asset];
			let Some((_, use_skin8)) = asset.skin_storage() else {
				continue;
			};
			let wants_compute = use_skin8 || prefer_compute;

			if !wants_compute {
				continue;
			}

			if draw.morphs == MorphSource::Asset && asset.morphs_view.is_none() {
				continue;
			}

			let range = draw.instances.start as usize..draw.instances.end as usize;
			let follows_surface = range
				.clone()
				.any(|idx| draw_record(idx).params[3] & InstanceRecord::FOLLOWS_SURFACE != 0);

			if follows_surface || draw.vertex_count == 0 {
				continue;
			}

			let base_vertex = (draw.vertex_offset / size_of::<Vertex>() as u64) as u32;
			let skin_base = (skin_offset / size_of::<SkinVertex>() as u64) as u32;
			let item_start = self.draw_items.len();

			for inst in range {
				let mut rec = draw_record(inst);
				let [joints, morph, ..] = rec.params;
				let key = SkinJobKey {
					asset_slot: draw.asset,
					base_vertex,
					skin_base,
					vertex_count: draw.vertex_count,
					joints_texel: joints,
					morph_header_texel: morph,
					morph_source: draw.morphs,
				};
				let out_base = self.intern_job(key, use_skin8);
				rec.params[1] = NONE;
				let deformed_inst = self.instance_records.len() as u32;
				self.instance_records.push(rec);
				self.draw_items.push((out_base, deformed_inst));
			}

			self.draw_ranges[draw_idx] = Some(item_start..self.draw_items.len());
		}
	}

	fn collect_casters(
		&mut self,
		assets: &[Arc<GpuAsset>],
		casters: &CasterList,
		prefer_compute: bool,
	) {
		let all_draws = casters.all_draws();
		let caster_list = casters.casters();
		let records = casters.records();
		self.caster_ranges.resize(all_draws.len(), None);

		for (draw_idx, draw) in all_draws.iter().enumerate() {
			let caster = &caster_list[draw.caster];
			let Some(skin_offset) = caster.skin_offset else {
				continue;
			};
			let asset = &assets[caster.asset];
			let Some((_, use_skin8)) = asset.skin_storage() else {
				continue;
			};
			let wants_compute = use_skin8 || prefer_compute;

			if !wants_compute
				|| (caster.morphs == MorphSource::Asset && asset.morphs_view.is_none())
				|| caster.vertex_count == 0
			{
				continue;
			}

			let base_vertex = (caster.vertex_offset / size_of::<Vertex>() as u64) as u32;
			let skin_base = (skin_offset / size_of::<SkinVertex>() as u64) as u32;
			let start = self.caster_bases.len();

			for record in &records[draw.instances.start as usize..draw.instances.end as usize] {
				let [joints, morph] = record.texels();
				let key = SkinJobKey {
					asset_slot: caster.asset,
					base_vertex,
					skin_base,
					vertex_count: caster.vertex_count,
					joints_texel: joints,
					morph_header_texel: morph,
					morph_source: caster.morphs,
				};
				let out_base = self.intern_job(key, use_skin8);
				self.caster_bases.push(out_base);
			}

			self.caster_ranges[draw_idx] = Some(start..self.caster_bases.len());
		}
	}

	/// Maps moved skinned parts to their current and previous deformed buffer slots
	/// so TAA motion vectors can skip re-skinning both frames in the vertex shader.
	fn collect_moved(&mut self, moved: &Moved) {
		for posed in &moved.now {
			let Some(skin_base) = posed.skin_base.filter(|_| posed.joints != NONE) else {
				continue;
			};
			let key = SkinJobKey {
				asset_slot: posed.asset_slot,
				base_vertex: posed.base_vertex,
				skin_base,
				vertex_count: posed.vertex_count,
				joints_texel: posed.joints,
				morph_header_texel: posed.morph,
				morph_source: posed.morphs,
			};

			if let Some(&out_base) = self.dedup.get(&key) {
				let part_key = (posed.part.0, posed.part.1, posed.part.2, posed.asset);
				self.cur_by_part.insert(part_key, out_base);
			}
		}

		if self.frame_bufs[1 - self.active_slot].is_none() || moved.draws.is_empty() {
			return;
		}

		self.moved_ranges.resize(moved.draws.len(), None);

		for (draw_idx, draw) in moved.draws.iter().enumerate() {
			if draw.skin_offset.is_none() {
				continue;
			}

			self.moved_ranges[draw_idx] = self.match_moved_draw(moved, draw.instances.clone());
		}
	}

	/// Resolves `(cur_base, prev_base, instance)` for every instance in `instances`;
	/// returns `None` if any instance lacked a previous deformed slot (falling back
	/// cleanly to vertex-shader skinning for that draw).
	fn match_moved_draw(&mut self, moved: &Moved, instances: Range<u32>) -> Option<Range<usize>> {
		let start = self.moved_items.len();

		for inst in instances.start as usize..instances.end as usize {
			let resolved = moved
				.record_parts
				.get(inst)
				.copied()
				.flatten()
				.and_then(|key| {
					Some((*self.cur_by_part.get(&key)?, *self.prev_by_part.get(&key)?))
				});
			let Some((cur, prev)) = resolved else {
				self.moved_items.truncate(start);
				return None;
			};
			self.moved_items.push((cur, prev, inst as u32));
		}

		if self.moved_items.len() > start {
			Some(start..self.moved_items.len())
		} else {
			self.moved_items.truncate(start);
			None
		}
	}

	/// Groups pending jobs by `(asset_slot, use_skin8, morph_source)` so each
	/// resource tuple needs one compute dispatch, then uploads the packed jobs,
	/// aligned dynamic batch-offset uniforms, and deformed instance records.
	fn build_batches_and_upload(&mut self, gpu: &Gpu) {
		self.group_sorted_jobs();
		self.upload_job_buffers(gpu);
	}

	fn group_sorted_jobs(&mut self) {
		self.pending
			.sort_unstable_by_key(|job| (job.asset_slot, job.use_skin8, job.morph_source));

		for job in &self.pending {
			let job_idx = self.jobs.len() as u32;
			self.jobs.push(job.params);

			if let Some(last) = self.batches.last_mut()
				&& last.asset_slot == job.asset_slot
				&& last.use_skin8 == job.use_skin8
				&& last.morph_source == job.morph_source
			{
				last.job_count += 1;
				last.max_verts = last.max_verts.max(job.params.counts[0]);
				continue;
			}

			self.batches.push(SkinBatch {
				asset_slot: job.asset_slot,
				use_skin8: job.use_skin8,
				morph_source: job.morph_source,
				first_job: job_idx,
				job_count: 1,
				max_verts: job.params.counts[0],
			});
		}
	}

	/// Ensures the ping-pong deformed output buffer fits `total_verts`, uploads
	/// packed jobs, dynamic batch offsets, and deformed instance records, and bumps
	/// buffer generations whenever a backing GPU buffer grows so bind groups refresh.
	fn upload_job_buffers(&mut self, gpu: &Gpu) {
		const MIN_DEFORMED_CAPACITY: u32 = 64;

		let (device, queue) = (gpu.device(), gpu.queue());
		let needed = self.total_verts.max(MIN_DEFORMED_CAPACITY);
		let slot = self.active_slot;

		if self.frame_bufs[slot]
			.as_ref()
			.is_none_or(|(_, cap)| *cap < needed)
		{
			let cap = needed.next_power_of_two();
			self.frame_bufs[slot] = Some((create_deformed_buffer(device, cap), cap));
			self.next_buf_gen = self.next_buf_gen.wrapping_add(1);
			self.buf_gens[slot] = self.next_buf_gen;
		}

		if self
			.jobs_buf
			.upload(device, queue, bytemuck::cast_slice(&self.jobs))
		{
			self.jobs_gen = self.jobs_gen.wrapping_add(1);
		}

		let offset_bytes = self.batches.len() * self.batch_offsets_stride;
		self.batch_offsets_staging.resize(offset_bytes, 0);

		for (batch, dst) in self.batches.iter().zip(
			self.batch_offsets_staging
				.chunks_exact_mut(self.batch_offsets_stride),
		) {
			let params = SkinDispatchParams {
				counts: [batch.first_job, 0, 0, 0],
				extra: [0; 4],
			};
			let bytes = bytemuck::bytes_of(&params);
			dst[..bytes.len()].copy_from_slice(bytes);
		}

		if self
			.batch_offsets_buf
			.upload(device, queue, &self.batch_offsets_staging[..offset_bytes])
		{
			self.jobs_gen = self.jobs_gen.wrapping_add(1);
		}

		if !self.instance_records.is_empty() {
			self.deformed_instances.upload(
				device,
				queue,
				bytemuck::cast_slice(&self.instance_records),
			);
		}
	}
}

fn create_deformed_buffer(device: &wgpu::Device, capacity: u32) -> wgpu::Buffer {
	device.create_buffer(&wgpu::BufferDescriptor {
		label: Some("leptoskit_3d deformed vertices"),
		size: u64::from(capacity) * (size_of::<Vertex>() as u64),
		usage: wgpu::BufferUsages::VERTEX
			| wgpu::BufferUsages::STORAGE
			| wgpu::BufferUsages::COPY_SRC,
		mapped_at_creation: false,
	})
}

fn create_single_bgl(device: &wgpu::Device) -> wgpu::BindGroupLayout {
	device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
		label: Some("leptoskit_3d compute skin bgl"),
		entries: &[
			uniform_entry(0, false),
			storage_entry(1, true),
			storage_entry(2, true),
			storage_entry(3, false),
			texture_entry(4, wgpu::TextureSampleType::Float { filterable: false }),
			texture_entry(5, wgpu::TextureSampleType::Uint),
		],
	})
}

fn create_batch_bgl(device: &wgpu::Device) -> wgpu::BindGroupLayout {
	device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
		label: Some("leptoskit_3d compute skin batch bgl"),
		entries: &[
			uniform_entry(0, true),
			storage_entry(1, true),
			storage_entry(2, true),
			storage_entry(3, false),
			texture_entry(4, wgpu::TextureSampleType::Float { filterable: false }),
			texture_entry(5, wgpu::TextureSampleType::Uint),
			storage_entry(6, true),
		],
	})
}

#[allow(clippy::too_many_arguments)]
fn create_batch_bg(
	device: &wgpu::Device,
	layout: &wgpu::BindGroupLayout,
	offsets_buf: &wgpu::Buffer,
	src_vertices: &wgpu::Buffer,
	skin_buf: &wgpu::Buffer,
	dst_buf: &wgpu::Buffer,
	data_view: &wgpu::TextureView,
	morphs_view: &wgpu::TextureView,
	jobs_buf: &wgpu::Buffer,
) -> wgpu::BindGroup {
	device.create_bind_group(&wgpu::BindGroupDescriptor {
		label: Some("leptoskit_3d compute skin batch bg"),
		layout,
		entries: &[
			wgpu::BindGroupEntry {
				binding: 0,
				resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
					buffer: offsets_buf,
					offset: 0,
					size: wgpu::BufferSize::new(size_of::<SkinDispatchParams>() as u64),
				}),
			},
			wgpu::BindGroupEntry {
				binding: 1,
				resource: src_vertices.as_entire_binding(),
			},
			wgpu::BindGroupEntry {
				binding: 2,
				resource: skin_buf.as_entire_binding(),
			},
			wgpu::BindGroupEntry {
				binding: 3,
				resource: dst_buf.as_entire_binding(),
			},
			wgpu::BindGroupEntry {
				binding: 4,
				resource: wgpu::BindingResource::TextureView(data_view),
			},
			wgpu::BindGroupEntry {
				binding: 5,
				resource: wgpu::BindingResource::TextureView(morphs_view),
			},
			wgpu::BindGroupEntry {
				binding: 6,
				resource: jobs_buf.as_entire_binding(),
			},
		],
	})
}

fn uniform_entry(binding: u32, has_dynamic_offset: bool) -> wgpu::BindGroupLayoutEntry {
	wgpu::BindGroupLayoutEntry {
		binding,
		visibility: wgpu::ShaderStages::COMPUTE,
		ty: wgpu::BindingType::Buffer {
			ty: wgpu::BufferBindingType::Uniform,
			has_dynamic_offset,
			min_binding_size: None,
		},
		count: None,
	}
}

fn storage_entry(binding: u32, read_only: bool) -> wgpu::BindGroupLayoutEntry {
	wgpu::BindGroupLayoutEntry {
		binding,
		visibility: wgpu::ShaderStages::COMPUTE,
		ty: wgpu::BindingType::Buffer {
			ty: wgpu::BufferBindingType::Storage { read_only },
			has_dynamic_offset: false,
			min_binding_size: None,
		},
		count: None,
	}
}

fn texture_entry(binding: u32, sample_type: wgpu::TextureSampleType) -> wgpu::BindGroupLayoutEntry {
	wgpu::BindGroupLayoutEntry {
		binding,
		visibility: wgpu::ShaderStages::COMPUTE,
		ty: wgpu::BindingType::Texture {
			sample_type,
			view_dimension: wgpu::TextureViewDimension::D2,
			multisampled: false,
		},
		count: None,
	}
}

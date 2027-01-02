//! HDR Post-Processing execution: `Rgba16Float` scene target, Dual-Kawase bloom
//! pyramid, 64-bin GPU log-luminance histogram auto-exposure, and filmic
//! tonemapping (Khronos PBR Neutral, `AgX`, ACES Fitted, Extended Reinhard,
//! and Blender's `AgX` with its Medium High Contrast look).

use std::collections::HashMap;

use wgpu::util::DeviceExt as _;

use crate::gpu::Gpu;
use crate::graph::GpuTimestampProfiler;
use crate::graph::PassKind;
use crate::graph::RenderGraph;
use crate::graph::ResourceId;
use crate::graph::TransientTextureDesc;
use crate::graph::TransientTexturePool;
use crate::protocol::PostProcessConfig;

mod local_exposure;
use local_exposure::LocalExposurePass;
pub use local_exposure::local_exposure_shader_source;

/// WGSL source of the HDR post-processing shader (exposed for multi-backend validation).
#[must_use]
pub const fn post_shader_source() -> &'static str {
	include_str!("post.wgsl")
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct HistogramParams {
	bounds: [f32; 4],
	adapt: [f32; 4],
	limits: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct PostParams {
	texel_bloom: [f32; 4],
	composite: [f32; 4],
	flags: [f32; 4],
}

/// Maximum number of post-processing uniform slots per frame (6 down + 5 up + 1 composite).
const MAX_POST_SLOTS: usize = 16;

/// Two-entry LRU cache of compute bloom bind groups keyed by `(src, aux, dst)`.
type BloomBgSlot = [Option<(
	wgpu::TextureView,
	wgpu::TextureView,
	wgpu::TextureView,
	wgpu::BindGroup,
)>; 2];

/// Two-entry LRU cache of composite render bind groups keyed by `(hdr, bloom)`.
type CompositeBgSlot = [Option<(wgpu::TextureView, wgpu::TextureView, wgpu::BindGroup)>; 2];

/// GPU pipelines and persistent temporal exposure state for HDR post-processing.
pub(crate) struct HdrPostProcessor {
	shader: wgpu::ShaderModule,
	hist_bgl: wgpu::BindGroupLayout,
	hist_build_pipeline: wgpu::ComputePipeline,
	hist_avg_pipeline: wgpu::ComputePipeline,
	bloom_bgl: wgpu::BindGroupLayout,
	bloom_prefilter_pipeline: wgpu::ComputePipeline,
	bloom_downsample_pipeline: wgpu::ComputePipeline,
	bloom_upsample_pipeline: wgpu::ComputePipeline,
	post_bgl: wgpu::BindGroupLayout,
	post_layout: wgpu::PipelineLayout,
	composite_pipelines: HashMap<wgpu::TextureFormat, wgpu::RenderPipeline>,
	sampler: wgpu::Sampler,
	hist_params_buf: wgpu::Buffer,
	histogram_buf: wgpu::Buffer,
	exposure_buf: wgpu::Buffer,
	post_params_buf: wgpu::Buffer,
	post_params_stride: usize,
	post_params_staging: Vec<u8>,
	post_params_uploaded: Vec<u8>,
	black_dummy_view: wgpu::TextureView,
	/// Two-entry per-slot cache of compute bloom bind groups (handles TAA ping-pong
	/// HDR views without per-frame `create_bind_group` churn).
	cached_bloom_bgs: [BloomBgSlot; MAX_POST_SLOTS],
	/// Two-entry cache of final composite bind groups.
	cached_composite_bgs: CompositeBgSlot,
	cached_hist_bgs: [Option<(wgpu::TextureView, wgpu::BindGroup)>; 2],
	exposure_initialized: bool,
	/// While the scene asks for it.
	local_exposure: Option<LocalExposurePass>,
}

impl HdrPostProcessor {
	/// Builds the HDR post-processing pipelines on `gpu` (`RenderTier::Modern`).
	#[must_use]
	pub fn new(gpu: &Gpu) -> Option<Self> {
		let caps = gpu.capabilities();

		if !caps.is_modern() || !caps.supports_hdr_rgba16f_render || !caps.supports_compute {
			return None;
		}

		let device = gpu.device();
		let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
			label: Some("leptoskit_3d post"),
			source: wgpu::ShaderSource::Wgsl(post_shader_source().into()),
		});
		let (hist_bgl, hist_build_pipeline, hist_avg_pipeline) =
			create_hist_pipelines(device, &shader);
		let (
			bloom_bgl,
			bloom_prefilter_pipeline,
			bloom_downsample_pipeline,
			bloom_upsample_pipeline,
		) = create_bloom_pipelines(device, &shader);
		let (post_bgl, post_layout) = create_post_layouts(device);

		let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
			label: Some("leptoskit_3d post sampler"),
			address_mode_u: wgpu::AddressMode::ClampToEdge,
			address_mode_v: wgpu::AddressMode::ClampToEdge,
			mag_filter: wgpu::FilterMode::Linear,
			min_filter: wgpu::FilterMode::Linear,
			..wgpu::SamplerDescriptor::default()
		});

		let hist_params_buf = device.create_buffer(&wgpu::BufferDescriptor {
			label: Some("leptoskit_3d hist params"),
			size: size_of::<HistogramParams>() as u64,
			usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
			mapped_at_creation: false,
		});
		let histogram_buf = device.create_buffer(&wgpu::BufferDescriptor {
			label: Some("leptoskit_3d histogram"),
			size: 64 * 4,
			usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
			mapped_at_creation: false,
		});
		let exposure_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
			label: Some("leptoskit_3d exposure state"),
			contents: bytemuck::cast_slice(&[1.0_f32, 0.18, 0.0, 0.0]),
			usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
		});

		let align = device.limits().min_uniform_buffer_offset_alignment as usize;
		let post_params_stride = size_of::<PostParams>().next_multiple_of(align.max(1));
		let post_params_buf = device.create_buffer(&wgpu::BufferDescriptor {
			label: Some("leptoskit_3d post params"),
			size: (MAX_POST_SLOTS * post_params_stride) as u64,
			usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
			mapped_at_creation: false,
		});
		let post_params_staging = vec![0_u8; MAX_POST_SLOTS * post_params_stride];

		let black_dummy_view = create_black_dummy_view(device, gpu.queue());

		Some(Self {
			shader,
			hist_bgl,
			hist_build_pipeline,
			hist_avg_pipeline,
			bloom_bgl,
			bloom_prefilter_pipeline,
			bloom_downsample_pipeline,
			bloom_upsample_pipeline,
			post_bgl,
			post_layout,
			composite_pipelines: HashMap::new(),
			sampler,
			hist_params_buf,
			histogram_buf,
			exposure_buf,
			post_params_buf,
			post_params_stride,
			post_params_staging,
			post_params_uploaded: Vec::new(),
			black_dummy_view,
			cached_bloom_bgs: std::array::from_fn(|_| [None, None]),
			cached_composite_bgs: [None, None],
			cached_hist_bgs: [None, None],
			exposure_initialized: false,
			local_exposure: None,
		})
	}

	/// Declares the post-processing passes and transient textures in `graph`.
	pub fn declare_graph_passes(
		graph: &mut RenderGraph,
		hdr_res: ResourceId,
		size: [u32; 2],
		config: &PostProcessConfig,
	) -> Vec<ResourceId> {
		let mut bloom_down = Vec::new();

		if config.bloom.enabled && size[0] >= 4 && size[1] >= 4 {
			let mips = usize::from(config.bloom.mip_count.clamp(1, 6));
			let mut w = (size[0] / 2).max(1);
			let mut h = (size[1] / 2).max(1);
			let mut prev = hdr_res;

			for i in 0..mips {
				let res = graph.declare_texture(
					format!("bloom_down_{i}"),
					TransientTextureDesc::compute_target(w, h, wgpu::TextureFormat::Rgba16Float),
				);
				graph.add_pass(
					format!("bloom_down_{i}"),
					PassKind::Compute,
					&[prev],
					&[res],
					false,
				);
				bloom_down.push(res);

				prev = res;

				if w == 1 && h == 1 {
					break;
				}

				w = (w / 2).max(1);
				h = (h / 2).max(1);
			}
		}

		let mut bloom_up = Vec::new();

		if bloom_down.len() >= 2 {
			let mut lower = *bloom_down.last().expect("non-empty");
			let mut w = (size[0] / 2).max(1);
			let mut h = (size[1] / 2).max(1);
			let mut dims = Vec::with_capacity(bloom_down.len());

			for _ in 0..bloom_down.len() {
				dims.push((w, h));
				w = (w / 2).max(1);
				h = (h / 2).max(1);
			}

			for i in (0..bloom_down.len() - 1).rev() {
				let (uw, uh) = dims[i];
				let out = graph.declare_texture(
					format!("bloom_up_{i}"),
					TransientTextureDesc::compute_target(uw, uh, wgpu::TextureFormat::Rgba16Float),
				);
				graph.add_pass(
					format!("bloom_up_{i}"),
					PassKind::Compute,
					&[lower, bloom_down[i]],
					&[out],
					false,
				);
				bloom_up.push(out);
				lower = out;
			}
		}

		if config.auto_exposure.enabled {
			graph.add_pass(
				"auto_exposure_histogram",
				PassKind::Compute,
				&[hdr_res],
				&[],
				true,
			);
		}

		if config.local_exposure.is_some() {
			graph.add_pass("local_exposure", PassKind::Render, &[hdr_res], &[], true);
		}

		let mut composite_reads = vec![hdr_res];

		if let Some(&bloom_out) = bloom_up.last().or_else(|| bloom_down.first()) {
			composite_reads.push(bloom_out);
		}

		graph.add_pass(
			"hdr_composite",
			PassKind::Render,
			&composite_reads,
			&[],
			true,
		);

		let mut all_bloom = bloom_down;
		all_bloom.extend(bloom_up);
		all_bloom
	}

	/// Multiplies the pictures that follow by the first float of `exposure`.
	pub fn expose(&self, encoder: &mut wgpu::CommandEncoder, exposure: &wgpu::Buffer) {
		encoder.copy_buffer_to_buffer(exposure, 0, &self.exposure_buf, 0, 4);
	}

	/// Takes the exposure a step toward the brightness of a frame, where the scene has
	/// it read from a histogram and nothing has `exposed` the frame already. All the
	/// rest of [`execute`](Self::execute) knows nothing of earlier frames, so a frame
	/// that nobody sees needs only this.
	#[allow(clippy::too_many_arguments)]
	pub fn meter(
		&mut self,
		gpu: &Gpu,
		encoder: &mut wgpu::CommandEncoder,
		hdr_view: &wgpu::TextureView,
		size: [u32; 2],
		dt: f32,
		config: &PostProcessConfig,
		exposed: bool,
		profiler: Option<&mut GpuTimestampProfiler>,
	) {
		if !config.auto_exposure.enabled || exposed {
			self.exposure_initialized = false;
			return;
		}

		let device = gpu.device();
		let min_log = config.auto_exposure.min_ev;
		let max_log = config.auto_exposure.max_ev.max(min_log + 0.1);
		let params = HistogramParams {
			bounds: [
				min_log,
				1.0 / (max_log - min_log),
				size[0] as f32,
				size[1] as f32,
			],
			adapt: [
				dt.clamp(0.0, 0.25),
				config.auto_exposure.adaptation_speed_up,
				config.auto_exposure.adaptation_speed_down,
				config.auto_exposure.key_value,
			],
			limits: [
				f32::exp2(-max_log).max(1.0e-3),
				f32::exp2(-min_log).min(64.0),
				1.0,
				if self.exposure_initialized { 0.0 } else { 1.0 },
			],
		};
		self.exposure_initialized = true;
		gpu.queue()
			.write_buffer(&self.hist_params_buf, 0, bytemuck::bytes_of(&params));

		let bg_idx = self.ensure_hist_bg(device, hdr_view);
		let bg = &self.cached_hist_bgs[bg_idx].as_ref().expect("cached").1;

		let ts = profiler.and_then(|p| p.compute_pass_timestamps("auto_exposure_histogram"));
		let mut cpass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
			label: Some("leptoskit_3d auto exposure"),
			timestamp_writes: ts,
		});
		cpass.set_pipeline(&self.hist_build_pipeline);
		cpass.set_bind_group(0, bg, &[]);
		cpass.dispatch_workgroups(size[0].div_ceil(16), size[1].div_ceil(16), 1);
		cpass.set_pipeline(&self.hist_avg_pipeline);
		cpass.dispatch_workgroups(1, 1, 1);
	}

	/// Executes auto-exposure, single-pass compute Dual-Kawase bloom pyramid,
	/// and filmic composite from `hdr_view` into `target_view`. What [`Self::expose`]
	/// was given, if it is `exposed`, takes the place of auto-exposure.
	#[allow(clippy::too_many_arguments)]
	pub fn execute(
		&mut self,
		gpu: &Gpu,
		encoder: &mut wgpu::CommandEncoder,
		pool: &TransientTexturePool,
		compiled: &crate::graph::CompiledGraph,
		slot_to_pool: &[usize],
		hdr_view: &wgpu::TextureView,
		bloom_resources: &[ResourceId],
		size: [u32; 2],
		target_view: &wgpu::TextureView,
		target_format: wgpu::TextureFormat,
		manual_exposure: f32,
		dt: f32,
		config: &PostProcessConfig,
		exposed: bool,
		mut profiler: Option<&mut GpuTimestampProfiler>,
	) {
		let device = gpu.device();
		// 1. Optional GPU histogram auto-exposure.
		self.meter(
			gpu,
			encoder,
			hdr_view,
			size,
			dt,
			config,
			exposed,
			profiler.as_deref_mut(),
		);

		// 2. Stage all bloom + composite uniforms into one reusable buffer.
		let down_count = bloom_resources.len().div_ceil(2);
		let down_slice = &bloom_resources[..down_count];
		let up_slice = &bloom_resources[down_count..];
		let has_bloom = config.bloom.enabled && !down_slice.is_empty();
		let encode_srgb = if target_format.is_srgb() { 0.0 } else { 1.0 };

		let (down_dims, composite_slot) = self.stage_all_params(
			size,
			down_slice.len(),
			up_slice.len(),
			has_bloom,
			manual_exposure,
			encode_srgb,
			config,
			exposed,
		);
		self.upload_staged_params(gpu, composite_slot + 1);

		// 3. Single compute pass for the entire Dual-Kawase bloom pyramid.
		let bloom_final_view = if has_bloom {
			self.record_bloom_compute(
				device,
				encoder,
				pool,
				compiled,
				slot_to_pool,
				hdr_view,
				down_slice,
				up_slice,
				&down_dims,
				profiler.as_deref_mut(),
			)
		} else {
			&self.black_dummy_view
		};

		// 4. Final HDR -> display composite & filmic tonemapping pass.
		let bg = ensure_post_bg(
			device,
			&self.post_bgl,
			&self.post_params_buf,
			self.post_params_stride,
			&self.sampler,
			&self.exposure_buf,
			&mut self.cached_composite_bgs,
			composite_slot,
			hdr_view,
			bloom_final_view,
		);

		if let Some(settings) = &config.local_exposure {
			let local = self
				.local_exposure
				.get_or_insert_with(|| LocalExposurePass::new(device, &self.post_bgl));
			let steps_profiler = profiler.as_deref_mut();
			local.record(gpu, encoder, bg, settings, size, steps_profiler);

			let (pipeline, surroundings) = local.composite(device, target_format);
			let timestamps = profiler.and_then(|p| p.render_pass_timestamps("hdr_composite"));
			let groups = [bg, surroundings];
			draw_fullscreen(encoder, target_view, pipeline, &groups, timestamps);

			return;
		}

		self.local_exposure = None;
		let composite_pipeline = self
			.composite_pipelines
			.entry(target_format)
			.or_insert_with(|| {
				fullscreen_pipeline(
					device,
					&self.post_layout,
					&self.shader,
					"fs_composite",
					target_format,
					"leptoskit_3d hdr composite",
				)
			});
		let ts = profiler.and_then(|p| p.render_pass_timestamps("hdr_composite"));
		draw_fullscreen(encoder, target_view, composite_pipeline, &[bg], ts);
	}

	#[allow(clippy::too_many_arguments)]
	fn stage_all_params(
		&mut self,
		size: [u32; 2],
		down_len: usize,
		up_len: usize,
		has_bloom: bool,
		manual_exposure: f32,
		encode_srgb: f32,
		config: &PostProcessConfig,
		exposed: bool,
	) -> ([(u32, u32); MAX_POST_SLOTS], usize) {
		let mut slots_used = 0_usize;
		let mut down_dims = [(0_u32, 0_u32); MAX_POST_SLOTS];

		if has_bloom {
			let mut src_w = size[0].max(1);
			let mut src_h = size[1].max(1);

			for dims in down_dims.iter_mut().take(down_len) {
				let dst_w = (src_w / 2).max(1);
				let dst_h = (src_h / 2).max(1);
				*dims = (dst_w, dst_h);
				self.stage_post_params(
					slots_used,
					&PostParams {
						texel_bloom: [
							1.0 / src_w as f32,
							1.0 / src_h as f32,
							config.bloom.threshold,
							config.bloom.soft_knee,
						],
						composite: [0.0; 4],
						flags: [0.0, 0.0, 1.0, 0.0],
					},
				);
				slots_used += 1;
				src_w = dst_w;
				src_h = dst_h;
			}

			let (mut lower_w, mut lower_h) = (src_w, src_h);

			for step in 0..up_len {
				let target_level = down_len - 2 - step;
				self.stage_post_params(
					slots_used,
					&PostParams {
						texel_bloom: [1.0 / lower_w as f32, 1.0 / lower_h as f32, 0.0, 0.0],
						composite: [0.0; 4],
						flags: [0.0, 0.0, 1.5, 0.0],
					},
				);
				slots_used += 1;
				(lower_w, lower_h) = down_dims[target_level];
			}
		}

		let composite_slot = slots_used;
		self.stage_post_params(
			composite_slot,
			&PostParams {
				texel_bloom: [
					1.0 / size[0].max(1) as f32,
					1.0 / size[1].max(1) as f32,
					0.0,
					0.0,
				],
				composite: [
					config.bloom.intensity,
					manual_exposure,
					f32::from(config.tonemap as u8),
					encode_srgb,
				],
				flags: [
					if config.auto_exposure.enabled || exposed {
						1.0
					} else {
						0.0
					},
					if has_bloom { 1.0 } else { 0.0 },
					1.0,
					0.0,
				],
			},
		);

		(down_dims, composite_slot)
	}

	fn upload_staged_params(&mut self, gpu: &Gpu, slots_used: usize) {
		let upload_bytes = slots_used * self.post_params_stride;
		let staged = &self.post_params_staging[..upload_bytes];

		if self.post_params_uploaded.as_slice() != staged {
			gpu.queue().write_buffer(&self.post_params_buf, 0, staged);
			self.post_params_uploaded.clear();
			self.post_params_uploaded.extend_from_slice(staged);
		}
	}

	/// Runs all Dual-Kawase bloom downsample and upsample levels inside a single
	/// GPU compute pass, eliminating per-mip render-pass overhead.
	#[allow(clippy::too_many_arguments)]
	fn record_bloom_compute<'a>(
		&mut self,
		device: &wgpu::Device,
		encoder: &mut wgpu::CommandEncoder,
		pool: &'a TransientTexturePool,
		compiled: &crate::graph::CompiledGraph,
		slot_to_pool: &[usize],
		hdr_view: &'a wgpu::TextureView,
		down_slice: &[ResourceId],
		up_slice: &[ResourceId],
		down_dims: &[(u32, u32); MAX_POST_SLOTS],
		profiler: Option<&mut GpuTimestampProfiler>,
	) -> &'a wgpu::TextureView {
		let mut bg_indices = [0_usize; MAX_POST_SLOTS];
		let mut src_view = hdr_view;

		for (i, &res_id) in down_slice.iter().enumerate() {
			let dst_view = pool.view(slot_to_pool[compiled.resource_slots[&res_id]]);
			bg_indices[i] = ensure_bloom_bg(
				device,
				&self.bloom_bgl,
				&self.post_params_buf,
				self.post_params_stride,
				&self.sampler,
				&mut self.cached_bloom_bgs[i],
				i,
				src_view,
				&self.black_dummy_view,
				dst_view,
			);
			src_view = dst_view;
		}

		let mut bloom_final_view = src_view;

		if !up_slice.is_empty() {
			let mut lower_view = src_view;

			for (step, &up_res) in up_slice.iter().enumerate() {
				let target_level = down_slice.len() - 2 - step;
				let base_res = down_slice[target_level];
				let base_view = pool.view(slot_to_pool[compiled.resource_slots[&base_res]]);
				let dst_view = pool.view(slot_to_pool[compiled.resource_slots[&up_res]]);
				let slot = down_slice.len() + step;
				bg_indices[slot] = ensure_bloom_bg(
					device,
					&self.bloom_bgl,
					&self.post_params_buf,
					self.post_params_stride,
					&self.sampler,
					&mut self.cached_bloom_bgs[slot],
					slot,
					lower_view,
					base_view,
					dst_view,
				);
				lower_view = dst_view;
				bloom_final_view = dst_view;
			}
		}

		let ts = profiler.and_then(|p| p.compute_pass_timestamps("bloom"));
		let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
			label: Some("leptoskit_3d bloom"),
			timestamp_writes: ts,
		});

		for (i, &(dst_w, dst_h)) in down_dims.iter().enumerate().take(down_slice.len()) {
			if i == 0 {
				pass.set_pipeline(&self.bloom_prefilter_pipeline);
			} else if i == 1 {
				pass.set_pipeline(&self.bloom_downsample_pipeline);
			}

			let bg = &self.cached_bloom_bgs[i][bg_indices[i]]
				.as_ref()
				.expect("cached above")
				.3;
			pass.set_bind_group(0, bg, &[]);
			pass.dispatch_workgroups(dst_w.div_ceil(8), dst_h.div_ceil(8), 1);
		}

		if !up_slice.is_empty() {
			pass.set_pipeline(&self.bloom_upsample_pipeline);

			for step in 0..up_slice.len() {
				let target_level = down_slice.len() - 2 - step;
				let (dst_w, dst_h) = down_dims[target_level];
				let slot = down_slice.len() + step;
				let bg = &self.cached_bloom_bgs[slot][bg_indices[slot]]
					.as_ref()
					.expect("cached above")
					.3;
				pass.set_bind_group(0, bg, &[]);
				pass.dispatch_workgroups(dst_w.div_ceil(8), dst_h.div_ceil(8), 1);
			}
		}

		bloom_final_view
	}

	fn stage_post_params(&mut self, slot: usize, params: &PostParams) {
		debug_assert!(slot < MAX_POST_SLOTS);
		let bytes = bytemuck::bytes_of(params);
		let offset = slot * self.post_params_stride;
		self.post_params_staging[offset..offset + bytes.len()].copy_from_slice(bytes);
	}

	fn ensure_hist_bg(&mut self, device: &wgpu::Device, hdr_view: &wgpu::TextureView) -> usize {
		if let Some(idx) = self
			.cached_hist_bgs
			.iter()
			.position(|entry| entry.as_ref().is_some_and(|(view, _)| view == hdr_view))
		{
			return idx;
		}

		let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
			label: Some("leptoskit_3d hist bg"),
			layout: &self.hist_bgl,
			entries: &[
				wgpu::BindGroupEntry {
					binding: 0,
					resource: self.hist_params_buf.as_entire_binding(),
				},
				wgpu::BindGroupEntry {
					binding: 1,
					resource: wgpu::BindingResource::TextureView(hdr_view),
				},
				wgpu::BindGroupEntry {
					binding: 2,
					resource: self.histogram_buf.as_entire_binding(),
				},
				wgpu::BindGroupEntry {
					binding: 3,
					resource: self.exposure_buf.as_entire_binding(),
				},
			],
		});
		self.cached_hist_bgs.swap(0, 1);
		self.cached_hist_bgs[0] = Some((hdr_view.clone(), bg));
		0
	}
}

/// Returns the cache slot index (`0` or `1`) of a cached compute bloom bind group
/// for `(src, aux, dst)` at `slot`, creating and caching it on miss.
#[allow(clippy::too_many_arguments)]
fn ensure_bloom_bg(
	device: &wgpu::Device,
	layout: &wgpu::BindGroupLayout,
	post_params_buf: &wgpu::Buffer,
	post_params_stride: usize,
	sampler: &wgpu::Sampler,
	cache: &mut BloomBgSlot,
	slot: usize,
	src: &wgpu::TextureView,
	aux: &wgpu::TextureView,
	dst: &wgpu::TextureView,
) -> usize {
	if let Some(idx) = cache.iter().position(|entry| {
		entry
			.as_ref()
			.is_some_and(|(s, a, d, _)| s == src && a == aux && d == dst)
	}) {
		return idx;
	}

	let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
		label: None,
		layout,
		entries: &[
			wgpu::BindGroupEntry {
				binding: 0,
				resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
					buffer: post_params_buf,
					offset: (slot * post_params_stride) as u64,
					size: std::num::NonZeroU64::new(size_of::<PostParams>() as u64),
				}),
			},
			wgpu::BindGroupEntry {
				binding: 1,
				resource: wgpu::BindingResource::TextureView(src),
			},
			wgpu::BindGroupEntry {
				binding: 2,
				resource: wgpu::BindingResource::TextureView(aux),
			},
			wgpu::BindGroupEntry {
				binding: 3,
				resource: wgpu::BindingResource::Sampler(sampler),
			},
			wgpu::BindGroupEntry {
				binding: 5,
				resource: wgpu::BindingResource::TextureView(dst),
			},
		],
	});
	cache.swap(0, 1);
	cache[0] = Some((src.clone(), aux.clone(), dst.clone(), bg));
	0
}

fn create_hist_pipelines(
	device: &wgpu::Device,
	shader: &wgpu::ShaderModule,
) -> (
	wgpu::BindGroupLayout,
	wgpu::ComputePipeline,
	wgpu::ComputePipeline,
) {
	let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
		label: Some("leptoskit_3d hist bgl"),
		entries: &[
			uniform_entry(0, wgpu::ShaderStages::COMPUTE),
			texture_entry(1, wgpu::ShaderStages::COMPUTE),
			storage_entry(2, wgpu::ShaderStages::COMPUTE, false),
			storage_entry(3, wgpu::ShaderStages::COMPUTE, false),
		],
	});
	let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
		label: Some("leptoskit_3d hist layout"),
		bind_group_layouts: &[Some(&bgl)],
		immediate_size: 0,
	});
	let build = compute_pipeline(
		device,
		&layout,
		shader,
		"cs_histogram_build",
		"leptoskit_3d hist build",
	);
	let avg = compute_pipeline(
		device,
		&layout,
		shader,
		"cs_histogram_average",
		"leptoskit_3d hist avg",
	);
	(bgl, build, avg)
}

fn create_bloom_pipelines(
	device: &wgpu::Device,
	shader: &wgpu::ShaderModule,
) -> (
	wgpu::BindGroupLayout,
	wgpu::ComputePipeline,
	wgpu::ComputePipeline,
	wgpu::ComputePipeline,
) {
	let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
		label: Some("leptoskit_3d bloom bgl"),
		entries: &[
			uniform_entry(0, wgpu::ShaderStages::COMPUTE),
			texture_entry(1, wgpu::ShaderStages::COMPUTE),
			texture_entry(2, wgpu::ShaderStages::COMPUTE),
			wgpu::BindGroupLayoutEntry {
				binding: 3,
				visibility: wgpu::ShaderStages::COMPUTE,
				ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
				count: None,
			},
			wgpu::BindGroupLayoutEntry {
				binding: 5,
				visibility: wgpu::ShaderStages::COMPUTE,
				ty: wgpu::BindingType::StorageTexture {
					access: wgpu::StorageTextureAccess::WriteOnly,
					format: wgpu::TextureFormat::Rgba16Float,
					view_dimension: wgpu::TextureViewDimension::D2,
				},
				count: None,
			},
		],
	});
	let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
		label: Some("leptoskit_3d bloom layout"),
		bind_group_layouts: &[Some(&bgl)],
		immediate_size: 0,
	});
	let prefilter = compute_pipeline(
		device,
		&layout,
		shader,
		"cs_bloom_prefilter",
		"leptoskit_3d bloom prefilter",
	);
	let downsample = compute_pipeline(
		device,
		&layout,
		shader,
		"cs_bloom_downsample",
		"leptoskit_3d bloom downsample",
	);
	let upsample = compute_pipeline(
		device,
		&layout,
		shader,
		"cs_bloom_upsample",
		"leptoskit_3d bloom upsample",
	);
	(bgl, prefilter, downsample, upsample)
}

fn create_post_layouts(device: &wgpu::Device) -> (wgpu::BindGroupLayout, wgpu::PipelineLayout) {
	let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
		label: Some("leptoskit_3d post bgl"),
		entries: &[
			uniform_entry(0, wgpu::ShaderStages::FRAGMENT),
			texture_entry(1, wgpu::ShaderStages::FRAGMENT),
			texture_entry(2, wgpu::ShaderStages::FRAGMENT),
			wgpu::BindGroupLayoutEntry {
				binding: 3,
				visibility: wgpu::ShaderStages::FRAGMENT,
				ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
				count: None,
			},
			storage_entry(4, wgpu::ShaderStages::FRAGMENT, true),
		],
	});
	let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
		label: Some("leptoskit_3d post layout"),
		bind_group_layouts: &[Some(&bgl)],
		immediate_size: 0,
	});
	(bgl, layout)
}

fn compute_pipeline(
	device: &wgpu::Device,
	layout: &wgpu::PipelineLayout,
	shader: &wgpu::ShaderModule,
	entry_point: &'static str,
	label: &'static str,
) -> wgpu::ComputePipeline {
	device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
		label: Some(label),
		layout: Some(layout),
		module: shader,
		entry_point: Some(entry_point),
		compilation_options: wgpu::PipelineCompilationOptions::default(),
		cache: None,
	})
}

/// Returns a cached post-pass bind group for `(src, aux)` at `slot`, creating
/// and caching it in the 2-way LRU cache on miss.
#[allow(clippy::too_many_arguments)]
fn ensure_post_bg<'a>(
	device: &wgpu::Device,
	layout: &wgpu::BindGroupLayout,
	post_params_buf: &wgpu::Buffer,
	post_params_stride: usize,
	sampler: &wgpu::Sampler,
	exposure_buf: &wgpu::Buffer,
	cache: &'a mut CompositeBgSlot,
	slot: usize,
	src: &wgpu::TextureView,
	aux: &wgpu::TextureView,
) -> &'a wgpu::BindGroup {
	if let Some(idx) = cache
		.iter()
		.position(|entry| entry.as_ref().is_some_and(|(s, a, _)| s == src && a == aux))
	{
		return &cache[idx].as_ref().expect("matched").2;
	}

	let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
		label: None,
		layout,
		entries: &[
			wgpu::BindGroupEntry {
				binding: 0,
				resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
					buffer: post_params_buf,
					offset: (slot * post_params_stride) as u64,
					size: std::num::NonZeroU64::new(size_of::<PostParams>() as u64),
				}),
			},
			wgpu::BindGroupEntry {
				binding: 1,
				resource: wgpu::BindingResource::TextureView(src),
			},
			wgpu::BindGroupEntry {
				binding: 2,
				resource: wgpu::BindingResource::TextureView(aux),
			},
			wgpu::BindGroupEntry {
				binding: 3,
				resource: wgpu::BindingResource::Sampler(sampler),
			},
			wgpu::BindGroupEntry {
				binding: 4,
				resource: exposure_buf.as_entire_binding(),
			},
		],
	});
	cache.swap(0, 1);
	cache[0] = Some((src.clone(), aux.clone(), bg));
	&cache[0].as_ref().expect("inserted").2
}

fn draw_fullscreen(
	encoder: &mut wgpu::CommandEncoder,
	target: &wgpu::TextureView,
	pipeline: &wgpu::RenderPipeline,
	bind_groups: &[&wgpu::BindGroup],
	timestamp_writes: Option<wgpu::RenderPassTimestampWrites<'_>>,
) {
	let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
		label: Some("leptoskit_3d post pass"),
		color_attachments: &[Some(wgpu::RenderPassColorAttachment {
			view: target,
			depth_slice: None,
			resolve_target: None,
			ops: wgpu::Operations {
				load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
				store: wgpu::StoreOp::Store,
			},
		})],
		depth_stencil_attachment: None,
		timestamp_writes,
		occlusion_query_set: None,
		multiview_mask: None,
	});
	pass.set_pipeline(pipeline);

	for (index, group) in (0..).zip(bind_groups) {
		pass.set_bind_group(index, *group, &[]);
	}

	pass.draw(0..3, 0..1);
}

fn fullscreen_pipeline(
	device: &wgpu::Device,
	layout: &wgpu::PipelineLayout,
	shader: &wgpu::ShaderModule,
	fragment_entry: &'static str,
	format: wgpu::TextureFormat,
	label: &'static str,
) -> wgpu::RenderPipeline {
	device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
		label: Some(label),
		layout: Some(layout),
		vertex: wgpu::VertexState {
			module: shader,
			entry_point: Some("vs_fullscreen"),
			compilation_options: wgpu::PipelineCompilationOptions::default(),
			buffers: &[],
		},
		primitive: wgpu::PrimitiveState::default(),
		depth_stencil: None,
		multisample: wgpu::MultisampleState::default(),
		fragment: Some(wgpu::FragmentState {
			module: shader,
			entry_point: Some(fragment_entry),
			compilation_options: wgpu::PipelineCompilationOptions::default(),
			targets: &[Some(wgpu::ColorTargetState {
				format,
				blend: None,
				write_mask: wgpu::ColorWrites::ALL,
			})],
		}),
		multiview_mask: None,
		cache: None,
	})
}

fn uniform_entry(binding: u32, visibility: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry {
	wgpu::BindGroupLayoutEntry {
		binding,
		visibility,
		ty: wgpu::BindingType::Buffer {
			ty: wgpu::BufferBindingType::Uniform,
			has_dynamic_offset: false,
			min_binding_size: None,
		},
		count: None,
	}
}

fn texture_entry(binding: u32, visibility: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry {
	wgpu::BindGroupLayoutEntry {
		binding,
		visibility,
		ty: wgpu::BindingType::Texture {
			sample_type: wgpu::TextureSampleType::Float { filterable: true },
			view_dimension: wgpu::TextureViewDimension::D2,
			multisampled: false,
		},
		count: None,
	}
}

fn storage_entry(
	binding: u32,
	visibility: wgpu::ShaderStages,
	read_only: bool,
) -> wgpu::BindGroupLayoutEntry {
	wgpu::BindGroupLayoutEntry {
		binding,
		visibility,
		ty: wgpu::BindingType::Buffer {
			ty: wgpu::BufferBindingType::Storage { read_only },
			has_dynamic_offset: false,
			min_binding_size: None,
		},
		count: None,
	}
}

fn create_black_dummy_view(device: &wgpu::Device, queue: &wgpu::Queue) -> wgpu::TextureView {
	let black_tex = device.create_texture(&wgpu::TextureDescriptor {
		label: Some("leptoskit_3d post black"),
		size: wgpu::Extent3d {
			width: 1,
			height: 1,
			depth_or_array_layers: 1,
		},
		mip_level_count: 1,
		sample_count: 1,
		dimension: wgpu::TextureDimension::D2,
		format: wgpu::TextureFormat::Rgba16Float,
		usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
		view_formats: &[],
	});
	queue.write_texture(
		wgpu::TexelCopyTextureInfo {
			texture: &black_tex,
			mip_level: 0,
			origin: wgpu::Origin3d::ZERO,
			aspect: wgpu::TextureAspect::All,
		},
		&[0_u8; 8],
		wgpu::TexelCopyBufferLayout {
			offset: 0,
			bytes_per_row: Some(8),
			rows_per_image: None,
		},
		black_tex.size(),
	);
	black_tex.create_view(&wgpu::TextureViewDescriptor::default())
}

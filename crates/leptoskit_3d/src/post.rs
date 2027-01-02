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

/// GPU pipelines and persistent temporal exposure state for HDR post-processing.
pub(crate) struct HdrPostProcessor {
	shader: wgpu::ShaderModule,
	hist_bgl: wgpu::BindGroupLayout,
	hist_build_pipeline: wgpu::ComputePipeline,
	hist_avg_pipeline: wgpu::ComputePipeline,
	post_bgl: wgpu::BindGroupLayout,
	post_layout: wgpu::PipelineLayout,
	prefilter_pipeline: wgpu::RenderPipeline,
	downsample_pipeline: wgpu::RenderPipeline,
	upsample_pipeline: wgpu::RenderPipeline,
	composite_pipelines: HashMap<wgpu::TextureFormat, wgpu::RenderPipeline>,
	sampler: wgpu::Sampler,
	hist_params_buf: wgpu::Buffer,
	histogram_buf: wgpu::Buffer,
	exposure_buf: wgpu::Buffer,
	post_params_buf: wgpu::Buffer,
	post_params_stride: usize,
	post_params_staging: Vec<u8>,
	black_dummy_view: wgpu::TextureView,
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

		let hist_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
			label: Some("leptoskit_3d hist bgl"),
			entries: &[
				uniform_entry(0, wgpu::ShaderStages::COMPUTE),
				texture_entry(1, wgpu::ShaderStages::COMPUTE),
				storage_entry(2, wgpu::ShaderStages::COMPUTE, false),
				storage_entry(3, wgpu::ShaderStages::COMPUTE, false),
			],
		});
		let hist_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
			label: Some("leptoskit_3d hist layout"),
			bind_group_layouts: &[Some(&hist_bgl)],
			immediate_size: 0,
		});
		let hist_build_pipeline =
			device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
				label: Some("leptoskit_3d hist build"),
				layout: Some(&hist_layout),
				module: &shader,
				entry_point: Some("cs_histogram_build"),
				compilation_options: wgpu::PipelineCompilationOptions::default(),
				cache: None,
			});
		let hist_avg_pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
			label: Some("leptoskit_3d hist avg"),
			layout: Some(&hist_layout),
			module: &shader,
			entry_point: Some("cs_histogram_average"),
			compilation_options: wgpu::PipelineCompilationOptions::default(),
			cache: None,
		});

		let post_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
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
		let post_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
			label: Some("leptoskit_3d post layout"),
			bind_group_layouts: &[Some(&post_bgl)],
			immediate_size: 0,
		});

		let prefilter_pipeline = fullscreen_pipeline(
			device,
			&post_layout,
			&shader,
			"fs_bloom_prefilter",
			wgpu::TextureFormat::Rgba16Float,
			"leptoskit_3d bloom prefilter",
		);
		let downsample_pipeline = fullscreen_pipeline(
			device,
			&post_layout,
			&shader,
			"fs_bloom_downsample",
			wgpu::TextureFormat::Rgba16Float,
			"leptoskit_3d bloom downsample",
		);
		let upsample_pipeline = fullscreen_pipeline(
			device,
			&post_layout,
			&shader,
			"fs_bloom_upsample",
			wgpu::TextureFormat::Rgba16Float,
			"leptoskit_3d bloom upsample",
		);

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
			post_bgl,
			post_layout,
			prefilter_pipeline,
			downsample_pipeline,
			upsample_pipeline,
			composite_pipelines: HashMap::new(),
			sampler,
			hist_params_buf,
			histogram_buf,
			exposure_buf,
			post_params_buf,
			post_params_stride,
			post_params_staging,
			black_dummy_view,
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
					TransientTextureDesc::render_target(w, h, wgpu::TextureFormat::Rgba16Float),
				);
				graph.add_pass(
					format!("bloom_down_{i}"),
					PassKind::Render,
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
					TransientTextureDesc::render_target(uw, uh, wgpu::TextureFormat::Rgba16Float),
				);
				graph.add_pass(
					format!("bloom_up_{i}"),
					PassKind::Render,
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

		let ts = profiler.and_then(|p| p.compute_pass_timestamps("auto_exposure_histogram"));
		let mut cpass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
			label: Some("leptoskit_3d auto exposure"),
			timestamp_writes: ts,
		});
		cpass.set_pipeline(&self.hist_build_pipeline);
		cpass.set_bind_group(0, &bg, &[]);
		cpass.dispatch_workgroups(size[0].div_ceil(16), size[1].div_ceil(16), 1);
		cpass.set_pipeline(&self.hist_avg_pipeline);
		cpass.dispatch_workgroups(1, 1, 1);
	}

	/// Executes auto-exposure, Dual-Kawase bloom pyramid, and filmic composite
	/// from `hdr_view` into `target_view`. What [`Self::expose`] was given, if it is
	/// `exposed`, takes the place of auto-exposure.
	#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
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
		let meters = profiler.as_deref_mut();
		self.meter(gpu, encoder, hdr_view, size, dt, config, exposed, meters);

		// 2. Stage all Dual-Kawase bloom + composite uniforms into one reusable buffer.
		let down_count = bloom_resources.len().div_ceil(2);
		let down_slice = &bloom_resources[..down_count];
		let up_slice = &bloom_resources[down_count..];
		let has_bloom = config.bloom.enabled && !down_slice.is_empty();
		let encode_srgb = if target_format.is_srgb() { 0.0 } else { 1.0 };

		let mut slots_used = 0_usize;
		let mut down_dims = Vec::with_capacity(down_slice.len());

		if has_bloom {
			let mut src_w = size[0].max(1);
			let mut src_h = size[1].max(1);

			for _ in down_slice {
				let dst_w = (src_w / 2).max(1);
				let dst_h = (src_h / 2).max(1);
				down_dims.push((dst_w, dst_h));
				let params = PostParams {
					texel_bloom: [
						1.0 / src_w as f32,
						1.0 / src_h as f32,
						config.bloom.threshold,
						config.bloom.soft_knee,
					],
					composite: [0.0; 4],
					flags: [0.0, 0.0, 1.0, 0.0],
				};
				self.stage_post_params(slots_used, &params);
				slots_used += 1;
				src_w = dst_w;
				src_h = dst_h;
			}

			let (mut lower_w, mut lower_h) = (src_w, src_h);

			for step in 0..up_slice.len() {
				let target_level = down_slice.len() - 2 - step;
				let params = PostParams {
					texel_bloom: [1.0 / lower_w as f32, 1.0 / lower_h as f32, 0.0, 0.0],
					composite: [0.0; 4],
					flags: [0.0, 0.0, 1.5, 0.0],
				};
				self.stage_post_params(slots_used, &params);
				slots_used += 1;
				(lower_w, lower_h) = down_dims[target_level];
			}
		}

		let composite_slot = slots_used;
		let comp_params = PostParams {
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
		};
		self.stage_post_params(composite_slot, &comp_params);
		slots_used += 1;

		let upload_bytes = slots_used * self.post_params_stride;
		gpu.queue().write_buffer(
			&self.post_params_buf,
			0,
			&self.post_params_staging[..upload_bytes],
		);

		let mut bloom_final_view: &wgpu::TextureView = &self.black_dummy_view;

		if has_bloom {
			let mut src_view = hdr_view;

			for (i, &res_id) in down_slice.iter().enumerate() {
				let dst_view = pool.view(slot_to_pool[compiled.resource_slots[&res_id]]);
				let bg = self.create_post_bg(device, i, src_view, &self.black_dummy_view);
				let pipeline = if i == 0 {
					&self.prefilter_pipeline
				} else {
					&self.downsample_pipeline
				};
				let ts = profiler
					.as_deref_mut()
					.and_then(|p| p.render_pass_timestamps(format!("bloom_down_{i}")));
				draw_fullscreen(encoder, dst_view, pipeline, &[&bg], ts);
				src_view = dst_view;
			}

			bloom_final_view = src_view;

			if !up_slice.is_empty() {
				let mut lower_view = src_view;

				for (step, &up_res) in up_slice.iter().enumerate() {
					let target_level = down_slice.len() - 2 - step;
					let base_res = down_slice[target_level];
					let base_view = pool.view(slot_to_pool[compiled.resource_slots[&base_res]]);
					let dst_view = pool.view(slot_to_pool[compiled.resource_slots[&up_res]]);
					let bg =
						self.create_post_bg(device, down_slice.len() + step, lower_view, base_view);
					let ts = profiler
						.as_deref_mut()
						.and_then(|p| p.render_pass_timestamps(format!("bloom_up_{target_level}")));
					draw_fullscreen(encoder, dst_view, &self.upsample_pipeline, &[&bg], ts);
					lower_view = dst_view;
					bloom_final_view = dst_view;
				}
			}
		}

		// 3. Final HDR -> display composite & filmic tonemapping pass.
		let bg = self.create_post_bg(device, composite_slot, hdr_view, bloom_final_view);

		if let Some(settings) = &config.local_exposure {
			let local = self
				.local_exposure
				.get_or_insert_with(|| LocalExposurePass::new(device, &self.post_bgl));
			let steps_profiler = profiler.as_deref_mut();
			local.record(gpu, encoder, &bg, settings, size, steps_profiler);

			let (pipeline, surroundings) = local.composite(device, target_format);
			let timestamps = profiler.and_then(|p| p.render_pass_timestamps("hdr_composite"));
			let groups = [&bg, surroundings];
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
		draw_fullscreen(encoder, target_view, composite_pipeline, &[&bg], ts);
	}

	fn stage_post_params(&mut self, slot: usize, params: &PostParams) {
		debug_assert!(slot < MAX_POST_SLOTS);
		let bytes = bytemuck::bytes_of(params);
		let offset = slot * self.post_params_stride;
		self.post_params_staging[offset..offset + bytes.len()].copy_from_slice(bytes);
	}

	fn create_post_bg(
		&self,
		device: &wgpu::Device,
		slot: usize,
		src: &wgpu::TextureView,
		aux: &wgpu::TextureView,
	) -> wgpu::BindGroup {
		device.create_bind_group(&wgpu::BindGroupDescriptor {
			label: None,
			layout: &self.post_bgl,
			entries: &[
				wgpu::BindGroupEntry {
					binding: 0,
					resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
						buffer: &self.post_params_buf,
						offset: (slot * self.post_params_stride) as u64,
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
					resource: wgpu::BindingResource::Sampler(&self.sampler),
				},
				wgpu::BindGroupEntry {
					binding: 4,
					resource: self.exposure_buf.as_entire_binding(),
				},
			],
		})
	}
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

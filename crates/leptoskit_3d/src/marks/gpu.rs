//! GPU buffer management, pipeline caching, and pass recording for surface marks.

use std::collections::HashMap;

use xxhash_rust::xxh3::xxh3_64;

use super::GpuMark;
use super::MARK_VIEW_STRIDE;
use super::MAX_COMPAT_MARKS;
use super::MAX_SURFACE_MARKS;
use super::MarkViewUniform;
use super::resolve_single_mark;
use crate::asset::Aabb;
use crate::gpu::Gpu;
use crate::gpu::Shared;
use crate::gpu::uniform_entry;
use crate::renderer::GLOBALS_STRIDE;
use crate::renderer::MAX_VIEWS;
use crate::renderer::ViewParams;
use crate::world::World;

const CUBE_INDEX_COUNT: u32 = 36;
const COMPAT_QUAD_VERTICES: u32 = 4;
const COMPAT_DEPTH_BIAS_CONSTANT: i32 = -2;
const COUNT_HASH_SHIFT: u32 = 48;

/// Unit cube corners `[-1, 1]^3` (8 vertices).
const CUBE_VERTICES: [[f32; 3]; 8] = [
	[-1.0, -1.0, -1.0],
	[1.0, -1.0, -1.0],
	[1.0, 1.0, -1.0],
	[-1.0, 1.0, -1.0],
	[-1.0, -1.0, 1.0],
	[1.0, -1.0, 1.0],
	[1.0, 1.0, 1.0],
	[-1.0, 1.0, 1.0],
];

/// Outward-facing CCW triangle indices for the unit cube (36 indices, 12 triangles).
const CUBE_INDICES: [u16; 36] = [
	4, 5, 6, 4, 6, 7, 1, 0, 3, 1, 3, 2, 5, 1, 2, 5, 2, 6, 0, 4, 7, 0, 7, 3, 7, 6, 2, 7, 2, 3, 0, 1,
	5, 0, 5, 4,
];

/// Instance indices `0..32` for the WebGL2 compat quad fallback.
const COMPAT_INSTANCE_IDS: [u32; MAX_COMPAT_MARKS] = [
	0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25,
	26, 27, 28, 29, 30, 31,
];

#[derive(Clone, Copy)]
struct CandidateMark {
	gpu: GpuMark,
	dist_sq: f32,
	sort_order: i16,
	order: u64,
}

/// Whether the GPU runs the modern depth-reconstructed OBB decal pass or the
/// WebGL2 / Compat tangent-plane quad fallback.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MarksMode {
	Modern,
	Compat,
}

/// Active GPU resources for rendering surface marks in one frame.
#[derive(Clone, Copy)]
pub(crate) struct PreparedMarks<'a> {
	pub mode: MarksMode,
	pub count: u32,
	/// Samples of the colour texture the pipeline draws on.
	pub color_samples: u32,
	pub pipeline: &'a wgpu::RenderPipeline,
	pub bind_group: &'a wgpu::BindGroup,
	pub cube_corners: &'a wgpu::Buffer,
	pub cube_indices: &'a wgpu::Buffer,
	pub compat_instances: &'a wgpu::Buffer,
}

/// Persistent GPU resources and reusable scratch buffers for surface marks.
///
/// Created lazily on first frame with active marks so scenes with zero marks
/// incur zero memory and zero GPU overhead.
pub(crate) struct MarksRenderer {
	mode: MarksMode,
	cube_corners: wgpu::Buffer,
	cube_indices: wgpu::Buffer,
	compat_instances: wgpu::Buffer,
	view_buf: wgpu::Buffer,
	marks_buf: wgpu::Buffer,
	modern_layout: Option<wgpu::BindGroupLayout>,
	modern_msaa_layout: Option<wgpu::BindGroupLayout>,
	compat_layout: Option<wgpu::BindGroupLayout>,
	modern_shader: Option<wgpu::ShaderModule>,
	modern_msaa_shader: Option<wgpu::ShaderModule>,
	compat_shader: Option<wgpu::ShaderModule>,
	pipelines: HashMap<(wgpu::TextureFormat, u32, bool), wgpu::RenderPipeline>,
	cached_depth_bg: Option<(u32, wgpu::TextureView, wgpu::BindGroup)>,
	cached_compat_bg: Option<wgpu::BindGroup>,
	candidates: Vec<CandidateMark>,
	gpu_marks: Vec<GpuMark>,
	last_hash: u64,
	active_count: u32,
	changed_this_frame: bool,
}

impl MarksRenderer {
	pub fn new(gpu: &Gpu) -> Self {
		use wgpu::util::DeviceExt;

		let device = gpu.device();
		let caps = gpu.capabilities();
		let mode = if caps.is_modern()
			&& caps.supports_storage_in_fragment
			&& gpu.backend() != wgpu::Backend::Gl
		{
			MarksMode::Modern
		} else {
			MarksMode::Compat
		};

		let cube_corners = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
			label: Some("leptoskit_3d marks cube vb"),
			contents: bytemuck::cast_slice(&CUBE_VERTICES),
			usage: wgpu::BufferUsages::VERTEX,
		});
		let cube_indices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
			label: Some("leptoskit_3d marks cube ib"),
			contents: bytemuck::cast_slice(&CUBE_INDICES),
			usage: wgpu::BufferUsages::INDEX,
		});
		let compat_instances = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
			label: Some("leptoskit_3d marks compat instances"),
			contents: bytemuck::cast_slice(&COMPAT_INSTANCE_IDS),
			usage: wgpu::BufferUsages::VERTEX,
		});
		let view_buf = device.create_buffer(&wgpu::BufferDescriptor {
			label: Some("leptoskit_3d marks views"),
			size: MARK_VIEW_STRIDE * MAX_VIEWS as u64,
			usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
			mapped_at_creation: false,
		});
		let marks_buf = create_marks_buffer(device, mode);

		Self {
			mode,
			cube_corners,
			cube_indices,
			compat_instances,
			view_buf,
			marks_buf,
			modern_layout: None,
			modern_msaa_layout: None,
			compat_layout: None,
			modern_shader: None,
			modern_msaa_shader: None,
			compat_shader: None,
			pipelines: HashMap::new(),
			cached_depth_bg: None,
			cached_compat_bg: None,
			candidates: Vec::with_capacity(MAX_SURFACE_MARKS),
			gpu_marks: Vec::with_capacity(MAX_SURFACE_MARKS),
			last_hash: 0,
			active_count: 0,
			changed_this_frame: false,
		}
	}

	pub fn mode(&self) -> MarksMode {
		self.mode
	}

	pub fn active_count(&self) -> u32 {
		self.active_count
	}

	pub fn changed_this_frame(&self) -> bool {
		self.changed_this_frame
	}

	/// Resolves visible marks, enforces the tier cap, uploads changed mark data
	/// to the GPU with zero heap allocations, and returns the active mark count.
	pub fn prepare(
		&mut self,
		gpu: &Gpu,
		world: &World,
		views: &[ViewParams],
		sees: impl Fn(&Aabb) -> bool,
	) -> u32 {
		let max_allowed = match self.mode {
			MarksMode::Modern => world.marks.budget().max_marks.min(MAX_SURFACE_MARKS),
			MarksMode::Compat => world.marks.budget().max_marks.min(MAX_COMPAT_MARKS),
		};

		self.candidates.clear();
		self.gpu_marks.clear();

		if max_allowed == 0 || world.marks.is_empty() || views.is_empty() {
			self.changed_this_frame = self.active_count != 0;
			self.active_count = 0;
			self.last_hash = 0;

			return 0;
		}

		let eye = views[0].view.inverse().w_axis.truncate();

		for entry in &world.marks.entries {
			if let Some((gpu_mark, bounds, center)) = resolve_single_mark(world, &entry.mark)
				&& sees(&bounds)
			{
				self.candidates.push(CandidateMark {
					gpu: gpu_mark,
					dist_sq: center.distance_squared(eye),
					sort_order: entry.mark.sort_order,
					order: entry.order,
				});
			}
		}

		cap_and_sort_candidates(&mut self.candidates, max_allowed);

		for candidate in &self.candidates {
			self.gpu_marks.push(candidate.gpu);
		}

		self.upload_active(gpu)
	}

	/// Uploads the resolved marks when they differ from what the GPU holds, and
	/// notes whether this frame shows other marks than the last.
	fn upload_active(&mut self, gpu: &Gpu) -> u32 {
		let count = self.gpu_marks.len() as u32;
		self.changed_this_frame = count != self.active_count;
		self.active_count = count;

		// The buffer keeps what it held, so marks that come back into view
		// unchanged need no upload.
		if count == 0 {
			return 0;
		}

		let bytes: &[u8] = bytemuck::cast_slice(&self.gpu_marks);
		let hash = xxh3_64(bytes) ^ (u64::from(count) << COUNT_HASH_SHIFT);

		if hash != self.last_hash {
			gpu.queue().write_buffer(&self.marks_buf, 0, bytes);
			self.last_hash = hash;
			self.changed_this_frame = true;
		}

		count
	}

	/// Uploads per-view inverse projection matrices matching `drawn_views`.
	pub fn write_views(&self, gpu: &Gpu, views: &[ViewParams]) {
		let mut bytes = [0_u8; MARK_VIEW_STRIDE as usize * MAX_VIEWS];

		for (index, view) in views.iter().take(MAX_VIEWS).enumerate() {
			let vp = view.projection.as_dmat4() * view.view.as_dmat4();
			let uniform = MarkViewUniform {
				inv_view_proj: vp.inverse().as_mat4().to_cols_array_2d(),
			};
			let start = index * MARK_VIEW_STRIDE as usize;
			bytes[start..start + size_of::<MarkViewUniform>()]
				.copy_from_slice(bytemuck::bytes_of(&uniform));
		}

		let byte_len = MARK_VIEW_STRIDE as usize * views.len().min(MAX_VIEWS);
		gpu.queue()
			.write_buffer(&self.view_buf, 0, &bytes[..byte_len]);
	}

	/// Ensures pipeline and bind group are ready for the target formats and depth view.
	#[allow(clippy::too_many_arguments)]
	pub fn prepare_draw(
		&mut self,
		gpu: &Gpu,
		shared: &Shared,
		format: wgpu::TextureFormat,
		color_samples: u32,
		depth_samples: u32,
		stencil: bool,
		depth_view: Option<&wgpu::TextureView>,
	) -> Option<PreparedMarks<'_>> {
		if self.active_count == 0 {
			return None;
		}

		let device = gpu.device();

		match self.mode {
			MarksMode::Modern => {
				let depth_view = depth_view?;
				let msaa_depth = depth_samples > 1;
				self.ensure_modern_layout(device, msaa_depth);
				self.ensure_modern_pipeline(device, shared, format, color_samples, msaa_depth);
				self.ensure_modern_bg(device, depth_samples, depth_view);
				let pipeline = self.pipelines.get(&(format, color_samples, msaa_depth))?;
				let bind_group = &self.cached_depth_bg.as_ref()?.2;

				Some(self.build_prepared(color_samples, pipeline, bind_group))
			}
			MarksMode::Compat => {
				self.ensure_compat_layout(device);
				self.ensure_compat_pipeline(device, shared, format, color_samples, stencil);
				self.ensure_compat_bg(device);
				let pipeline = self.pipelines.get(&(format, color_samples, stencil))?;
				let bind_group = self.cached_compat_bg.as_ref()?;

				Some(self.build_prepared(color_samples, pipeline, bind_group))
			}
		}
	}

	fn build_prepared<'a>(
		&'a self,
		color_samples: u32,
		pipeline: &'a wgpu::RenderPipeline,
		bind_group: &'a wgpu::BindGroup,
	) -> PreparedMarks<'a> {
		PreparedMarks {
			mode: self.mode,
			count: self.active_count,
			color_samples,
			pipeline,
			bind_group,
			cube_corners: &self.cube_corners,
			cube_indices: &self.cube_indices,
			compat_instances: &self.compat_instances,
		}
	}

	fn ensure_modern_layout(&mut self, device: &wgpu::Device, msaa: bool) {
		let slot = if msaa {
			&mut self.modern_msaa_layout
		} else {
			&mut self.modern_layout
		};

		if slot.is_some() {
			return;
		}

		*slot = Some(create_modern_layout(device, msaa));
	}

	fn ensure_modern_bg(
		&mut self,
		device: &wgpu::Device,
		samples: u32,
		depth_view: &wgpu::TextureView,
	) {
		let hit = self
			.cached_depth_bg
			.as_ref()
			.is_some_and(|(cached_samples, view, _)| {
				*cached_samples == samples && view == depth_view
			});

		if hit {
			return;
		}

		let layout = if samples > 1 {
			self.modern_msaa_layout.as_ref().expect("msaa layout")
		} else {
			self.modern_layout.as_ref().expect("modern layout")
		};

		let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
			label: Some("leptoskit_3d marks"),
			layout,
			entries: &[
				wgpu::BindGroupEntry {
					binding: 0,
					resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
						buffer: &self.view_buf,
						offset: 0,
						size: wgpu::BufferSize::new(size_of::<MarkViewUniform>() as u64),
					}),
				},
				wgpu::BindGroupEntry {
					binding: 1,
					resource: self.marks_buf.as_entire_binding(),
				},
				wgpu::BindGroupEntry {
					binding: 2,
					resource: wgpu::BindingResource::TextureView(depth_view),
				},
			],
		});
		self.cached_depth_bg = Some((samples, depth_view.clone(), bg));
	}

	fn ensure_modern_pipeline(
		&mut self,
		device: &wgpu::Device,
		shared: &Shared,
		format: wgpu::TextureFormat,
		color_samples: u32,
		msaa_depth: bool,
	) {
		let key = (format, color_samples, msaa_depth);

		if self.pipelines.contains_key(&key) {
			return;
		}

		let (module, layout_bgl, fs_entry) = if msaa_depth {
			let shader = self.modern_msaa_shader.get_or_insert_with(|| {
				create_shader(
					device,
					"leptoskit_3d marks msaa",
					crate::shader::marks_msaa_source(),
				)
			});
			(
				&*shader,
				self.modern_msaa_layout.as_ref().expect("msaa layout"),
				"fs_mark_msaa",
			)
		} else {
			let shader = self.modern_shader.get_or_insert_with(|| {
				create_shader(
					device,
					"leptoskit_3d marks",
					crate::shader::marks_modern_source(),
				)
			});
			(
				&*shader,
				self.modern_layout.as_ref().expect("modern layout"),
				"fs_mark",
			)
		};

		let pipeline = build_modern_pipeline(
			device,
			shared,
			layout_bgl,
			module,
			fs_entry,
			format,
			color_samples,
		);
		self.pipelines.insert(key, pipeline);
	}

	fn ensure_compat_layout(&mut self, device: &wgpu::Device) {
		if self.compat_layout.is_some() {
			return;
		}

		let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
			label: Some("leptoskit_3d marks compat"),
			entries: &[uniform_entry(
				0,
				wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
				false,
			)],
		});
		self.compat_layout = Some(layout);
	}

	fn ensure_compat_bg(&mut self, device: &wgpu::Device) {
		if self.cached_compat_bg.is_some() {
			return;
		}

		let layout = self.compat_layout.as_ref().expect("compat layout");
		let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
			label: Some("leptoskit_3d marks compat"),
			layout,
			entries: &[wgpu::BindGroupEntry {
				binding: 0,
				resource: self.marks_buf.as_entire_binding(),
			}],
		});
		self.cached_compat_bg = Some(bg);
	}

	fn ensure_compat_pipeline(
		&mut self,
		device: &wgpu::Device,
		shared: &Shared,
		format: wgpu::TextureFormat,
		samples: u32,
		stencil: bool,
	) {
		let key = (format, samples, stencil);

		if self.pipelines.contains_key(&key) {
			return;
		}

		let module = self.compat_shader.get_or_insert_with(|| {
			create_shader(
				device,
				"leptoskit_3d marks compat",
				crate::shader::marks_compat_source(),
			)
		});
		let layout_bgl = self.compat_layout.as_ref().expect("compat layout");
		let pipeline =
			build_compat_pipeline(device, shared, layout_bgl, module, format, samples, stencil);
		self.pipelines.insert(key, pipeline);
	}
}

fn create_marks_buffer(device: &wgpu::Device, mode: MarksMode) -> wgpu::Buffer {
	let (size, usage) = match mode {
		MarksMode::Modern => (
			(MAX_SURFACE_MARKS * size_of::<GpuMark>()) as u64,
			wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
		),
		MarksMode::Compat => (
			(MAX_COMPAT_MARKS * size_of::<GpuMark>()) as u64,
			wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
		),
	};

	device.create_buffer(&wgpu::BufferDescriptor {
		label: Some("leptoskit_3d marks data"),
		size,
		usage,
		mapped_at_creation: false,
	})
}

fn create_shader(device: &wgpu::Device, label: &str, source: String) -> wgpu::ShaderModule {
	device.create_shader_module(wgpu::ShaderModuleDescriptor {
		label: Some(label),
		source: wgpu::ShaderSource::Wgsl(source.into()),
	})
}

fn create_modern_layout(device: &wgpu::Device, msaa: bool) -> wgpu::BindGroupLayout {
	let label = if msaa {
		"leptoskit_3d marks msaa"
	} else {
		"leptoskit_3d marks"
	};

	device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
		label: Some(label),
		entries: &[
			uniform_entry(0, wgpu::ShaderStages::FRAGMENT, true),
			wgpu::BindGroupLayoutEntry {
				binding: 1,
				visibility: wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
				ty: wgpu::BindingType::Buffer {
					ty: wgpu::BufferBindingType::Storage { read_only: true },
					has_dynamic_offset: false,
					min_binding_size: None,
				},
				count: None,
			},
			wgpu::BindGroupLayoutEntry {
				binding: 2,
				visibility: wgpu::ShaderStages::FRAGMENT,
				ty: wgpu::BindingType::Texture {
					sample_type: wgpu::TextureSampleType::Depth,
					view_dimension: wgpu::TextureViewDimension::D2,
					multisampled: msaa,
				},
				count: None,
			},
		],
	})
}

fn color_blend_target(format: wgpu::TextureFormat) -> [Option<wgpu::ColorTargetState>; 1] {
	[Some(wgpu::ColorTargetState {
		format,
		blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
		write_mask: wgpu::ColorWrites::ALL,
	})]
}

fn build_modern_pipeline(
	device: &wgpu::Device,
	shared: &Shared,
	layout_bgl: &wgpu::BindGroupLayout,
	module: &wgpu::ShaderModule,
	fs_entry: &str,
	format: wgpu::TextureFormat,
	color_samples: u32,
) -> wgpu::RenderPipeline {
	let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
		label: Some("leptoskit_3d marks"),
		bind_group_layouts: &[Some(&shared.globals_layout), Some(layout_bgl)],
		immediate_size: 0,
	});
	let attrs = wgpu::vertex_attr_array![0 => Float32x3];
	let targets = color_blend_target(format);

	device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
		label: Some("leptoskit_3d marks"),
		layout: Some(&pipeline_layout),
		vertex: wgpu::VertexState {
			module,
			entry_point: Some("vs_mark"),
			compilation_options: wgpu::PipelineCompilationOptions::default(),
			buffers: &[Some(wgpu::VertexBufferLayout {
				array_stride: size_of::<[f32; 3]>() as u64,
				step_mode: wgpu::VertexStepMode::Vertex,
				attributes: &attrs,
			})],
		},
		primitive: wgpu::PrimitiveState {
			topology: wgpu::PrimitiveTopology::TriangleList,
			front_face: wgpu::FrontFace::Ccw,
			cull_mode: Some(wgpu::Face::Front),
			..wgpu::PrimitiveState::default()
		},
		depth_stencil: None,
		multisample: wgpu::MultisampleState {
			count: color_samples,
			..wgpu::MultisampleState::default()
		},
		fragment: Some(wgpu::FragmentState {
			module,
			entry_point: Some(fs_entry),
			compilation_options: wgpu::PipelineCompilationOptions::default(),
			targets: &targets,
		}),
		multiview_mask: None,
		cache: None,
	})
}

fn build_compat_pipeline(
	device: &wgpu::Device,
	shared: &Shared,
	layout_bgl: &wgpu::BindGroupLayout,
	module: &wgpu::ShaderModule,
	format: wgpu::TextureFormat,
	samples: u32,
	stencil: bool,
) -> wgpu::RenderPipeline {
	let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
		label: Some("leptoskit_3d marks compat"),
		bind_group_layouts: &[Some(&shared.globals_layout), Some(layout_bgl)],
		immediate_size: 0,
	});
	let depth_format = if stencil {
		crate::upload::DEPTH_STENCIL_FORMAT
	} else {
		crate::upload::DEPTH_FORMAT
	};
	let compat_attrs = wgpu::vertex_attr_array![0 => Uint32];
	let targets = color_blend_target(format);

	device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
		label: Some("leptoskit_3d marks compat"),
		layout: Some(&pipeline_layout),
		vertex: wgpu::VertexState {
			module,
			entry_point: Some("vs_mark_compat"),
			compilation_options: wgpu::PipelineCompilationOptions::default(),
			buffers: &[Some(wgpu::VertexBufferLayout {
				array_stride: size_of::<u32>() as u64,
				step_mode: wgpu::VertexStepMode::Instance,
				attributes: &compat_attrs,
			})],
		},
		primitive: wgpu::PrimitiveState {
			topology: wgpu::PrimitiveTopology::TriangleStrip,
			cull_mode: None,
			..wgpu::PrimitiveState::default()
		},
		depth_stencil: Some(wgpu::DepthStencilState {
			format: depth_format,
			depth_write_enabled: Some(false),
			depth_compare: Some(wgpu::CompareFunction::LessEqual),
			stencil: wgpu::StencilState::default(),
			bias: wgpu::DepthBiasState {
				constant: COMPAT_DEPTH_BIAS_CONSTANT,
				slope_scale: -1.0,
				clamp: 0.0,
			},
		}),
		multisample: wgpu::MultisampleState {
			count: samples,
			..wgpu::MultisampleState::default()
		},
		fragment: Some(wgpu::FragmentState {
			module,
			entry_point: Some("fs_mark_compat"),
			compilation_options: wgpu::PipelineCompilationOptions::default(),
			targets: &targets,
		}),
		multiview_mask: None,
		cache: None,
	})
}

fn cap_and_sort_candidates(candidates: &mut Vec<CandidateMark>, max_allowed: usize) {
	if candidates.len() > max_allowed {
		let cmp_priority = |left: &CandidateMark, right: &CandidateMark| {
			left.dist_sq
				.total_cmp(&right.dist_sq)
				.then_with(|| right.sort_order.cmp(&left.sort_order))
				.then_with(|| right.order.cmp(&left.order))
		};
		candidates.select_nth_unstable_by(max_allowed, cmp_priority);
		candidates.truncate(max_allowed);
	}

	candidates.sort_unstable_by(|left, right| {
		left.sort_order
			.cmp(&right.sort_order)
			.then_with(|| left.order.cmp(&right.order))
	});
}

/// Records the modern screen-space OBB decal pass for views in `range`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn record_modern_marks_pass(
	encoder: &mut wgpu::CommandEncoder,
	color_view: &wgpu::TextureView,
	globals: &wgpu::BindGroup,
	views: &[ViewParams],
	range: std::ops::Range<usize>,
	marks: &PreparedMarks<'_>,
	timestamp_writes: Option<wgpu::RenderPassTimestampWrites<'_>>,
) {
	let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
		label: Some("leptoskit_3d surface marks"),
		color_attachments: &[Some(wgpu::RenderPassColorAttachment {
			view: color_view,
			depth_slice: None,
			resolve_target: None,
			ops: wgpu::Operations {
				load: wgpu::LoadOp::Load,
				store: wgpu::StoreOp::Store,
			},
		})],
		depth_stencil_attachment: None,
		timestamp_writes,
		occlusion_query_set: None,
		multiview_mask: None,
	});

	pass.set_pipeline(marks.pipeline);
	pass.set_vertex_buffer(0, marks.cube_corners.slice(..));
	pass.set_index_buffer(marks.cube_indices.slice(..), wgpu::IndexFormat::Uint16);

	for index in range {
		let [view_x, view_y, view_w, view_h] = views[index].viewport;
		pass.set_viewport(view_x, view_y, view_w, view_h, 0.0, 1.0);
		let global_offset = (index as u64 * GLOBALS_STRIDE) as u32;
		let view_offset = (index as u64 * MARK_VIEW_STRIDE) as u32;
		pass.set_bind_group(0, globals, &[global_offset]);
		pass.set_bind_group(1, marks.bind_group, &[view_offset]);
		pass.draw_indexed(0..CUBE_INDEX_COUNT, 0, 0..marks.count);
	}
}

/// Records the WebGL2 / Compat tangent-quad decal draw inside the active pass.
pub(crate) fn record_compat_marks<'a>(pass: &mut wgpu::RenderPass<'a>, marks: &PreparedMarks<'a>) {
	pass.set_pipeline(marks.pipeline);
	pass.set_vertex_buffer(0, marks.compat_instances.slice(..));
	pass.set_bind_group(1, marks.bind_group, &[]);
	pass.draw(0..COMPAT_QUAD_VERTICES, 0..marks.count);
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
	use glam::Mat4;
	use glam::Vec3;

	use super::*;
	use crate::marks::MarkAnchor;
	use crate::marks::MarkKind;
	use crate::marks::SurfaceMark;

	#[test]
	fn marks_report_a_change_once_and_then_settle() {
		let gpu = match Gpu::headless() {
			Ok(gpu) => gpu,
			Err(error) if error.is_unavailable() => {
				eprintln!("skipping: {error}");
				return;
			}
			Err(error) => panic!("{error}"),
		};
		let mut world = World::new();
		world.add_surface_mark(SurfaceMark::new(
			MarkAnchor::world(Vec3::ZERO, Vec3::Y, Vec3::X),
			MarkKind::wet_print(0.8),
			Vec3::splat(0.3),
		));
		let views = [ViewParams {
			view: Mat4::IDENTITY,
			projection: Mat4::IDENTITY,
			viewport: [0.0, 0.0, 64.0, 64.0],
		}];
		let mut marks = MarksRenderer::new(&gpu);
		// Whether the mark is in view, and whether that frame differs from the last.
		let frames = [
			(true, true),
			(true, false),
			(false, true),
			(false, false),
			(true, true),
			(true, false),
		];

		for (index, (in_view, changes)) in frames.into_iter().enumerate() {
			let count = marks.prepare(&gpu, &world, &views, |_| in_view);
			assert_eq!(count, u32::from(in_view), "frame {index}");
			assert_eq!(marks.changed_this_frame(), changes, "frame {index}");
		}
	}
}

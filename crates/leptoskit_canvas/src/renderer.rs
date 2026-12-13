//! The wgpu renderer.

use std::collections::HashMap;

use crate::atlas::ATLAS_SIZE;
use crate::atlas::GlyphAtlas;
use crate::effects::MAX_EFFECTS;
use crate::effects::RuntimeEffectError;
use crate::effects::validate_and_wrap_effect;
use crate::encode::ColorMeshVertex;
use crate::encode::CompositeInstance;
use crate::encode::Draw;
use crate::encode::Frame;
use crate::encode::GlyphInstance;
use crate::encode::ImageQuadInstance;
use crate::encode::Instance;
use crate::encode::MeshVertex;
use crate::encode::PAINT_TEX_WIDTH;
use crate::encode::PAINTS_PER_ROW;
use crate::encode::PaintRecord;
use crate::encode::PrePass;
use crate::encode::RAMP_WIDTH;
use crate::encode::ScissorRect;
use crate::encode::TessellatorPool;
use crate::encode::encode_with;
use crate::font::FontError;
use crate::font::FontFace;
use crate::font::MAX_FONTS;
use crate::model::BlendMode;
use crate::model::ImageData;
use crate::model::RuntimeEffect;
use crate::model::Scene;
use crate::protocol::EffectId;
use crate::protocol::FontId;
use crate::protocol::ImageId;

/// Default samples per pixel when the caller does not probe hardware limits.
/// Paths and clip edges are smoothed by multisampling; rectangles and shadows
/// are smoothed analytically in the shader.
const DEFAULT_SAMPLES: u32 = 4;
/// Combined depth/stencil format guaranteed across WebGPU, WebGL2, Metal,
/// Vulkan, Direct3D 12, and OpenGL ES 3.0.
pub(crate) const STENCIL_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth24PlusStencil8;
/// The largest pixels-per-point scale the renderer accepts.
const MAX_SCALE: f32 = 16.0;
/// Maximum number of uploaded RGBA images kept on one renderer.
pub const MAX_IMAGES: usize = 256;
/// Maximum cached offscreen blur-scratch size buckets per renderer.
const MAX_BLUR_SCRATCH_SIZES: usize = 8;
/// Maximum Dual Kawase mip levels.
const MAX_KAWASE_MIPS: usize = 5;

/// Size in bytes of the WGSL `Globals` uniform struct (`8 × f32`).
const GLOBALS_SIZE: u64 = 32;
/// Size in bytes of the WGSL `KawaseParams` uniform struct (`4 × f32`).
const KAWASE_UNIFORM_SIZE: u64 = 16;
/// Size in bytes of the WGSL `BlendUniforms` uniform struct (`12 × f32`).
const BLEND_UNIFORM_SIZE: u64 = 48;
/// Size in bytes of the WGSL `BackdropUniforms` uniform struct (`36 × f32`).
const BACKDROP_UNIFORM_SIZE: u64 = 144;
/// Size in bytes of the WGSL `EffectUniforms` uniform struct (`32 × f32`).
const EFFECT_UNIFORM_SIZE: u64 = 128;

/// Why a canvas could not be drawn or a GPU resource could not be uploaded.
#[derive(Debug, thiserror::Error)]
pub enum Error {
	/// The system has no GPU adapter wgpu can use.
	#[error("no GPU adapter is available: {0}")]
	NoAdapter(String),
	/// The adapter refused to create a device.
	#[error("the GPU device could not be created: {0}")]
	Device(String),
	/// The canvas or image is bigger than the GPU's largest texture.
	#[error("the canvas is {width}×{height} pixels, larger than the GPU limit of {limit}")]
	TooLarge { width: u32, height: u32, limit: u32 },
	/// The renderer already holds [`MAX_IMAGES`] textures.
	#[error("image limit of {MAX_IMAGES} reached")]
	TooManyImages,
	/// An image had zero dimensions or invalid pixel length.
	#[error("invalid image data")]
	InvalidImage,
	/// Pixels can only be read back from 8-bit RGBA or BGRA formats.
	#[error("pixels cannot be read back from the {0:?} format")]
	UnsupportedFormat(wgpu::TextureFormat),
	/// Reading the pixels back from the GPU failed.
	#[error("reading the pixels back failed: {0}")]
	Readback(String),
}

impl Error {
	/// Whether the error means there is no usable GPU, rather than a
	/// problem with the scene or target.
	pub fn is_unavailable(&self) -> bool {
		matches!(self, Self::NoAdapter(_) | Self::Device(_))
	}
}

/// A GPU buffer that grows to fit what it is given.
struct Growable {
	label: &'static str,
	usage: wgpu::BufferUsages,
	buffer: Option<wgpu::Buffer>,
}

impl Growable {
	fn new(label: &'static str, usage: wgpu::BufferUsages) -> Self {
		Self {
			label,
			usage: usage | wgpu::BufferUsages::COPY_DST,
			buffer: None,
		}
	}

	/// Uploads `data`, returning whether the buffer had to be replaced.
	fn upload(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, data: &[u8]) -> bool {
		if data.is_empty() {
			return false;
		}

		let size = data.len() as u64;
		let replaced = self
			.buffer
			.as_ref()
			.is_none_or(|buffer| buffer.size() < size);

		if replaced {
			self.buffer = Some(device.create_buffer(&wgpu::BufferDescriptor {
				label: Some(self.label),
				size: size.next_power_of_two().max(256),
				usage: self.usage,
				mapped_at_creation: false,
			}));
		}

		if let Some(buffer) = &self.buffer {
			queue.write_buffer(buffer, 0, data);
		}

		replaced
	}

	fn slice(&self) -> Option<wgpu::BufferSlice<'_>> {
		self.buffer.as_ref().map(|buffer| buffer.slice(..))
	}
}

/// Single-sampled 2D color target owned by the renderer for offscreen level 0,
/// blurred layers, backdrop snapshots, or Dual Kawase mip levels.
struct ColorTarget {
	size: (u32, u32),
	texture: wgpu::Texture,
	view: wgpu::TextureView,
	layer_bg: wgpu::BindGroup,
}

impl ColorTarget {
	fn new(
		device: &wgpu::Device,
		label: &'static str,
		format: wgpu::TextureFormat,
		width: u32,
		height: u32,
		usage: wgpu::TextureUsages,
		layer_layout: &wgpu::BindGroupLayout,
	) -> Self {
		let texture = device.create_texture(&wgpu::TextureDescriptor {
			label: Some(label),
			size: wgpu::Extent3d {
				width: width.max(1),
				height: height.max(1),
				depth_or_array_layers: 1,
			},
			mip_level_count: 1,
			sample_count: 1,
			dimension: wgpu::TextureDimension::D2,
			format,
			usage,
			view_formats: &[],
		});
		let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
		let layer_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
			label: Some(label),
			layout: layer_layout,
			entries: &[wgpu::BindGroupEntry {
				binding: 0,
				resource: wgpu::BindingResource::TextureView(&view),
			}],
		});
		Self {
			size: (width.max(1), height.max(1)),
			texture,
			view,
			layer_bg,
		}
	}
}

/// Reusable sharp snapshot, blurred result, and mip chain for a `(w, h)` size.
struct BlurScratch {
	sharp: ColorTarget,
	blurred: ColorTarget,
	mips: Vec<ColorTarget>,
}

/// Uploaded RGBA image texture bound to `layer_layout`.
struct UploadedImage {
	_texture: wgpu::Texture,
	bind_group: wgpu::BindGroup,
}

/// The textures one level of drawing needs: the target (level 0) or a
/// clip-bounded nested layer.
struct Level {
	size: (u32, u32),
	/// Multisampled color attachment when `sample_count > 1`.
	msaa: Option<wgpu::TextureView>,
	stencil: wgpu::TextureView,
	/// A layer's finished single-sampled pixels (with `COPY_SRC` so nested
	/// layers can also blur or sample backdrops). Level 0 resolves into the
	/// caller's target (or `level0_color` when `frame.needs_backdrop`).
	resolve: Option<ColorTarget>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ActivePipeline {
	Quad,
	Mesh,
	ColorMesh,
	Image,
	Glyph,
	ClipPush,
	ClipPop,
	Composite(BlendMode),
	Blend,
	Backdrop,
	Effect,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Group1Key {
	Layer(usize),
	BlurredLayer(usize, u32, u32),
	Image(ImageId),
	GlyphAtlas,
}

/// Tracks bound render-pass state to skip redundant wgpu state calls.
#[derive(Default)]
struct PassState {
	pipeline: Option<ActivePipeline>,
	active_effect: Option<EffectId>,
	stencil: Option<u32>,
	scissor: Option<[u32; 4]>,
	group1: Option<Group1Key>,
	globals_bound: bool,
}

/// Draws [`Scene`]s with wgpu into textures of one format.
///
/// It keeps its pipelines, buffers, tessellation cache, glyph atlas, fonts,
/// images, custom [`RuntimeEffect`] pipelines, and layer textures between
/// frames, so keep one renderer per surface and call [`Renderer::render`] each
/// frame.
pub struct Renderer {
	device: wgpu::Device,
	queue: wgpu::Queue,
	format: wgpu::TextureFormat,
	sample_count: u32,
	globals_stride: u32,
	kawase_stride: u32,
	blend_stride: u32,
	backdrop_stride: u32,
	effect_stride: u32,
	shader: wgpu::ShaderModule,
	quad: wgpu::RenderPipeline,
	mesh: wgpu::RenderPipeline,
	color_mesh: wgpu::RenderPipeline,
	image_quad: wgpu::RenderPipeline,
	glyph_quad: wgpu::RenderPipeline,
	clip_push: wgpu::RenderPipeline,
	clip_pop: wgpu::RenderPipeline,
	composite: wgpu::RenderPipeline,
	composite_blends: HashMap<BlendMode, wgpu::RenderPipeline>,
	kawase_down: wgpu::RenderPipeline,
	kawase_up: wgpu::RenderPipeline,
	blit: wgpu::RenderPipeline,
	blend_pipeline: wgpu::RenderPipeline,
	backdrop_pipeline: wgpu::RenderPipeline,
	globals_layout: wgpu::BindGroupLayout,
	layer_layout: wgpu::BindGroupLayout,
	composite_layout: wgpu::PipelineLayout,
	kawase_layout: wgpu::BindGroupLayout,
	blend_layout: wgpu::BindGroupLayout,
	backdrop_layout: wgpu::BindGroupLayout,
	effect_layout: wgpu::BindGroupLayout,
	effect_pipeline_layout: wgpu::PipelineLayout,
	sampler: wgpu::Sampler,
	globals: Growable,
	globals_staging: Vec<u8>,
	instances: Growable,
	vertices: Growable,
	indices: Growable,
	color_vertices: Growable,
	color_indices: Growable,
	image_instances: Growable,
	glyph_instances: Growable,
	composites: Growable,
	kawase_uniforms: Growable,
	kawase_staging: Vec<u8>,
	blend_uniforms: Growable,
	blend_staging: Vec<u8>,
	backdrop_uniforms: Growable,
	backdrop_staging: Vec<u8>,
	effect_uniforms: Growable,
	effect_staging: Vec<u8>,
	effect_bg: Option<wgpu::BindGroup>,
	paint_tex: Option<(wgpu::Texture, u32)>,
	paint_staging: Vec<PaintRecord>,
	ramps: Option<(wgpu::Texture, u32)>,
	bind_group: Option<wgpu::BindGroup>,
	glyph_atlas_tex: wgpu::Texture,
	glyph_atlas_bg: wgpu::BindGroup,
	glyph_atlas: GlyphAtlas,
	fonts: HashMap<FontId, FontFace>,
	levels: Vec<Level>,
	level0_color: Option<ColorTarget>,
	blur_scratch: HashMap<(u32, u32), BlurScratch>,
	blurred_layers: HashMap<(usize, u32, u32), ColorTarget>,
	images: HashMap<ImageId, UploadedImage>,
	image_sizes: HashMap<ImageId, (u32, u32)>,
	effects: HashMap<EffectId, wgpu::RenderPipeline>,
	size: (u32, u32),
	pool: TessellatorPool,
}

fn stencil(
	compare: wgpu::CompareFunction,
	pass_op: wgpu::StencilOperation,
) -> wgpu::DepthStencilState {
	let face = wgpu::StencilFaceState {
		compare,
		fail_op: wgpu::StencilOperation::Keep,
		depth_fail_op: wgpu::StencilOperation::Keep,
		pass_op,
	};
	wgpu::DepthStencilState {
		format: STENCIL_FORMAT,
		depth_write_enabled: Some(false),
		depth_compare: Some(wgpu::CompareFunction::Always),
		stencil: wgpu::StencilState {
			front: face,
			back: face,
			read_mask: 0xff,
			write_mask: 0xff,
		},
		bias: wgpu::DepthBiasState::default(),
	}
}

fn hardware_blend_state(mode: BlendMode) -> wgpu::BlendState {
	use wgpu::BlendComponent;
	use wgpu::BlendFactor as F;
	use wgpu::BlendOperation::Add;

	let comp = |src_factor, dst_factor| BlendComponent {
		src_factor,
		dst_factor,
		operation: Add,
	};
	let pair = |src_factor, dst_factor| wgpu::BlendState {
		color: comp(src_factor, dst_factor),
		alpha: comp(src_factor, dst_factor),
	};

	match mode {
		BlendMode::Src => wgpu::BlendState::REPLACE,
		BlendMode::DstOver => pair(F::OneMinusDstAlpha, F::One),
		BlendMode::SrcIn => pair(F::DstAlpha, F::Zero),
		BlendMode::DstIn => pair(F::Zero, F::SrcAlpha),
		BlendMode::SrcOut => pair(F::OneMinusDstAlpha, F::Zero),
		BlendMode::DstOut => pair(F::Zero, F::OneMinusSrcAlpha),
		BlendMode::SrcAtop => pair(F::DstAlpha, F::OneMinusSrcAlpha),
		BlendMode::Xor => pair(F::OneMinusDstAlpha, F::OneMinusSrcAlpha),
		BlendMode::Plus => pair(F::One, F::One),
		_ => wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING,
	}
}

/// Computes Dual Kawase mip sizes and per-pass tap offset for a blur radius.
/// Both `prepare()` and `record()` call this helper so dynamic uniform buffer
/// offsets match 1:1.
fn kawase_plan(width: u32, height: u32, radius_px: f32) -> (Vec<(u32, u32)>, f32) {
	if radius_px <= 0.25 || (width <= 1 && height <= 1) {
		return (Vec::new(), 0.0);
	}

	let desired = (radius_px.max(1.0).log2().ceil() as usize).clamp(1, MAX_KAWASE_MIPS);
	let mut mips = Vec::with_capacity(desired);
	let mut cw = width.max(1);
	let mut ch = height.max(1);

	for _ in 0..desired {
		let nw = (cw / 2).max(1);

		let nh = (ch / 2).max(1);

		if nw == cw && nh == ch {
			break;
		}

		mips.push((nw, nh));
		cw = nw;
		ch = nh;
	}

	let iters = mips.len();
	let offset = if iters == 0 {
		0.0
	} else {
		(radius_px / (1u32 << iters) as f32).clamp(0.5, 2.5)
	};

	(mips, offset)
}

fn push_kawase_uniforms(
	staging: &mut Vec<u8>,
	stride: usize,
	width: u32,
	height: u32,
	radius_px: f32,
) {
	let (mips, offset) = kawase_plan(width, height, radius_px);

	if mips.is_empty() {
		return;
	}

	let mut push = |dw: u32, dh: u32| {
		let start = staging.len();
		staging.resize(start + stride, 0);
		let data: [f32; 4] = [0.5 / dw.max(1) as f32, 0.5 / dh.max(1) as f32, offset, 0.0];
		staging[start..start + 16].copy_from_slice(bytemuck::cast_slice(&data));
	};
	// Downsample steps: src -> mip[0] -> ... -> mip[n-1]
	for &(mw, mh) in &mips {
		push(mw, mh);
	}

	// Upsample steps: mip[n-1] -> ... -> mip[0] -> dst
	for i in (0..mips.len()).rev() {
		let (dw, dh) = if i == 0 {
			(width.max(1), height.max(1))
		} else {
			mips[i - 1]
		};

		push(dw, dh);
	}
}

/// Creates the bind group layouts used by the renderer.
struct Layouts {
	globals: wgpu::BindGroupLayout,
	layer: wgpu::BindGroupLayout,
	kawase: wgpu::BindGroupLayout,
	blend: wgpu::BindGroupLayout,
	backdrop: wgpu::BindGroupLayout,
	effect: wgpu::BindGroupLayout,
}

fn bind_group_layouts(device: &wgpu::Device) -> Layouts {
	let frag = wgpu::ShaderStages::FRAGMENT;
	let vf = wgpu::ShaderStages::VERTEX | frag;
	let dyn_uniform = |binding, visibility, min_size| wgpu::BindGroupLayoutEntry {
		binding,
		visibility,
		ty: wgpu::BindingType::Buffer {
			ty: wgpu::BufferBindingType::Uniform,
			has_dynamic_offset: true,
			min_binding_size: wgpu::BufferSize::new(min_size),
		},
		count: None,
	};
	let tex2d = |binding, filterable| wgpu::BindGroupLayoutEntry {
		binding,
		visibility: frag,
		ty: wgpu::BindingType::Texture {
			sample_type: wgpu::TextureSampleType::Float { filterable },
			view_dimension: wgpu::TextureViewDimension::D2,
			multisampled: false,
		},
		count: None,
	};
	let filt_sampler = |binding| wgpu::BindGroupLayoutEntry {
		binding,
		visibility: frag,
		ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
		count: None,
	};

	let globals = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
		label: Some("leptoskit_canvas globals"),
		entries: &[
			dyn_uniform(0, vf, GLOBALS_SIZE),
			tex2d(1, false),
			tex2d(2, true),
			filt_sampler(3),
		],
	});
	let layer = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
		label: Some("leptoskit_canvas layer"),
		entries: &[tex2d(0, false)],
	});
	let kawase = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
		label: Some("leptoskit_canvas kawase"),
		entries: &[
			dyn_uniform(0, frag, KAWASE_UNIFORM_SIZE),
			tex2d(1, true),
			filt_sampler(2),
		],
	});
	let blend = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
		label: Some("leptoskit_canvas blend"),
		entries: &[
			dyn_uniform(0, vf, BLEND_UNIFORM_SIZE),
			tex2d(1, false),
			tex2d(2, false),
		],
	});
	let backdrop = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
		label: Some("leptoskit_canvas backdrop"),
		entries: &[
			dyn_uniform(0, vf, BACKDROP_UNIFORM_SIZE),
			tex2d(1, true),
			tex2d(2, true),
			filt_sampler(3),
		],
	});
	let effect = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
		label: Some("leptoskit_canvas effect"),
		entries: &[dyn_uniform(0, vf, EFFECT_UNIFORM_SIZE)],
	});
	Layouts {
		globals,
		layer,
		kawase,
		blend,
		backdrop,
		effect,
	}
}

/// The parts of a pipeline that differ between the renderer's main-pass
/// pipelines.
struct PipelineSpec<'a> {
	label: &'static str,
	layout: &'a wgpu::PipelineLayout,
	vertex: &'static str,
	fragment: &'static str,
	buffers: &'a [Option<wgpu::VertexBufferLayout<'a>>],
	topology: wgpu::PrimitiveTopology,
	stencil: Option<wgpu::DepthStencilState>,
	blend: Option<wgpu::BlendState>,
	color: bool,
	sample_count: u32,
}

/// Creates one of the renderer's pipelines; they differ only in what `spec`
/// holds.
fn create_pipeline(
	device: &wgpu::Device,
	shader: &wgpu::ShaderModule,
	format: wgpu::TextureFormat,
	spec: PipelineSpec<'_>,
) -> wgpu::RenderPipeline {
	let targets = [Some(wgpu::ColorTargetState {
		format,
		blend: if spec.color { spec.blend } else { None },
		write_mask: if spec.color {
			wgpu::ColorWrites::ALL
		} else {
			wgpu::ColorWrites::empty()
		},
	})];
	device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
		label: Some(spec.label),
		layout: Some(spec.layout),
		vertex: wgpu::VertexState {
			module: shader,
			entry_point: Some(spec.vertex),
			compilation_options: wgpu::PipelineCompilationOptions::default(),
			buffers: spec.buffers,
		},
		primitive: wgpu::PrimitiveState {
			topology: spec.topology,
			..wgpu::PrimitiveState::default()
		},
		depth_stencil: spec.stencil,
		multisample: wgpu::MultisampleState {
			count: spec.sample_count,
			..wgpu::MultisampleState::default()
		},
		fragment: Some(wgpu::FragmentState {
			module: shader,
			entry_point: Some(spec.fragment),
			compilation_options: wgpu::PipelineCompilationOptions::default(),
			targets: &targets,
		}),
		multiview_mask: None,
		cache: None,
	})
}

fn create_composite_pipeline(
	device: &wgpu::Device,
	shader: &wgpu::ShaderModule,
	layout: &wgpu::PipelineLayout,
	format: wgpu::TextureFormat,
	sample_count: u32,
	mode: BlendMode,
) -> wgpu::RenderPipeline {
	let composite_attributes = wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32];
	let buffers = [Some(wgpu::VertexBufferLayout {
		array_stride: size_of::<CompositeInstance>() as u64,
		step_mode: wgpu::VertexStepMode::Instance,
		attributes: &composite_attributes,
	})];
	create_pipeline(
		device,
		shader,
		format,
		PipelineSpec {
			label: "leptoskit_canvas composite",
			layout,
			vertex: "vs_composite",
			fragment: "fs_composite",
			buffers: &buffers,
			topology: wgpu::PrimitiveTopology::TriangleStrip,
			stencil: Some(stencil(
				wgpu::CompareFunction::Equal,
				wgpu::StencilOperation::Keep,
			)),
			blend: Some(hardware_blend_state(mode)),
			color: true,
			sample_count,
		},
	)
}

impl Renderer {
	/// A renderer backed by a shared [`leptoskit_gpu::GpuDevice`], probing
	/// the device's MSAA support for `format` + `Depth24PlusStencil8`
	/// automatically and sharing the process-wide `wgpu::Device` and
	/// `wgpu::Queue` with 3D scenes and other canvases.
	#[must_use]
	pub fn from_gpu(gpu: &leptoskit_gpu::GpuDevice, format: wgpu::TextureFormat) -> Self {
		let samples = gpu.samples(format, Some(STENCIL_FORMAT));
		Self::with_samples(gpu.device(), gpu.queue(), format, samples)
	}

	/// A renderer that draws into textures of `format` on `device` with 4×
	/// MSAA.
	///
	/// Use [`Renderer::from_gpu`] or [`Renderer::with_samples`] when running
	/// on adapters that only support single-sampled targets.
	pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, format: wgpu::TextureFormat) -> Self {
		Self::with_samples(device, queue, format, DEFAULT_SAMPLES)
	}

	/// A renderer that draws into textures of `format` on `device` with
	/// `sample_count` (clamped to `1` or `4`).
	#[allow(clippy::too_many_lines)]
	pub fn with_samples(
		device: &wgpu::Device,
		queue: &wgpu::Queue,
		format: wgpu::TextureFormat,
		sample_count: u32,
	) -> Self {
		let sample_count = if sample_count >= 4 { 4 } else { 1 };
		let alignment = device.limits().min_uniform_buffer_offset_alignment.max(32);
		let globals_stride = (GLOBALS_SIZE as u32).next_multiple_of(alignment);
		let kawase_stride = (KAWASE_UNIFORM_SIZE as u32).next_multiple_of(alignment);
		let blend_stride = (BLEND_UNIFORM_SIZE as u32).next_multiple_of(alignment);
		let backdrop_stride = (BACKDROP_UNIFORM_SIZE as u32).next_multiple_of(alignment);
		let effect_stride = (EFFECT_UNIFORM_SIZE as u32).next_multiple_of(alignment);

		let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
			label: Some("leptoskit_canvas shader"),
			source: wgpu::ShaderSource::Wgsl(include_str!("shader.wgsl").into()),
		});
		let kawase_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
			label: Some("leptoskit_canvas kawase"),
			source: wgpu::ShaderSource::Wgsl(include_str!("kawase.wgsl").into()),
		});
		let blend_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
			label: Some("leptoskit_canvas blend"),
			source: wgpu::ShaderSource::Wgsl(include_str!("blend.wgsl").into()),
		});
		let backdrop_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
			label: Some("leptoskit_canvas backdrop"),
			source: wgpu::ShaderSource::Wgsl(include_str!("backdrop.wgsl").into()),
		});

		let layouts = bind_group_layouts(device);
		let main_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
			label: Some("leptoskit_canvas"),
			bind_group_layouts: &[Some(&layouts.globals)],
			immediate_size: 0,
		});
		let composite_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
			label: Some("leptoskit_canvas composite"),
			bind_group_layouts: &[Some(&layouts.globals), Some(&layouts.layer)],
			immediate_size: 0,
		});
		let kawase_pipe_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
			label: Some("leptoskit_canvas kawase"),
			bind_group_layouts: &[Some(&layouts.kawase)],
			immediate_size: 0,
		});
		let blend_pipe_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
			label: Some("leptoskit_canvas blend"),
			bind_group_layouts: &[Some(&layouts.blend)],
			immediate_size: 0,
		});
		let backdrop_pipe_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
			label: Some("leptoskit_canvas backdrop"),
			bind_group_layouts: &[Some(&layouts.backdrop)],
			immediate_size: 0,
		});
		let effect_pipeline_layout =
			device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
				label: Some("leptoskit_canvas effect"),
				bind_group_layouts: &[Some(&layouts.effect)],
				immediate_size: 0,
			});

		let quad_attributes = wgpu::vertex_attr_array![
			0 => Float32x4, 1 => Float32x4, 2 => Float32x4, 3 => Float32x4,
			4 => Float32x4, 5 => Float32x4, 6 => Uint32,
		];
		let mesh_attributes = wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2, 2 => Uint32];
		let color_mesh_attributes = wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x4];
		let image_attributes = wgpu::vertex_attr_array![
			0 => Float32x4, 1 => Float32x4, 2 => Float32x4, 3 => Float32x4,
			4 => Float32x4, 5 => Float32x4, 6 => Float32x4,
		];

		let keep = wgpu::StencilOperation::Keep;
		let equal = wgpu::CompareFunction::Equal;
		let premul = Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING);

		let quad_buffers = [Some(wgpu::VertexBufferLayout {
			array_stride: size_of::<Instance>() as u64,
			step_mode: wgpu::VertexStepMode::Instance,
			attributes: &quad_attributes,
		})];
		let quad = create_pipeline(
			device,
			&shader,
			format,
			PipelineSpec {
				label: "leptoskit_canvas quads",
				layout: &main_layout,
				vertex: "vs_quad",
				fragment: "fs_quad",
				buffers: &quad_buffers,
				topology: wgpu::PrimitiveTopology::TriangleStrip,
				stencil: Some(stencil(equal, keep)),
				blend: premul,
				color: true,
				sample_count,
			},
		);

		let mesh_buffers = [Some(wgpu::VertexBufferLayout {
			array_stride: size_of::<MeshVertex>() as u64,
			step_mode: wgpu::VertexStepMode::Vertex,
			attributes: &mesh_attributes,
		})];
		let mesh_pipe = |label, st, color| {
			create_pipeline(
				device,
				&shader,
				format,
				PipelineSpec {
					label,
					layout: &main_layout,
					vertex: "vs_mesh",
					fragment: if color { "fs_mesh" } else { "fs_clip" },
					buffers: &mesh_buffers,
					topology: wgpu::PrimitiveTopology::TriangleList,
					stencil: Some(st),
					blend: premul,
					color,
					sample_count,
				},
			)
		};
		let mesh = mesh_pipe("leptoskit_canvas paths", stencil(equal, keep), true);
		let clip_push = mesh_pipe(
			"leptoskit_canvas clip push",
			stencil(equal, wgpu::StencilOperation::IncrementClamp),
			false,
		);
		let clip_pop = mesh_pipe(
			"leptoskit_canvas clip pop",
			stencil(equal, wgpu::StencilOperation::DecrementClamp),
			false,
		);

		let color_mesh_buffers = [Some(wgpu::VertexBufferLayout {
			array_stride: size_of::<ColorMeshVertex>() as u64,
			step_mode: wgpu::VertexStepMode::Vertex,
			attributes: &color_mesh_attributes,
		})];
		let color_mesh = create_pipeline(
			device,
			&shader,
			format,
			PipelineSpec {
				label: "leptoskit_canvas color mesh",
				layout: &main_layout,
				vertex: "vs_color_mesh",
				fragment: "fs_color_mesh",
				buffers: &color_mesh_buffers,
				topology: wgpu::PrimitiveTopology::TriangleList,
				stencil: Some(stencil(equal, keep)),
				blend: premul,
				color: true,
				sample_count,
			},
		);

		let image_buffers = [Some(wgpu::VertexBufferLayout {
			array_stride: size_of::<ImageQuadInstance>() as u64,
			step_mode: wgpu::VertexStepMode::Instance,
			attributes: &image_attributes,
		})];
		let image_quad = create_pipeline(
			device,
			&shader,
			format,
			PipelineSpec {
				label: "leptoskit_canvas image",
				layout: &composite_layout,
				vertex: "vs_image",
				fragment: "fs_image",
				buffers: &image_buffers,
				topology: wgpu::PrimitiveTopology::TriangleStrip,
				stencil: Some(stencil(equal, keep)),
				blend: premul,
				color: true,
				sample_count,
			},
		);

		let glyph_attributes = wgpu::vertex_attr_array![
			0 => Float32x4, 1 => Float32x4, 2 => Float32x4, 3 => Float32x4, 4 => Float32x4,
		];
		let glyph_buffers = [Some(wgpu::VertexBufferLayout {
			array_stride: size_of::<GlyphInstance>() as u64,
			step_mode: wgpu::VertexStepMode::Instance,
			attributes: &glyph_attributes,
		})];
		let glyph_quad = create_pipeline(
			device,
			&shader,
			format,
			PipelineSpec {
				label: "leptoskit_canvas glyph",
				layout: &composite_layout,
				vertex: "vs_glyph",
				fragment: "fs_glyph",
				buffers: &glyph_buffers,
				topology: wgpu::PrimitiveTopology::TriangleStrip,
				stencil: Some(stencil(equal, keep)),
				blend: premul,
				color: true,
				sample_count,
			},
		);

		let composite = create_composite_pipeline(
			device,
			&shader,
			&composite_layout,
			format,
			sample_count,
			BlendMode::SrcOver,
		);

		let kawase_pipe = |label, fragment| {
			create_pipeline(
				device,
				&kawase_shader,
				format,
				PipelineSpec {
					label,
					layout: &kawase_pipe_layout,
					vertex: "vs_fs_tri",
					fragment,
					buffers: &[],
					topology: wgpu::PrimitiveTopology::TriangleList,
					stencil: None,
					blend: None,
					color: true,
					sample_count: 1,
				},
			)
		};
		let kawase_down = kawase_pipe("leptoskit_canvas kawase down", "fs_kawase_down");
		let kawase_up = kawase_pipe("leptoskit_canvas kawase up", "fs_kawase_up");
		let blit = kawase_pipe("leptoskit_canvas blit", "fs_blit");

		let blend_pipeline = create_pipeline(
			device,
			&blend_shader,
			format,
			PipelineSpec {
				label: "leptoskit_canvas w3c blend",
				layout: &blend_pipe_layout,
				vertex: "vs_blend",
				fragment: "fs_blend",
				buffers: &[],
				topology: wgpu::PrimitiveTopology::TriangleStrip,
				stencil: Some(stencil(equal, keep)),
				blend: Some(wgpu::BlendState::REPLACE),
				color: true,
				sample_count,
			},
		);

		let backdrop_pipeline = create_pipeline(
			device,
			&backdrop_shader,
			format,
			PipelineSpec {
				label: "leptoskit_canvas backdrop",
				layout: &backdrop_pipe_layout,
				vertex: "vs_backdrop",
				fragment: "fs_backdrop",
				buffers: &[],
				topology: wgpu::PrimitiveTopology::TriangleStrip,
				stencil: Some(stencil(equal, keep)),
				blend: Some(wgpu::BlendState::REPLACE),
				color: true,
				sample_count,
			},
		);

		let glyph_atlas_tex = device.create_texture(&wgpu::TextureDescriptor {
			label: Some("leptoskit_canvas glyph atlas"),
			size: wgpu::Extent3d {
				width: ATLAS_SIZE,
				height: ATLAS_SIZE,
				depth_or_array_layers: 1,
			},
			mip_level_count: 1,
			sample_count: 1,
			dimension: wgpu::TextureDimension::D2,
			format: wgpu::TextureFormat::R8Unorm,
			usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
			view_formats: &[],
		});
		let glyph_atlas_view = glyph_atlas_tex.create_view(&wgpu::TextureViewDescriptor::default());
		let glyph_atlas_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
			label: Some("leptoskit_canvas glyph atlas"),
			layout: &layouts.layer,
			entries: &[wgpu::BindGroupEntry {
				binding: 0,
				resource: wgpu::BindingResource::TextureView(&glyph_atlas_view),
			}],
		});

		let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
			label: Some("leptoskit_canvas linear"),
			mag_filter: wgpu::FilterMode::Linear,
			min_filter: wgpu::FilterMode::Linear,
			address_mode_u: wgpu::AddressMode::ClampToEdge,
			address_mode_v: wgpu::AddressMode::ClampToEdge,
			..wgpu::SamplerDescriptor::default()
		});

		Self {
			device: device.clone(),
			queue: queue.clone(),
			format,
			sample_count,
			globals_stride,
			kawase_stride,
			blend_stride,
			backdrop_stride,
			effect_stride,
			shader,
			quad,
			mesh,
			color_mesh,
			image_quad,
			glyph_quad,
			clip_push,
			clip_pop,
			composite,
			composite_blends: HashMap::new(),
			kawase_down,
			kawase_up,
			blit,
			blend_pipeline,
			backdrop_pipeline,
			globals_layout: layouts.globals,
			layer_layout: layouts.layer,
			composite_layout,
			kawase_layout: layouts.kawase,
			blend_layout: layouts.blend,
			backdrop_layout: layouts.backdrop,
			effect_layout: layouts.effect,
			effect_pipeline_layout,
			sampler,
			globals: Growable::new("leptoskit_canvas globals", wgpu::BufferUsages::UNIFORM),
			globals_staging: Vec::new(),
			instances: Growable::new("leptoskit_canvas instances", wgpu::BufferUsages::VERTEX),
			vertices: Growable::new("leptoskit_canvas vertices", wgpu::BufferUsages::VERTEX),
			indices: Growable::new("leptoskit_canvas indices", wgpu::BufferUsages::INDEX),
			color_vertices: Growable::new(
				"leptoskit_canvas color vertices",
				wgpu::BufferUsages::VERTEX,
			),
			color_indices: Growable::new(
				"leptoskit_canvas color indices",
				wgpu::BufferUsages::INDEX,
			),
			image_instances: Growable::new(
				"leptoskit_canvas image instances",
				wgpu::BufferUsages::VERTEX,
			),
			glyph_instances: Growable::new(
				"leptoskit_canvas glyph instances",
				wgpu::BufferUsages::VERTEX,
			),
			composites: Growable::new("leptoskit_canvas composites", wgpu::BufferUsages::VERTEX),
			kawase_uniforms: Growable::new("leptoskit_canvas kawase", wgpu::BufferUsages::UNIFORM),
			kawase_staging: Vec::new(),
			blend_uniforms: Growable::new("leptoskit_canvas blend", wgpu::BufferUsages::UNIFORM),
			blend_staging: Vec::new(),
			backdrop_uniforms: Growable::new(
				"leptoskit_canvas backdrop",
				wgpu::BufferUsages::UNIFORM,
			),
			backdrop_staging: Vec::new(),
			effect_uniforms: Growable::new("leptoskit_canvas effect", wgpu::BufferUsages::UNIFORM),
			effect_staging: Vec::new(),
			effect_bg: None,
			paint_tex: None,
			paint_staging: Vec::new(),
			ramps: None,
			bind_group: None,
			glyph_atlas_tex,
			glyph_atlas_bg,
			glyph_atlas: GlyphAtlas::new(),
			fonts: HashMap::new(),
			levels: Vec::new(),
			level0_color: None,
			blur_scratch: HashMap::new(),
			blurred_layers: HashMap::new(),
			images: HashMap::new(),
			image_sizes: HashMap::new(),
			effects: HashMap::new(),
			size: (0, 0),
			pool: TessellatorPool::new(),
		}
	}

	/// The texture format the renderer draws into.
	pub fn format(&self) -> wgpu::TextureFormat {
		self.format
	}

	/// The MSAA sample count configured for this renderer (`1` or `4`).
	pub fn sample_count(&self) -> u32 {
		self.sample_count
	}

	/// Uploads premultiplied RGBA8 image pixels under `id` for use by
	/// [`Command::DrawImage`](crate::Command::DrawImage) and
	/// [`Paint::ImagePattern`](crate::Paint::ImagePattern).
	pub fn upload_image(&mut self, id: ImageId, image: &ImageData) -> Result<(), Error> {
		if !self.images.contains_key(&id) && self.images.len() >= MAX_IMAGES {
			return Err(Error::TooManyImages);
		}

		let expected = (image.width as usize)
			.checked_mul(image.height as usize)
			.and_then(|n| n.checked_mul(4));

		if image.width == 0 || image.height == 0 || expected != Some(image.pixels.len()) {
			return Err(Error::InvalidImage);
		}

		let limit = self.device.limits().max_texture_dimension_2d;

		if image.width > limit || image.height > limit {
			return Err(Error::TooLarge {
				width: image.width,
				height: image.height,
				limit,
			});
		}

		let texture = self.device.create_texture(&wgpu::TextureDescriptor {
			label: Some("leptoskit_canvas image"),
			size: wgpu::Extent3d {
				width: image.width,
				height: image.height,
				depth_or_array_layers: 1,
			},
			mip_level_count: 1,
			sample_count: 1,
			dimension: wgpu::TextureDimension::D2,
			format: wgpu::TextureFormat::Rgba8Unorm,
			usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
			view_formats: &[],
		});
		self.queue.write_texture(
			texture.as_image_copy(),
			&image.pixels,
			wgpu::TexelCopyBufferLayout {
				offset: 0,
				bytes_per_row: Some(image.width * 4),
				rows_per_image: None,
			},
			wgpu::Extent3d {
				width: image.width,
				height: image.height,
				depth_or_array_layers: 1,
			},
		);
		let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
		let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
			label: Some("leptoskit_canvas image"),
			layout: &self.layer_layout,
			entries: &[wgpu::BindGroupEntry {
				binding: 0,
				resource: wgpu::BindingResource::TextureView(&view),
			}],
		});
		self.images.insert(
			id,
			UploadedImage {
				_texture: texture,
				bind_group,
			},
		);
		self.image_sizes.insert(id, (image.width, image.height));
		Ok(())
	}

	/// Removes an uploaded image texture and frees its GPU memory.
	pub fn remove_image(&mut self, id: ImageId) -> bool {
		self.image_sizes.remove(&id);
		self.images.remove(&id).is_some()
	}

	/// Validates `effect` against the Naga WGSL security sandbox, compiles its
	/// pipeline, and registers it under `id` for
	/// [`Command::DrawEffect`](crate::Command::DrawEffect).
	pub fn register_effect(
		&mut self,
		id: EffectId,
		effect: &RuntimeEffect,
	) -> Result<(), RuntimeEffectError> {
		if !self.effects.contains_key(&id) && self.effects.len() >= MAX_EFFECTS {
			return Err(RuntimeEffectError::LimitReached);
		}

		let wrapped = validate_and_wrap_effect(effect)?;
		let module = self
			.device
			.create_shader_module(wgpu::ShaderModuleDescriptor {
				label: Some("leptoskit_canvas runtime effect"),
				source: wgpu::ShaderSource::Wgsl(wrapped.into()),
			});
		let pipeline = create_pipeline(
			&self.device,
			&module,
			self.format,
			PipelineSpec {
				label: "leptoskit_canvas runtime effect",
				layout: &self.effect_pipeline_layout,
				vertex: "vs_effect",
				fragment: "fs_effect",
				buffers: &[],
				topology: wgpu::PrimitiveTopology::TriangleStrip,
				stencil: Some(stencil(
					wgpu::CompareFunction::Equal,
					wgpu::StencilOperation::Keep,
				)),
				blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
				color: true,
				sample_count: self.sample_count,
			},
		);
		self.effects.insert(id, pipeline);
		Ok(())
	}

	/// Unregisters a custom WGSL [`RuntimeEffect`] pipeline.
	pub fn remove_effect(&mut self, id: EffectId) -> bool {
		self.effects.remove(&id).is_some()
	}

	/// Parses and registers raw TrueType (`.ttf`) font bytes under `id` for
	/// [`Command::DrawText`](crate::Command::DrawText).
	pub fn register_font(&mut self, id: FontId, bytes: &[u8]) -> Result<(), FontError> {
		let face = FontFace::parse(bytes)?;
		self.register_font_face(id, face)
	}

	/// Registers a pre-parsed [`FontFace`] under `id`.
	pub fn register_font_face(&mut self, id: FontId, face: FontFace) -> Result<(), FontError> {
		if !self.fonts.contains_key(&id) && self.fonts.len() >= MAX_FONTS {
			return Err(FontError::LimitReached);
		}

		self.fonts.insert(id, face);
		self.glyph_atlas.invalidate_font(id);
		Ok(())
	}

	/// Unregisters a font face and invalidates any cached glyphs for `id`.
	pub fn remove_font(&mut self, id: FontId) -> bool {
		self.glyph_atlas.invalidate_font(id);
		self.fonts.remove(&id).is_some()
	}

	/// Draws `scene` into `target`, a single-sampled view `width` by
	/// `height` pixels in the renderer's format, replacing what it held
	/// with transparency first. `scale` is how many pixels make one point
	/// of the scene, such as 2 on a Retina display.
	///
	/// The scene is sanitized first, so it may come from untrusted code.
	pub fn render(
		&mut self,
		scene: &Scene,
		target: &wgpu::TextureView,
		width: u32,
		height: u32,
		scale: f32,
	) -> Result<(), Error> {
		if width == 0 || height == 0 {
			return Ok(());
		}

		let limit = self.device.limits().max_texture_dimension_2d;

		if width > limit || height > limit {
			return Err(Error::TooLarge {
				width,
				height,
				limit,
			});
		}
		let scale = if scale.is_finite() && scale > 0.0 {
			scale.min(MAX_SCALE)
		} else {
			1.0
		};

		let frame = encode_with(
			&scene.sanitized(),
			width,
			height,
			scale,
			&mut self.pool,
			&self.image_sizes,
			&self.fonts,
			&mut self.glyph_atlas,
		);
		self.prepare(&frame, width, height);
		let mut encoder = self
			.device
			.create_command_encoder(&wgpu::CommandEncoderDescriptor {
				label: Some("leptoskit_canvas"),
			});
		self.record(&mut encoder, &frame, target);
		self.queue.submit([encoder.finish()]);
		Ok(())
	}

	/// Uploads the frame's buffers, lazily compiles any requested Porter-Duff
	/// composite pipelines, and makes sure every level's textures exist at
	/// least at that level's clip-bounded size.
	#[allow(clippy::too_many_lines)]
	fn prepare(&mut self, frame: &Frame, width: u32, height: u32) {
		let srgb = if self.format == wgpu::TextureFormat::Rgba16Float {
			2.0
		} else if self.format.is_srgb() {
			1.0
		} else {
			0.0
		};

		let stride = self.globals_stride as usize;
		let total_globals = frame.segments.len().max(1) * stride;

		self.globals_staging.clear();
		self.globals_staging.resize(total_globals, 0);

		for (index, segment) in frame.segments.iter().enumerate() {
			let data: [f32; 8] = [
				segment.bounds.w.max(1) as f32,
				segment.bounds.h.max(1) as f32,
				segment.bounds.x as f32,
				segment.bounds.y as f32,
				srgb,
				0.0,
				0.0,
				0.0,
			];
			let offset = index * stride;
			self.globals_staging[offset..offset + 32].copy_from_slice(bytemuck::cast_slice(&data));
		}

		// Collect dynamic uniforms for Dual Kawase blur, W3C blends, backdrop
		// glass, and custom RuntimeEffects in one batch before recording passes.
		self.kawase_staging.clear();
		// Slot 0 is reserved for `fs_blit`.
		self.kawase_staging.resize(self.kawase_stride as usize, 0);

		for segment in &frame.segments {
			match segment.pre_pass {
				Some(PrePass::BlurLayer {
					bounds, radius_px, ..
				}) => {
					push_kawase_uniforms(
						&mut self.kawase_staging,
						self.kawase_stride as usize,
						bounds.w,
						bounds.h,
						radius_px,
					);
				}
				Some(PrePass::CopyBackdrop {
					bounds,
					blur_radius_px,
					also_blur_layer,
					..
				}) => {
					if let Some((_, lbounds, lrad)) = also_blur_layer {
						push_kawase_uniforms(
							&mut self.kawase_staging,
							self.kawase_stride as usize,
							lbounds.w,
							lbounds.h,
							lrad,
						);
					}
					if blur_radius_px > 0.25 {
						push_kawase_uniforms(
							&mut self.kawase_staging,
							self.kawase_stride as usize,
							bounds.w,
							bounds.h,
							blur_radius_px,
						);
					}
				}
				None => {}
			}
		}

		self.blend_staging.clear();

		if !frame.blends.is_empty() {
			let bstride = self.blend_stride as usize;
			self.blend_staging.resize(frame.blends.len() * bstride, 0);
		}

		self.backdrop_staging.clear();

		if !frame.backdrops.is_empty() {
			let dstride = self.backdrop_stride as usize;
			self.backdrop_staging
				.resize(frame.backdrops.len() * dstride, 0);
		}

		self.effect_staging.clear();

		if !frame.effects.is_empty() {
			let estride = self.effect_stride as usize;
			self.effect_staging.resize(frame.effects.len() * estride, 0);
		}

		for segment in &frame.segments {
			let vo = [
				segment.bounds.w.max(1) as f32,
				segment.bounds.h.max(1) as f32,
				segment.bounds.x as f32,
				segment.bounds.y as f32,
			];

			for step in &frame.steps[segment.steps.clone()] {
				match step.draw {
					Draw::Composite { blend, .. }
						if blend != BlendMode::SrcOver
							&& !self.composite_blends.contains_key(&blend) =>
					{
						let pipe = create_composite_pipeline(
							&self.device,
							&self.shader,
							&self.composite_layout,
							self.format,
							self.sample_count,
							blend,
						);
						self.composite_blends.insert(blend, pipe);
					}
					Draw::BlendComposite(idx) => {
						let b = frame.blends[idx];
						let code = b.mode.shader_code() as f32;
						let data: [f32; 12] = [
							vo[0],
							vo[1],
							vo[2],
							vo[3],
							b.bounds[0],
							b.bounds[1],
							b.bounds[2],
							b.bounds[3],
							b.opacity,
							code,
							srgb,
							0.0,
						];
						let off = idx * self.blend_stride as usize;
						self.blend_staging[off..off + 48]
							.copy_from_slice(bytemuck::cast_slice(&data));
					}
					Draw::Backdrop(idx) => {
						let bd = frame.backdrops[idx];
						let inv_w = 1.0 / segment.bounds.w.max(1) as f32;
						let inv_h = 1.0 / segment.bounds.h.max(1) as f32;
						let data: [[f32; 4]; 9] = [
							vo,
							bd.rect,
							bd.radii,
							bd.m0,
							bd.m1,
							bd.tint,
							bd.glass0,
							[bd.glass1[0], bd.glass1[1], srgb, inv_w],
							[inv_h, 0.0, 0.0, 0.0],
						];
						let off = idx * self.backdrop_stride as usize;
						self.backdrop_staging[off..off + 144]
							.copy_from_slice(bytemuck::cast_slice(&data));
					}
					Draw::Effect(idx) => {
						let ef = frame.effects[idx];
						let data: [[f32; 4]; 8] = [
							vo,
							ef.rect,
							ef.radii,
							ef.m0,
							ef.m1,
							ef.uniforms,
							ef.extra,
							[srgb, 0.0, 0.0, 0.0],
						];
						let off = idx * self.effect_stride as usize;
						self.effect_staging[off..off + 128]
							.copy_from_slice(bytemuck::cast_slice(&data));
					}
					_ => {}
				}
			}
		}

		let (device, queue) = (&self.device, &self.queue);
		let mut stale = self.globals.upload(device, queue, &self.globals_staging);
		self.instances
			.upload(device, queue, bytemuck::cast_slice(&frame.instances));
		self.vertices
			.upload(device, queue, bytemuck::cast_slice(&frame.mesh.vertices));
		self.indices
			.upload(device, queue, bytemuck::cast_slice(&frame.mesh.indices));
		self.color_vertices.upload(
			device,
			queue,
			bytemuck::cast_slice(&frame.color_mesh.vertices),
		);
		self.color_indices.upload(
			device,
			queue,
			bytemuck::cast_slice(&frame.color_mesh.indices),
		);
		self.image_instances
			.upload(device, queue, bytemuck::cast_slice(&frame.image_quads));

		self.glyph_instances
			.upload(device, queue, bytemuck::cast_slice(&frame.glyphs));
		self.composites
			.upload(device, queue, bytemuck::cast_slice(&frame.composites));
		self.kawase_uniforms
			.upload(device, queue, &self.kawase_staging);
		self.blend_uniforms
			.upload(device, queue, &self.blend_staging);
		self.backdrop_uniforms
			.upload(device, queue, &self.backdrop_staging);
		let effect_stale = self
			.effect_uniforms
			.upload(device, queue, &self.effect_staging);

		if (effect_stale || self.effect_bg.is_none())
			&& let Some(buf) = self.effect_uniforms.buffer.as_ref()
		{
			self.effect_bg = Some(self.device.create_bind_group(&wgpu::BindGroupDescriptor {
				label: Some("leptoskit_canvas effect"),
				layout: &self.effect_layout,
				entries: &[wgpu::BindGroupEntry {
					binding: 0,
					resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
						buffer: buf,
						offset: 0,
						size: wgpu::BufferSize::new(EFFECT_UNIFORM_SIZE),
					}),
				}],
			}));
		}

		stale |= self.upload_paints(frame);
		stale |= self.upload_ramps(frame);
		self.upload_dirty_glyphs();

		if stale || self.bind_group.is_none() {
			self.bind_group = self.globals_bind_group();
		}

		if self.size != (width, height) {
			self.levels.clear();
			self.level0_color = None;
			self.blur_scratch.clear();
			self.blurred_layers.clear();
			self.size = (width, height);
		}

		if frame.needs_backdrop && self.level0_color.is_none() {
			self.level0_color = Some(ColorTarget::new(
				&self.device,
				"leptoskit_canvas level0 backdrop",
				self.format,
				width,
				height,
				wgpu::TextureUsages::RENDER_ATTACHMENT
					| wgpu::TextureUsages::TEXTURE_BINDING
					| wgpu::TextureUsages::COPY_SRC,
				&self.layer_layout,
			));
		}

		for (index, &(req_w, req_h)) in frame.level_extents.iter().enumerate() {
			let req_w = req_w.max(1);
			let req_h = req_h.max(1);

			if index >= self.levels.len() {
				self.levels.push(self.level(index, req_w, req_h));
			} else if self.levels[index].size.0 < req_w || self.levels[index].size.1 < req_h {
				let new_w = self.levels[index].size.0.max(req_w).min(width);
				let new_h = self.levels[index].size.1.max(req_h).min(height);

				self.levels[index] = self.level(index, new_w, new_h);
			}
		}

		// Ensure scratch blur pyramids & blurred layer outputs exist before
		// recording passes so `record()` never needs mutable borrows into
		// texture maps during pass borrows.
		for segment in &frame.segments {
			match segment.pre_pass {
				Some(PrePass::BlurLayer {
					level,
					bounds,
					radius_px,
				}) => {
					self.ensure_blur_scratch(bounds.w, bounds.h, radius_px);
					self.ensure_blurred_layer(level, bounds.w, bounds.h);
				}
				Some(PrePass::CopyBackdrop {
					bounds,
					blur_radius_px,
					also_blur_layer,
					..
				}) => {
					if let Some((child, lbounds, lrad)) = also_blur_layer {
						self.ensure_blur_scratch(lbounds.w, lbounds.h, lrad);
						self.ensure_blurred_layer(child, lbounds.w, lbounds.h);
					}

					self.ensure_blur_scratch(bounds.w, bounds.h, blur_radius_px);
				}
				None => {}
			}
		}
	}

	fn ensure_blur_scratch(&mut self, width: u32, height: u32, radius_px: f32) {
		let key = (width.max(1), height.max(1));
		let (mips_spec, _) = kawase_plan(key.0, key.1, radius_px);

		if self.blur_scratch.len() >= MAX_BLUR_SCRATCH_SIZES
			&& !self.blur_scratch.contains_key(&key)
		{
			self.blur_scratch.clear();
		}
		let usage = wgpu::TextureUsages::RENDER_ATTACHMENT
			| wgpu::TextureUsages::TEXTURE_BINDING
			| wgpu::TextureUsages::COPY_DST;
		let entry = self.blur_scratch.entry(key).or_insert_with(|| BlurScratch {
			sharp: ColorTarget::new(
				&self.device,
				"leptoskit_canvas backdrop sharp",
				self.format,
				key.0,
				key.1,
				usage,
				&self.layer_layout,
			),
			blurred: ColorTarget::new(
				&self.device,
				"leptoskit_canvas backdrop blurred",
				self.format,
				key.0,
				key.1,
				usage,
				&self.layer_layout,
			),
			mips: Vec::new(),
		});

		while entry.mips.len() < mips_spec.len() {
			let (mw, mh) = mips_spec[entry.mips.len()];
			entry.mips.push(ColorTarget::new(
				&self.device,
				"leptoskit_canvas kawase mip",
				self.format,
				mw,
				mh,
				wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
				&self.layer_layout,
			));
		}
	}

	fn ensure_blurred_layer(&mut self, level: usize, width: u32, height: u32) {
		let key = (level, width.max(1), height.max(1));

		if self.blurred_layers.len() >= 16 && !self.blurred_layers.contains_key(&key) {
			self.blurred_layers.clear();
		}

		self.blurred_layers.entry(key).or_insert_with(|| {
			ColorTarget::new(
				&self.device,
				"leptoskit_canvas blurred layer",
				self.format,
				key.1,
				key.2,
				wgpu::TextureUsages::RENDER_ATTACHMENT
					| wgpu::TextureUsages::TEXTURE_BINDING
					| wgpu::TextureUsages::COPY_DST,
				&self.layer_layout,
			)
		});
	}

	fn upload_dirty_glyphs(&mut self) {
		let (atlas_cleared, dirty_glyphs) = self.glyph_atlas.take_dirty();

		if atlas_cleared {
			let zeros = vec![0u8; (ATLAS_SIZE * ATLAS_SIZE) as usize];
			self.queue.write_texture(
				self.glyph_atlas_tex.as_image_copy(),
				&zeros,
				wgpu::TexelCopyBufferLayout {
					offset: 0,
					bytes_per_row: Some(ATLAS_SIZE),
					rows_per_image: None,
				},
				wgpu::Extent3d {
					width: ATLAS_SIZE,
					height: ATLAS_SIZE,
					depth_or_array_layers: 1,
				},
			);
		}

		for glyph in dirty_glyphs {
			self.queue.write_texture(
				wgpu::TexelCopyTextureInfo {
					texture: &self.glyph_atlas_tex,
					mip_level: 0,
					origin: wgpu::Origin3d {
						x: glyph.x,
						y: glyph.y,
						z: 0,
					},
					aspect: wgpu::TextureAspect::All,
				},
				&glyph.alpha,
				wgpu::TexelCopyBufferLayout {
					offset: 0,
					bytes_per_row: Some(glyph.width),
					rows_per_image: None,
				},
				wgpu::Extent3d {
					width: glyph.width,
					height: glyph.height,
					depth_or_array_layers: 1,
				},
			);
		}
	}

	/// Writes the frame's paint records into the universal `Rgba32Float` 2D
	/// paint texture, returning whether the texture was replaced.
	fn upload_paints(&mut self, frame: &Frame) -> bool {
		let rows = frame.paints.len().div_ceil(PAINTS_PER_ROW).max(1) as u32;
		let replaced = self
			.paint_tex
			.as_ref()
			.is_none_or(|(_, capacity)| *capacity < rows);

		if replaced {
			let capacity = rows.next_power_of_two();
			let texture = self.device.create_texture(&wgpu::TextureDescriptor {
				label: Some("leptoskit_canvas paints"),
				size: wgpu::Extent3d {
					width: PAINT_TEX_WIDTH,
					height: capacity,
					depth_or_array_layers: 1,
				},
				mip_level_count: 1,
				sample_count: 1,
				dimension: wgpu::TextureDimension::D2,
				format: wgpu::TextureFormat::Rgba32Float,
				usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
				view_formats: &[],
			});
			self.paint_tex = Some((texture, capacity));
		}

		if let Some((texture, _)) = &self.paint_tex {
			let padded_len = rows as usize * PAINTS_PER_ROW;
			self.paint_staging.clear();
			self.paint_staging.extend_from_slice(&frame.paints);
			self.paint_staging
				.resize(padded_len, PaintRecord::default());
			self.queue.write_texture(
				texture.as_image_copy(),
				bytemuck::cast_slice(&self.paint_staging),
				wgpu::TexelCopyBufferLayout {
					offset: 0,
					bytes_per_row: Some(PAINT_TEX_WIDTH * 16),
					rows_per_image: None,
				},
				wgpu::Extent3d {
					width: PAINT_TEX_WIDTH,
					height: rows,
					depth_or_array_layers: 1,
				},
			);
		}

		replaced
	}

	/// Writes the gradient ramps, returning whether the texture was replaced.
	fn upload_ramps(&mut self, frame: &Frame) -> bool {
		let rows = frame.ramp_rows().max(1) as u32;
		let replaced = self
			.ramps
			.as_ref()
			.is_none_or(|(_, capacity)| *capacity < rows);

		if replaced {
			let capacity = rows.next_power_of_two();
			let texture = self.device.create_texture(&wgpu::TextureDescriptor {
				label: Some("leptoskit_canvas ramps"),
				size: wgpu::Extent3d {
					width: RAMP_WIDTH as u32,
					height: capacity,
					depth_or_array_layers: 1,
				},
				mip_level_count: 1,
				sample_count: 1,
				dimension: wgpu::TextureDimension::D2,
				format: wgpu::TextureFormat::Rgba8Unorm,
				usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
				view_formats: &[],
			});
			self.ramps = Some((texture, capacity));
		}

		if let Some((texture, _)) = &self.ramps
			&& !frame.ramps.is_empty()
		{
			self.queue.write_texture(
				texture.as_image_copy(),
				&frame.ramps,
				wgpu::TexelCopyBufferLayout {
					offset: 0,
					bytes_per_row: Some(RAMP_WIDTH as u32 * 4),
					rows_per_image: None,
				},
				wgpu::Extent3d {
					width: RAMP_WIDTH as u32,
					height: frame.ramp_rows() as u32,
					depth_or_array_layers: 1,
				},
			);
		}
		replaced
	}

	fn globals_bind_group(&self) -> Option<wgpu::BindGroup> {
		let globals = self.globals.buffer.as_ref()?;
		let (paints, _) = self.paint_tex.as_ref()?;
		let (ramps, _) = self.ramps.as_ref()?;
		let paints = paints.create_view(&wgpu::TextureViewDescriptor::default());
		let ramps = ramps.create_view(&wgpu::TextureViewDescriptor::default());
		Some(self.device.create_bind_group(&wgpu::BindGroupDescriptor {
			label: Some("leptoskit_canvas globals"),
			layout: &self.globals_layout,
			entries: &[
				wgpu::BindGroupEntry {
					binding: 0,
					resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
						buffer: globals,
						offset: 0,
						size: wgpu::BufferSize::new(GLOBALS_SIZE),
					}),
				},
				wgpu::BindGroupEntry {
					binding: 1,
					resource: wgpu::BindingResource::TextureView(&paints),
				},
				wgpu::BindGroupEntry {
					binding: 2,
					resource: wgpu::BindingResource::TextureView(&ramps),
				},
				wgpu::BindGroupEntry {
					binding: 3,
					resource: wgpu::BindingResource::Sampler(&self.sampler),
				},
			],
		}))
	}

	/// Creates the textures for drawing level `index` at `(width, height)`.
	fn level(&self, index: usize, width: u32, height: u32) -> Level {
		let texture = |label, format, samples, usage| {
			self.device
				.create_texture(&wgpu::TextureDescriptor {
					label: Some(label),
					size: wgpu::Extent3d {
						width,
						height,
						depth_or_array_layers: 1,
					},
					mip_level_count: 1,
					sample_count: samples,
					dimension: wgpu::TextureDimension::D2,
					format,
					usage,
					view_formats: &[],
				})
				.create_view(&wgpu::TextureViewDescriptor::default())
		};
		let attachment = wgpu::TextureUsages::RENDER_ATTACHMENT;
		let resolve = (index > 0).then(|| {
			ColorTarget::new(
				&self.device,
				"leptoskit_canvas layer",
				self.format,
				width,
				height,
				attachment | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC,
				&self.layer_layout,
			)
		});
		let msaa = (self.sample_count > 1).then(|| {
			texture(
				"leptoskit_canvas samples",
				self.format,
				self.sample_count,
				attachment,
			)
		});
		Level {
			size: (width, height),
			msaa,
			stencil: texture(
				"leptoskit_canvas stencil",
				STENCIL_FORMAT,
				self.sample_count,
				attachment,
			),
			resolve,
		}
	}

	fn kawase_bind_group(&self, src_view: &wgpu::TextureView) -> Option<wgpu::BindGroup> {
		let buf = self.kawase_uniforms.buffer.as_ref()?;
		Some(self.device.create_bind_group(&wgpu::BindGroupDescriptor {
			label: Some("leptoskit_canvas kawase"),
			layout: &self.kawase_layout,
			entries: &[
				wgpu::BindGroupEntry {
					binding: 0,
					resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
						buffer: buf,
						offset: 0,
						size: wgpu::BufferSize::new(KAWASE_UNIFORM_SIZE),
					}),
				},
				wgpu::BindGroupEntry {
					binding: 1,
					resource: wgpu::BindingResource::TextureView(src_view),
				},
				wgpu::BindGroupEntry {
					binding: 2,
					resource: wgpu::BindingResource::Sampler(&self.sampler),
				},
			],
		}))
	}

	/// Runs a single fullscreen Kawase downsample, upsample, or blit pass.
	fn run_fs_pass(
		&self,
		encoder: &mut wgpu::CommandEncoder,
		pipeline: &wgpu::RenderPipeline,
		src_view: &wgpu::TextureView,
		dst_view: &wgpu::TextureView,
		dyn_offset: u32,
	) {
		let Some(bg) = self.kawase_bind_group(src_view) else {
			return;
		};
		let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
			label: Some("leptoskit_canvas post"),
			color_attachments: &[Some(wgpu::RenderPassColorAttachment {
				view: dst_view,
				depth_slice: None,
				resolve_target: None,
				ops: wgpu::Operations {
					load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
					store: wgpu::StoreOp::Store,
				},
			})],
			depth_stencil_attachment: None,
			..wgpu::RenderPassDescriptor::default()
		});
		pass.set_pipeline(pipeline);
		pass.set_bind_group(0, &bg, &[dyn_offset]);
		pass.draw(0..3, 0..1);
	}

	/// Executes Dual Kawase blur from `src` (size `w×h`) through `scratch.mips`
	/// into `dst` (size `w×h`), advancing `kawase_cursor`.
	fn run_kawase_chain(
		&self,
		encoder: &mut wgpu::CommandEncoder,
		scratch: &BlurScratch,
		src: &ColorTarget,
		dst: &ColorTarget,
		radius_px: f32,
		kawase_cursor: &mut u32,
	) {
		let (w, h) = src.size;
		let (mips_spec, _) = kawase_plan(w, h, radius_px);

		if mips_spec.is_empty() {
			encoder.copy_texture_to_texture(
				src.texture.as_image_copy(),
				dst.texture.as_image_copy(),
				wgpu::Extent3d {
					width: w,
					height: h,
					depth_or_array_layers: 1,
				},
			);

			return;
		}

		let iters = mips_spec.len();
		// Downsample chain: src -> mip[0] -> ... -> mip[iters - 1]
		let mut cur_view = &src.view;

		for i in 0..iters {
			let off = *kawase_cursor * self.kawase_stride;
			*kawase_cursor += 1;
			self.run_fs_pass(
				encoder,
				&self.kawase_down,
				cur_view,
				&scratch.mips[i].view,
				off,
			);
			cur_view = &scratch.mips[i].view;
		}

		// Upsample chain: mip[iters - 1] -> ... -> mip[0] -> dst
		for i in (0..iters).rev() {
			let off = *kawase_cursor * self.kawase_stride;
			*kawase_cursor += 1;
			let next_view = if i == 0 {
				&dst.view
			} else {
				&scratch.mips[i - 1].view
			};

			self.run_fs_pass(
				encoder,
				&self.kawase_up,
				&scratch.mips[i].view,
				next_view,
				off,
			);
		}
	}

	fn run_blur_layer(
		&self,
		encoder: &mut wgpu::CommandEncoder,
		level: usize,
		bounds: ScissorRect,
		radius_px: f32,
		kawase_cursor: &mut u32,
	) {
		let w = bounds.w.max(1);
		let h = bounds.h.max(1);
		let (Some(src_layer), Some(scratch), Some(dst_blur)) = (
			self.levels[level].resolve.as_ref(),
			self.blur_scratch.get(&(w, h)),
			self.blurred_layers.get(&(level, w, h)),
		) else {
			return;
		};
		encoder.copy_texture_to_texture(
			src_layer.texture.as_image_copy(),
			scratch.sharp.texture.as_image_copy(),
			wgpu::Extent3d {
				width: w.min(src_layer.size.0),
				height: h.min(src_layer.size.1),
				depth_or_array_layers: 1,
			},
		);
		self.run_kawase_chain(
			encoder,
			scratch,
			&scratch.sharp,
			dst_blur,
			radius_px,
			kawase_cursor,
		);
	}

	fn level_color_target(&self, level: usize) -> Option<&ColorTarget> {
		if level == 0 {
			self.level0_color.as_ref()
		} else {
			self.levels[level].resolve.as_ref()
		}
	}

	/// Records every pre-pass and render pass of the frame, discarding
	/// transient MSAA and stencil attachments on the final pass of each level
	/// to avoid DRAM tile writeback on tile-based GPUs.
	#[allow(clippy::too_many_lines)]
	fn record(
		&self,
		encoder: &mut wgpu::CommandEncoder,
		frame: &Frame,
		target: &wgpu::TextureView,
	) {
		let Some(bind_group) = &self.bind_group else {
			return;
		};
		let level0_view = if frame.needs_backdrop {
			self.level0_color.as_ref().map_or(target, |c| &c.view)
		} else {
			target
		};

		let mut kawase_cursor = 1u32;

		for (seg_idx, segment) in frame.segments.iter().enumerate() {
			match segment.pre_pass {
				Some(PrePass::BlurLayer {
					level,
					bounds,
					radius_px,
				}) => {
					self.run_blur_layer(encoder, level, bounds, radius_px, &mut kawase_cursor);
				}
				Some(PrePass::CopyBackdrop {
					level,
					bounds,
					blur_radius_px,
					also_blur_layer,
				}) => {
					if let Some((child, lbounds, lrad)) = also_blur_layer {
						self.run_blur_layer(encoder, child, lbounds, lrad, &mut kawase_cursor);
					}

					let w = bounds.w.max(1);
					let h = bounds.h.max(1);
					if let (Some(src), Some(scratch)) = (
						self.level_color_target(level),
						self.blur_scratch.get(&(w, h)),
					) {
						encoder.copy_texture_to_texture(
							src.texture.as_image_copy(),
							scratch.sharp.texture.as_image_copy(),
							wgpu::Extent3d {
								width: w.min(src.size.0),
								height: h.min(src.size.1),
								depth_or_array_layers: 1,
							},
						);

						if blur_radius_px > 0.25 {
							self.run_kawase_chain(
								encoder,
								scratch,
								&scratch.sharp,
								&scratch.blurred,
								blur_radius_px,
								&mut kawase_cursor,
							);
						}
					}
				}
				None => {}
			}

			let level = &self.levels[segment.level];
			let resolve = level
				.resolve
				.as_ref()
				.map_or(level0_view, |color| &color.view);
			let continued_later = frame.segments[seg_idx + 1..]
				.iter()
				.any(|later| later.level == segment.level && !later.clear);

			let (color_view, resolve_target, color_store) = match &level.msaa {
				Some(msaa) => (
					msaa,
					Some(resolve),
					if continued_later {
						wgpu::StoreOp::Store
					} else {
						wgpu::StoreOp::Discard
					},
				),
				None => (resolve, None, wgpu::StoreOp::Store),
			};
			let stencil_store = if continued_later {
				wgpu::StoreOp::Store
			} else {
				wgpu::StoreOp::Discard
			};

			let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
				label: Some("leptoskit_canvas"),
				color_attachments: &[Some(wgpu::RenderPassColorAttachment {
					view: color_view,
					depth_slice: None,
					resolve_target,
					ops: wgpu::Operations {
						load: if segment.clear {
							wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT)
						} else {
							wgpu::LoadOp::Load
						},

						store: color_store,
					},
				})],
				depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
					view: &level.stencil,
					depth_ops: Some(wgpu::Operations {
						load: if segment.clear {
							wgpu::LoadOp::Clear(1.0)
						} else {
							wgpu::LoadOp::Load
						},

						store: wgpu::StoreOp::Discard,
					}),
					stencil_ops: Some(wgpu::Operations {
						load: if segment.clear {
							wgpu::LoadOp::Clear(0)
						} else {
							wgpu::LoadOp::Load
						},

						store: stencil_store,
					}),
				}),
				..wgpu::RenderPassDescriptor::default()
			});

			let dyn_offset = seg_idx as u32 * self.globals_stride;
			pass.set_bind_group(0, bind_group, &[dyn_offset]);
			pass.set_viewport(
				0.0,
				0.0,
				segment.bounds.w.max(1) as f32,
				segment.bounds.h.max(1) as f32,
				0.0,
				1.0,
			);

			let mut state = PassState {
				globals_bound: true,
				..PassState::default()
			};

			for step in &frame.steps[segment.steps.clone()] {
				let sx = step
					.scissor
					.x
					.saturating_sub(segment.bounds.x)
					.min(segment.bounds.w);
				let sy = step
					.scissor
					.y
					.saturating_sub(segment.bounds.y)
					.min(segment.bounds.h);
				let sw = step.scissor.w.min(segment.bounds.w.saturating_sub(sx));
				let sh = step.scissor.h.min(segment.bounds.h.saturating_sub(sy));

				if sw == 0 || sh == 0 {
					continue;
				}

				let scissor = [sx, sy, sw, sh];

				if state.scissor != Some(scissor) {
					pass.set_scissor_rect(sx, sy, sw, sh);
					state.scissor = Some(scissor);
				}

				if state.stencil != Some(step.stencil) {
					pass.set_stencil_reference(step.stencil);
					state.stencil = Some(step.stencil);
				}

				self.draw(
					&mut pass,
					frame,
					segment.bounds,
					bind_group,
					dyn_offset,
					&step.draw,
					&mut state,
				);
			}
		}

		// When level 0 rendered offscreen for backdrop sampling, blit it to
		// the caller's target in one pass.
		if frame.needs_backdrop
			&& let Some(offscreen) = self.level0_color.as_ref()
		{
			self.run_fs_pass(encoder, &self.blit, &offscreen.view, target, 0);
		}
	}

	#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
	fn draw(
		&self,
		pass: &mut wgpu::RenderPass<'_>,
		frame: &Frame,
		segment_bounds: ScissorRect,
		globals_bg: &wgpu::BindGroup,
		globals_offset: u32,
		draw: &Draw,
		state: &mut PassState,
	) {
		let ensure_globals = |pass: &mut wgpu::RenderPass<'_>, state: &mut PassState| {
			if !state.globals_bound {
				pass.set_bind_group(0, globals_bg, &[globals_offset]);
				state.globals_bound = true;
			}
		};

		match draw {
			Draw::Quads(range) => {
				let Some(instances) = self.instances.slice() else {
					return;
				};
				ensure_globals(pass, state);
				if state.pipeline != Some(ActivePipeline::Quad) {
					pass.set_pipeline(&self.quad);
					pass.set_vertex_buffer(0, instances);
					state.pipeline = Some(ActivePipeline::Quad);
				}

				pass.draw(0..4, range.clone());
			}
			Draw::Mesh(range) | Draw::ClipPush(range) | Draw::ClipPop(range) => {
				let (Some(vertices), Some(indices)) = (self.vertices.slice(), self.indices.slice())
				else {
					return;
				};
				if range.is_empty() {
					return;
				}

				ensure_globals(pass, state);
				let (target_kind, pipeline) = match draw {
					Draw::ClipPush(_) => (ActivePipeline::ClipPush, &self.clip_push),
					Draw::ClipPop(_) => (ActivePipeline::ClipPop, &self.clip_pop),
					_ => (ActivePipeline::Mesh, &self.mesh),
				};

				let need_mesh_buffers = !matches!(
					state.pipeline,
					Some(ActivePipeline::Mesh | ActivePipeline::ClipPush | ActivePipeline::ClipPop)
				);
				if state.pipeline != Some(target_kind) {
					pass.set_pipeline(pipeline);
					state.pipeline = Some(target_kind);
				}
				if need_mesh_buffers {
					pass.set_vertex_buffer(0, vertices);
					pass.set_index_buffer(indices, wgpu::IndexFormat::Uint32);
				}

				pass.draw_indexed(range.clone(), 0, 0..1);
			}
			Draw::ColorMesh(range) => {
				let (Some(vertices), Some(indices)) =
					(self.color_vertices.slice(), self.color_indices.slice())
				else {
					return;
				};
				if range.is_empty() {
					return;
				}

				ensure_globals(pass, state);
				if state.pipeline != Some(ActivePipeline::ColorMesh) {
					pass.set_pipeline(&self.color_mesh);
					pass.set_vertex_buffer(0, vertices);
					pass.set_index_buffer(indices, wgpu::IndexFormat::Uint32);
					state.pipeline = Some(ActivePipeline::ColorMesh);
				}

				pass.draw_indexed(range.clone(), 0, 0..1);
			}
			Draw::Image { image, instance } => {
				let (Some(instances), Some(uploaded)) =
					(self.image_instances.slice(), self.images.get(image))
				else {
					return;
				};
				ensure_globals(pass, state);
				if state.pipeline != Some(ActivePipeline::Image) {
					pass.set_pipeline(&self.image_quad);
					pass.set_vertex_buffer(0, instances);
					state.pipeline = Some(ActivePipeline::Image);
				}

				let key = Group1Key::Image(*image);
				if state.group1 != Some(key) {
					pass.set_bind_group(1, &uploaded.bind_group, &[]);
					state.group1 = Some(key);
				}

				pass.draw(0..4, *instance..*instance + 1);
			}
			Draw::Composite {
				level,
				instance,
				blend,
				blurred,
			} => {
				let Some(composites) = self.composites.slice() else {
					return;
				};
				let (bg, key) = if *blurred {
					let bounds = frame.composites[*instance as usize].bounds;
					let w = (bounds[2] as u32).max(1);
					let h = (bounds[3] as u32).max(1);
					let Some(blur_target) = self.blurred_layers.get(&(*level, w, h)) else {
						return;
					};
					(&blur_target.layer_bg, Group1Key::BlurredLayer(*level, w, h))
				} else {
					let Some(layer) = self.levels[*level].resolve.as_ref() else {
						return;
					};
					(&layer.layer_bg, Group1Key::Layer(*level))
				};
				let pipeline = if *blend == BlendMode::SrcOver {
					&self.composite
				} else {
					let Some(pipe) = self.composite_blends.get(blend) else {
						return;
					};
					pipe
				};

				ensure_globals(pass, state);
				if state.pipeline != Some(ActivePipeline::Composite(*blend)) {
					pass.set_pipeline(pipeline);
					pass.set_vertex_buffer(0, composites);
					state.pipeline = Some(ActivePipeline::Composite(*blend));
				}
				if state.group1 != Some(key) {
					pass.set_bind_group(1, bg, &[]);
					state.group1 = Some(key);
				}

				pass.draw(0..4, *instance..*instance + 1);
			}
			Draw::BlendComposite(idx) => {
				let b = frame.blends[*idx];
				let Some(buf) = self.blend_uniforms.buffer.as_ref() else {
					return;
				};
				let src_view = if b.blurred {
					let w = (b.bounds[2] as u32).max(1);
					let h = (b.bounds[3] as u32).max(1);
					let Some(blur_target) = self.blurred_layers.get(&(b.level, w, h)) else {
						return;
					};
					&blur_target.view
				} else {
					let Some(layer) = self.levels[b.level].resolve.as_ref() else {
						return;
					};
					&layer.view
				};

				let Some(scratch) = self
					.blur_scratch
					.get(&(segment_bounds.w.max(1), segment_bounds.h.max(1)))
				else {
					return;
				};
				let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
					label: Some("leptoskit_canvas w3c blend"),
					layout: &self.blend_layout,
					entries: &[
						wgpu::BindGroupEntry {
							binding: 0,
							resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
								buffer: buf,
								offset: 0,
								size: wgpu::BufferSize::new(BLEND_UNIFORM_SIZE),
							}),
						},
						wgpu::BindGroupEntry {
							binding: 1,
							resource: wgpu::BindingResource::TextureView(src_view),
						},
						wgpu::BindGroupEntry {
							binding: 2,
							resource: wgpu::BindingResource::TextureView(&scratch.sharp.view),
						},
					],
				});
				if state.pipeline != Some(ActivePipeline::Blend) {
					pass.set_pipeline(&self.blend_pipeline);
					state.pipeline = Some(ActivePipeline::Blend);
				}

				let off = *idx as u32 * self.blend_stride;
				pass.set_bind_group(0, &bg, &[off]);
				state.globals_bound = false;
				pass.draw(0..4, 0..1);
			}
			Draw::Backdrop(idx) => {
				let bd = frame.backdrops[*idx];
				let (Some(buf), Some(scratch)) = (
					self.backdrop_uniforms.buffer.as_ref(),
					self.blur_scratch
						.get(&(segment_bounds.w.max(1), segment_bounds.h.max(1))),
				) else {
					return;
				};
				let blurred_view = if bd.glass1[2] > 0.25 {
					&scratch.blurred.view
				} else {
					&scratch.sharp.view
				};

				let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
					label: Some("leptoskit_canvas backdrop"),
					layout: &self.backdrop_layout,
					entries: &[
						wgpu::BindGroupEntry {
							binding: 0,
							resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
								buffer: buf,
								offset: 0,
								size: wgpu::BufferSize::new(BACKDROP_UNIFORM_SIZE),
							}),
						},
						wgpu::BindGroupEntry {
							binding: 1,
							resource: wgpu::BindingResource::TextureView(blurred_view),
						},
						wgpu::BindGroupEntry {
							binding: 2,
							resource: wgpu::BindingResource::TextureView(&scratch.sharp.view),
						},
						wgpu::BindGroupEntry {
							binding: 3,
							resource: wgpu::BindingResource::Sampler(&self.sampler),
						},
					],
				});
				if state.pipeline != Some(ActivePipeline::Backdrop) {
					pass.set_pipeline(&self.backdrop_pipeline);
					state.pipeline = Some(ActivePipeline::Backdrop);
				}

				let off = *idx as u32 * self.backdrop_stride;
				pass.set_bind_group(0, &bg, &[off]);
				state.globals_bound = false;
				pass.draw(0..4, 0..1);
			}
			Draw::Effect(idx) => {
				let ef = frame.effects[*idx];
				let (Some(pipeline), Some(bg)) =
					(self.effects.get(&ef.effect), self.effect_bg.as_ref())
				else {
					return;
				};
				if state.pipeline != Some(ActivePipeline::Effect)
					|| state.active_effect != Some(ef.effect)
				{
					pass.set_pipeline(pipeline);
					state.pipeline = Some(ActivePipeline::Effect);
					state.active_effect = Some(ef.effect);
				}
				let off = *idx as u32 * self.effect_stride;
				pass.set_bind_group(0, bg, &[off]);
				state.globals_bound = false;
				pass.draw(0..4, 0..1);
			}
			Draw::Glyphs(range) => {
				let Some(instances) = self.glyph_instances.slice() else {
					return;
				};
				if range.is_empty() {
					return;
				}

				ensure_globals(pass, state);
				if state.pipeline != Some(ActivePipeline::Glyph) {
					pass.set_pipeline(&self.glyph_quad);
					pass.set_vertex_buffer(0, instances);
					state.pipeline = Some(ActivePipeline::Glyph);
				}
				if state.group1 != Some(Group1Key::GlyphAtlas) {
					pass.set_bind_group(1, &self.glyph_atlas_bg, &[]);
					state.group1 = Some(Group1Key::GlyphAtlas);
				}

				pass.draw(0..4, range.clone());
			}
		}
	}

	/// Draws `scene` offscreen and reads it back as RGBA bytes, four per
	/// pixel, row by row, with premultiplied alpha. The renderer's format
	/// must be 8-bit RGBA or BGRA.
	#[cfg(not(target_arch = "wasm32"))]
	pub fn render_to_rgba(
		&mut self,
		scene: &Scene,
		width: u32,
		height: u32,
		scale: f32,
	) -> Result<Vec<u8>, Error> {
		use wgpu::TextureFormat as F;

		let swap = match self.format {
			F::Rgba8Unorm | F::Rgba8UnormSrgb => false,
			F::Bgra8Unorm | F::Bgra8UnormSrgb => true,
			format => return Err(Error::UnsupportedFormat(format)),
		};

		if width == 0 || height == 0 {
			return Ok(Vec::new());
		}

		let size = wgpu::Extent3d {
			width,
			height,
			depth_or_array_layers: 1,
		};
		let limit = self.device.limits().max_texture_dimension_2d;

		if width > limit || height > limit {
			return Err(Error::TooLarge {
				width,
				height,
				limit,
			});
		}

		let texture = self.device.create_texture(&wgpu::TextureDescriptor {
			label: Some("leptoskit_canvas offscreen"),
			size,
			mip_level_count: 1,
			sample_count: 1,
			dimension: wgpu::TextureDimension::D2,
			format: self.format,
			usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
			view_formats: &[],
		});
		let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
		self.render(scene, &view, width, height, scale)?;
		let row = width as usize * 4;
		let padded = row.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT as usize);
		let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
			label: Some("leptoskit_canvas readback"),
			size: (padded * height as usize) as u64,
			usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
			mapped_at_creation: false,
		});
		let mut encoder = self
			.device
			.create_command_encoder(&wgpu::CommandEncoderDescriptor {
				label: Some("leptoskit_canvas readback"),
			});
		encoder.copy_texture_to_buffer(
			texture.as_image_copy(),
			wgpu::TexelCopyBufferInfo {
				buffer: &buffer,
				layout: wgpu::TexelCopyBufferLayout {
					offset: 0,
					bytes_per_row: Some(padded as u32),
					rows_per_image: None,
				},
			},
			size,
		);
		self.queue.submit([encoder.finish()]);
		let (sender, receiver) = std::sync::mpsc::channel();
		buffer.map_async(wgpu::MapMode::Read, .., move |result| {
			let _ = sender.send(result);
		});
		self.device
			.poll(wgpu::PollType::wait_indefinitely())
			.map_err(|error| Error::Readback(error.to_string()))?;
		receiver
			.recv()
			.map_err(|error| Error::Readback(error.to_string()))?
			.map_err(|error| Error::Readback(error.to_string()))?;
		let mapped = buffer
			.get_mapped_range(..)
			.map_err(|error| Error::Readback(error.to_string()))?;
		let mut pixels = Vec::with_capacity(row * height as usize);

		for line in mapped.chunks(padded) {
			pixels.extend_from_slice(&line[..row]);
		}

		drop(mapped);
		buffer.unmap();

		if swap {
			for pixel in pixels.as_chunks_mut::<4>().0 {
				pixel.swap(0, 2);
			}
		}

		Ok(pixels)
	}

	/// Draws `scene` into an offscreen `Rgba16Float` HDR target and reads back
	/// premultiplied extended linear sRGB (`scRGB`) pixels as `[r, g, b, a]`
	/// `f32` quads. Preserves wide-gamut Display P3 (negative / >1.0 channels)
	/// and HDR values above SDR white (`1.0`).
	#[cfg(not(target_arch = "wasm32"))]
	pub fn render_to_rgba16f(
		&mut self,
		scene: &Scene,
		width: u32,
		height: u32,
		scale: f32,
	) -> Result<Vec<[f32; 4]>, Error> {
		if self.format != wgpu::TextureFormat::Rgba16Float {
			return Err(Error::UnsupportedFormat(self.format));
		}

		if width == 0 || height == 0 {
			return Ok(Vec::new());
		}

		let size = wgpu::Extent3d {
			width,
			height,
			depth_or_array_layers: 1,
		};
		let limit = self.device.limits().max_texture_dimension_2d;

		if width > limit || height > limit {
			return Err(Error::TooLarge {
				width,
				height,
				limit,
			});
		}

		let texture = self.device.create_texture(&wgpu::TextureDescriptor {
			label: Some("leptoskit_canvas hdr offscreen"),
			size,
			mip_level_count: 1,
			sample_count: 1,
			dimension: wgpu::TextureDimension::D2,
			format: wgpu::TextureFormat::Rgba16Float,
			usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
			view_formats: &[],
		});
		let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
		self.render(scene, &view, width, height, scale)?;

		let row_bytes = width as usize * 8;
		let padded = row_bytes.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT as usize);
		let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
			label: Some("leptoskit_canvas hdr readback"),
			size: (padded * height as usize) as u64,
			usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
			mapped_at_creation: false,
		});
		let mut encoder = self
			.device
			.create_command_encoder(&wgpu::CommandEncoderDescriptor {
				label: Some("leptoskit_canvas hdr readback"),
			});
		encoder.copy_texture_to_buffer(
			texture.as_image_copy(),
			wgpu::TexelCopyBufferInfo {
				buffer: &buffer,
				layout: wgpu::TexelCopyBufferLayout {
					offset: 0,
					bytes_per_row: Some(padded as u32),
					rows_per_image: None,
				},
			},
			size,
		);
		self.queue.submit([encoder.finish()]);
		let (sender, receiver) = std::sync::mpsc::channel();
		buffer.map_async(wgpu::MapMode::Read, .., move |result| {
			let _ = sender.send(result);
		});
		self.device
			.poll(wgpu::PollType::wait_indefinitely())
			.map_err(|error| Error::Readback(error.to_string()))?;
		receiver
			.recv()
			.map_err(|error| Error::Readback(error.to_string()))?
			.map_err(|error| Error::Readback(error.to_string()))?;
		let mapped = buffer
			.get_mapped_range(..)
			.map_err(|error| Error::Readback(error.to_string()))?;

		let mut pixels = Vec::with_capacity(width as usize * height as usize);

		for line in mapped.chunks(padded) {
			for texel in line[..row_bytes].as_chunks::<8>().0 {
				let r = u16::from_le_bytes([texel[0], texel[1]]);
				let g = u16::from_le_bytes([texel[2], texel[3]]);
				let b = u16::from_le_bytes([texel[4], texel[5]]);
				let a = u16::from_le_bytes([texel[6], texel[7]]);
				pixels.push([
					crate::color::f16_to_f32(r),
					crate::color::f16_to_f32(g),
					crate::color::f16_to_f32(b),
					crate::color::f16_to_f32(a),
				]);
			}
		}

		drop(mapped);
		buffer.unmap();
		Ok(pixels)
	}
}

/// Creates a device with no window, for drawing offscreen.
#[cfg(not(target_arch = "wasm32"))]
pub fn headless_device() -> Result<(wgpu::Device, wgpu::Queue), Error> {
	let gpu = leptoskit_gpu::GpuDevice::headless().map_err(|error| match error {
		leptoskit_gpu::GpuError::NoAdapter(msg) => Error::NoAdapter(msg),
		other => Error::Device(other.to_string()),
	})?;

	Ok((gpu.device().clone(), gpu.queue().clone()))
}

/// Draws `scene` on a GPU device of its own and returns the pixels as RGBA
/// bytes, four per pixel, row by row, with premultiplied alpha. `width` and
/// `height` are in pixels and `scale` is how many pixels make one point.
///
/// It creates a device every call, so it suits tests and one-off images;
/// keep a [`Renderer`] to draw repeatedly.
#[cfg(not(target_arch = "wasm32"))]
pub fn render_to_rgba(
	scene: &Scene,
	width: u32,
	height: u32,
	scale: f32,
) -> Result<Vec<u8>, Error> {
	let gpu = leptoskit_gpu::GpuDevice::headless().map_err(|error| match error {
		leptoskit_gpu::GpuError::NoAdapter(msg) => Error::NoAdapter(msg),
		other => Error::Device(other.to_string()),
	})?;

	Renderer::from_gpu(&gpu, wgpu::TextureFormat::Rgba8Unorm)
		.render_to_rgba(scene, width, height, scale)
}

/// Draws `scene` on a headless GPU device into an `Rgba16Float` extended-linear
/// HDR / wide-gamut target and returns premultiplied `[r, g, b, a]` `f32`
/// pixels.
#[cfg(not(target_arch = "wasm32"))]
pub fn render_to_rgba16f(
	scene: &Scene,
	width: u32,
	height: u32,
	scale: f32,
) -> Result<Vec<[f32; 4]>, Error> {
	let gpu = leptoskit_gpu::GpuDevice::headless().map_err(|error| match error {
		leptoskit_gpu::GpuError::NoAdapter(msg) => Error::NoAdapter(msg),
		other => Error::Device(other.to_string()),
	})?;

	Renderer::from_gpu(&gpu, wgpu::TextureFormat::Rgba16Float)
		.render_to_rgba16f(scene, width, height, scale)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn errors_describe_themselves_and_availability() {
		assert_eq!(
			Error::NoAdapter("none".into()).to_string(),
			"no GPU adapter is available: none"
		);
		assert_eq!(
			Error::Device("denied".into()).to_string(),
			"the GPU device could not be created: denied"
		);
		assert_eq!(
			Error::TooLarge {
				width: 100,
				height: 1,
				limit: 99
			}
			.to_string(),
			"the canvas is 100×1 pixels, larger than the GPU limit of 99"
		);
		assert_eq!(
			Error::TooManyImages.to_string(),
			format!("image limit of {MAX_IMAGES} reached")
		);
		assert_eq!(Error::InvalidImage.to_string(), "invalid image data");
		assert_eq!(
			Error::UnsupportedFormat(wgpu::TextureFormat::Rg16Float).to_string(),
			"pixels cannot be read back from the Rg16Float format"
		);
		assert_eq!(
			Error::Readback("lost".into()).to_string(),
			"reading the pixels back failed: lost"
		);
		assert!(Error::NoAdapter("none".into()).is_unavailable());

		assert!(Error::Device("denied".into()).is_unavailable());
		assert!(
			!Error::TooLarge {
				width: 9,
				height: 9,
				limit: 8
			}
			.is_unavailable()
		);
		assert!(!Error::TooManyImages.is_unavailable());
		assert!(!Error::InvalidImage.is_unavailable());
		assert!(!Error::UnsupportedFormat(wgpu::TextureFormat::Rg16Float).is_unavailable());
		assert!(!Error::Readback("lost".into()).is_unavailable());
	}
}

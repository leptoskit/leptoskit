//! The device every view shares: one per process, with the environment,
//! shaders, pipelines, and uploaded assets that all of its renderers reuse.
// The browser has one thread, where wgpu's types are neither `Send` nor
// `Sync`; the `Arc`s share them between renderers, not threads.
#![cfg_attr(target_arch = "wasm32", allow(clippy::arc_with_non_send_sync))]

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::OnceLock;
use std::sync::Weak;

use crate::asset::Asset;
use crate::environment;
use crate::upload::GpuAsset;

pub use leptoskit_gpu::Backend;
pub use leptoskit_gpu::Capabilities;
pub use leptoskit_gpu::GpuDevice;
pub use leptoskit_gpu::GpuError as Error;
pub use leptoskit_gpu::RenderTier;
#[cfg(all(feature = "web", target_arch = "wasm32"))]
pub(crate) use leptoskit_gpu::surface_alpha_mode;

/// A GPU device and everything its 3D renderers share.
///
/// Wraps a shared [`GpuDevice`] from `leptoskit_gpu` (so 2D canvases, 3D
/// scenes, vector animations, and game overlays share one process-wide
/// `wgpu::Device` and `wgpu::Queue`) together with lazily baked 3D environment
/// maps, pipelines, and uploaded glTF assets. Cloning is cheap.
#[derive(Clone)]
pub struct Gpu(Arc<GpuInner>);

struct GpuInner {
	device: GpuDevice,
	shared: OnceLock<Arc<Shared>>,
}

impl std::fmt::Debug for Gpu {
	fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		formatter
			.debug_struct("Gpu")
			.field("device", &self.0.device)
			.finish_non_exhaustive()
	}
}

impl Gpu {
	/// Wraps an existing shared [`GpuDevice`] from `leptoskit_gpu`.
	#[must_use]
	pub fn from_device(device: GpuDevice) -> Self {
		Self(Arc::new(GpuInner {
			device,
			shared: OnceLock::new(),
		}))
	}

	/// Finds an adapter for `backend` (compatible with `surface`, when one is
	/// given) and creates a device on it.
	pub async fn request(
		backend: Backend,
		surface: Option<&wgpu::Surface<'_>>,
	) -> Result<Self, Error> {
		GpuDevice::request(backend, surface)
			.await
			.map(Self::from_device)
	}

	/// An instance for `backend`. In the browser it detects WebGPU and
	/// falls back to WebGL2, which is why it is `async`.
	pub async fn instance(backend: Backend) -> wgpu::Instance {
		GpuDevice::instance(backend).await
	}

	/// Creates a device on an instance the caller made, such as the one a
	/// surface was created from.
	pub async fn request_on(
		instance: wgpu::Instance,
		surface: Option<&wgpu::Surface<'_>>,
	) -> Result<Self, Error> {
		GpuDevice::request_on(instance, surface)
			.await
			.map(Self::from_device)
	}

	/// Wraps a device the host already has, such as one an XR runtime chose.
	/// The device must allow the limits of
	/// `wgpu::Limits::downlevel_webgl2_defaults()`.
	pub fn from_parts(
		instance: wgpu::Instance,
		adapter: wgpu::Adapter,
		device: wgpu::Device,
		queue: wgpu::Queue,
	) -> Self {
		Self::from_device(GpuDevice::from_parts(instance, adapter, device, queue))
	}

	/// A device with no window, for drawing offscreen.
	#[cfg(not(target_arch = "wasm32"))]
	pub fn headless() -> Result<Self, Error> {
		GpuDevice::headless().map(Self::from_device)
	}

	/// The underlying shared [`GpuDevice`] from `leptoskit_gpu`.
	#[must_use]
	pub fn gpu_device(&self) -> &GpuDevice {
		&self.0.device
	}

	/// The wgpu instance, for creating surfaces.
	pub fn wgpu_instance(&self) -> &wgpu::Instance {
		self.0.device.wgpu_instance()
	}

	/// The adapter the device runs on.
	pub fn adapter(&self) -> &wgpu::Adapter {
		self.0.device.adapter()
	}

	/// The device.
	pub fn device(&self) -> &wgpu::Device {
		self.0.device.device()
	}

	/// The device's queue.
	pub fn queue(&self) -> &wgpu::Queue {
		self.0.device.queue()
	}

	/// Probed [`Capabilities`] of this device.
	#[must_use]
	pub fn capabilities(&self) -> &Capabilities {
		self.0.device.capabilities()
	}

	/// Render tier (`Modern` vs `Compat`).
	#[must_use]
	pub fn tier(&self) -> RenderTier {
		self.0.device.tier()
	}

	/// Monotonic generation of the underlying [`GpuDevice`].
	#[must_use]
	pub fn generation(&self) -> u64 {
		self.0.device.generation()
	}

	/// Whether the driver reported this device lost.
	#[must_use]
	pub fn is_lost(&self) -> bool {
		self.0.device.is_lost()
	}

	/// Whether `other` is this same device.
	pub fn same_device(&self, other: &Self) -> bool {
		self.0.device.same_device(&other.0.device)
	}

	/// The graphics API the device runs on.
	pub fn backend(&self) -> wgpu::Backend {
		self.0.device.backend()
	}

	/// Everything the device's renderers share, created on first use.
	pub(crate) fn shared(&self) -> &Arc<Shared> {
		self.0
			.shared
			.get_or_init(|| Arc::new(Shared::new(self.device(), self.queue())))
	}

	/// How many assets the device holds uploaded for its renderers.
	pub fn uploaded_assets(&self) -> usize {
		self.0.shared.get().map_or(0, |shared| shared.asset_count())
	}

	/// The largest multisample count up to 4 that `format` renders with on
	/// this adapter, paired with either the plain depth attachment or the
	/// depth-stencil attachment used for relief-print paper knockout.
	pub(crate) fn samples(&self, format: wgpu::TextureFormat, stencil: bool) -> u32 {
		let depth_format = if stencil {
			crate::upload::DEPTH_STENCIL_FORMAT
		} else {
			crate::upload::DEPTH_FORMAT
		};

		self.0.device.samples(format, Some(depth_format))
	}
}

/// A render pipeline's variant: how the mesh is skinned and blended,
/// whether back faces are culled, and whether its transform mirrors
/// triangle winding (negative determinant).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[allow(
	clippy::struct_excessive_bools,
	reason = "four orthogonal pipeline flags"
)]
pub(crate) struct Variant {
	pub skinned: bool,
	pub blend: bool,
	pub double_sided: bool,
	pub mirrored: bool,
}

impl Variant {
	/// Every variant.
	fn all() -> impl Iterator<Item = Self> {
		let flags = [false, true];
		flags.into_iter().flat_map(move |skinned| {
			flags.into_iter().flat_map(move |blend| {
				flags.into_iter().flat_map(move |double_sided| {
					flags.map(move |mirrored| Self {
						skinned,
						blend,
						double_sided,
						mirrored,
					})
				})
			})
		})
	}
}

fn buffer_layout<T>(
	step_mode: wgpu::VertexStepMode,
	attributes: &[wgpu::VertexAttribute],
) -> wgpu::VertexBufferLayout<'_> {
	wgpu::VertexBufferLayout {
		array_stride: size_of::<T>() as u64,
		step_mode,
		attributes,
	}
}

fn depth_format(stencil: bool) -> wgpu::TextureFormat {
	if stencil {
		crate::upload::DEPTH_STENCIL_FORMAT
	} else {
		crate::upload::DEPTH_FORMAT
	}
}

fn stencil_write_state() -> wgpu::StencilState {
	let face = wgpu::StencilFaceState {
		compare: wgpu::CompareFunction::Always,
		fail_op: wgpu::StencilOperation::Keep,
		depth_fail_op: wgpu::StencilOperation::Keep,
		pass_op: wgpu::StencilOperation::Replace,
	};
	wgpu::StencilState {
		front: face,
		back: face,
		read_mask: 0xff,
		write_mask: 0xff,
	}
}

fn stencil_knockout_state() -> wgpu::StencilState {
	let face = wgpu::StencilFaceState {
		compare: wgpu::CompareFunction::NotEqual,
		fail_op: wgpu::StencilOperation::Keep,
		depth_fail_op: wgpu::StencilOperation::Keep,
		pass_op: wgpu::StencilOperation::Keep,
	};
	wgpu::StencilState {
		front: face,
		back: face,
		read_mask: 0xff,
		write_mask: 0x00,
	}
}

fn depth_state(
	write: bool,
	compare: wgpu::CompareFunction,
	stencil: bool,
	write_stencil: bool,
) -> wgpu::DepthStencilState {
	wgpu::DepthStencilState {
		format: depth_format(stencil),
		depth_write_enabled: Some(write),
		depth_compare: Some(compare),

		stencil: if stencil && write_stencil {
			stencil_write_state()
		} else {
			wgpu::StencilState::default()
		},

		bias: wgpu::DepthBiasState::default(),
	}
}

fn color_target(format: wgpu::TextureFormat, blend: bool) -> [Option<wgpu::ColorTargetState>; 1] {
	[Some(wgpu::ColorTargetState {
		format,
		blend: blend.then_some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
		write_mask: wgpu::ColorWrites::ALL,
	})]
}

/// Every pipeline for one target format, sample count, depth/stencil mode,
/// and optional hardware stereo multiview mask.
pub(crate) struct Pipelines {
	pub meshes: HashMap<Variant, wgpu::RenderPipeline>,
	pub shadow: wgpu::RenderPipeline,
	pub background: wgpu::RenderPipeline,
	format: wgpu::TextureFormat,
	multisample: wgpu::MultisampleState,
	stencil: bool,
	multiview_mask: Option<std::num::NonZeroU32>,
	/// The ink outline's pipelines (`[static, skinned]` for unmirrored then
	/// mirrored transforms), compiled when a scene first draws a line, so
	/// scenes without ink never build them. `outlines_solid` omits the AR
	/// occlusion `discard` so the GPU keeps Early-Z and Early-Stencil active.
	outlines: OnceLock<[wgpu::RenderPipeline; 4]>,
	outlines_solid: OnceLock<[wgpu::RenderPipeline; 4]>,
	/// Paper knockout pipelines (`[front, back, none] × [static, skinned]`),
	/// compiled only when relief-print knockout draws.
	knockouts: OnceLock<[wgpu::RenderPipeline; 6]>,
	knockouts_solid: OnceLock<[wgpu::RenderPipeline; 6]>,
}

/// The attributes of [`InstanceRecord`](crate::upload::InstanceRecord) that
/// the outline reads: its matrix, its joints and morphs, and its ink.
const OUTLINE_INSTANCE: [wgpu::VertexAttribute; 6] = [
	wgpu::VertexAttribute {
		format: wgpu::VertexFormat::Float32x4,
		offset: 0,
		shader_location: 4,
	},
	wgpu::VertexAttribute {
		format: wgpu::VertexFormat::Float32x4,
		offset: 16,
		shader_location: 5,
	},
	wgpu::VertexAttribute {
		format: wgpu::VertexFormat::Float32x4,
		offset: 32,
		shader_location: 6,
	},
	wgpu::VertexAttribute {
		format: wgpu::VertexFormat::Float32x4,
		offset: 48,
		shader_location: 7,
	},
	wgpu::VertexAttribute {
		format: wgpu::VertexFormat::Uint32x4,
		offset: 112,
		shader_location: 11,
	},
	wgpu::VertexAttribute {
		format: wgpu::VertexFormat::Float32x4,
		offset: 128,
		shader_location: 14,
	},
];

/// Instance attributes for paper knockout: adds `tint` (for cutout alpha) to
/// `OUTLINE_INSTANCE`.
const KNOCKOUT_INSTANCE: [wgpu::VertexAttribute; 7] = [
	wgpu::VertexAttribute {
		format: wgpu::VertexFormat::Float32x4,
		offset: 0,
		shader_location: 4,
	},
	wgpu::VertexAttribute {
		format: wgpu::VertexFormat::Float32x4,
		offset: 16,
		shader_location: 5,
	},
	wgpu::VertexAttribute {
		format: wgpu::VertexFormat::Float32x4,
		offset: 32,
		shader_location: 6,
	},
	wgpu::VertexAttribute {
		format: wgpu::VertexFormat::Float32x4,
		offset: 48,
		shader_location: 7,
	},
	wgpu::VertexAttribute {
		format: wgpu::VertexFormat::Float32x4,
		offset: 64,
		shader_location: 8,
	},
	wgpu::VertexAttribute {
		format: wgpu::VertexFormat::Uint32x4,
		offset: 112,
		shader_location: 11,
	},
	wgpu::VertexAttribute {
		format: wgpu::VertexFormat::Float32x4,
		offset: 128,
		shader_location: 14,
	},
];

// The offsets above are the record's own.
const _: () = {
	use std::mem::offset_of;

	use crate::asset::Vertex;
	use crate::upload::InstanceRecord;
	assert!(offset_of!(InstanceRecord, model) == 0);
	assert!(offset_of!(InstanceRecord, tint) == 64);
	assert!(offset_of!(InstanceRecord, params) == 112);
	assert!(offset_of!(InstanceRecord, ink) == 128);
	assert!(size_of::<InstanceRecord>() == 144);
	assert!(offset_of!(Vertex, position) == 0);
	assert!(offset_of!(Vertex, normal) == 12);
	assert!(offset_of!(Vertex, uv) == 24);
	assert!(offset_of!(Vertex, color) == 40);
	assert!(offset_of!(Vertex, tangent) == 44);
	assert!(size_of::<Vertex>() == 48);
};

const SHADOW_VERTEX_ATTRS: [wgpu::VertexAttribute; 2] =
	wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3];
const SHADOW_SKIN_ATTRS: [wgpu::VertexAttribute; 2] =
	wgpu::vertex_attr_array![12 => Uint16x4, 13 => Unorm16x4];
const SHADOW_INSTANCE_ATTRS: [wgpu::VertexAttribute; 5] = [
	wgpu::VertexAttribute {
		format: wgpu::VertexFormat::Float32x4,
		offset: 0,
		shader_location: 4,
	},
	wgpu::VertexAttribute {
		format: wgpu::VertexFormat::Float32x4,
		offset: 16,
		shader_location: 5,
	},
	wgpu::VertexAttribute {
		format: wgpu::VertexFormat::Float32x4,
		offset: 32,
		shader_location: 6,
	},
	wgpu::VertexAttribute {
		format: wgpu::VertexFormat::Float32x4,
		offset: 48,
		shader_location: 7,
	},
	wgpu::VertexAttribute {
		format: wgpu::VertexFormat::Uint32x4,
		offset: 112,
		shader_location: 11,
	},
];

/// Vertex, skin, and instance buffer layouts for depth-only CSM & local shadow passes.
pub(crate) fn shadow_vertex_layouts() -> (
	wgpu::VertexBufferLayout<'static>,
	wgpu::VertexBufferLayout<'static>,
	wgpu::VertexBufferLayout<'static>,
) {
	(
		buffer_layout::<crate::asset::Vertex>(wgpu::VertexStepMode::Vertex, &SHADOW_VERTEX_ATTRS),
		buffer_layout::<crate::asset::SkinVertex>(wgpu::VertexStepMode::Vertex, &SHADOW_SKIN_ATTRS),
		buffer_layout::<crate::upload::InstanceRecord>(
			wgpu::VertexStepMode::Instance,
			&SHADOW_INSTANCE_ATTRS,
		),
	)
}

/// Hardware single-pass stereo `MULTIVIEW` shader and layouts, created lazily
/// only on devices that enable `wgpu::Features::MULTIVIEW` and render a
/// [`TargetColor::Multiview`](crate::TargetColor::Multiview) target.
pub(crate) struct MultiviewShared {
	pub globals_layout: wgpu::BindGroupLayout,
	mesh_layout: wgpu::PipelineLayout,
	shadow_layout: wgpu::PipelineLayout,
	mesh_shader: wgpu::ShaderModule,
}

/// Modern Forward+ shader and pipeline layout with `@group(3)` CSM shadows
/// and 3D Clustered Forward+ punctual lights, created lazily on `RenderTier::Modern`.
pub(crate) struct ForwardPlusShared {
	mesh_layout: wgpu::PipelineLayout,
	mesh_shader: wgpu::ShaderModule,
}

/// Generates the hardware `MULTIVIEW` stereo variant of `shader.wgsl`, reading
/// `@builtin(view_index)` in every vertex stage and forwarding it flat to
/// every fragment stage so both eyes share one render pass and one draw stream.
///
/// Kept as a deterministic source transform so mono and stereo shaders never
/// drift and `shader.wgsl` stays strictly WebGL2 / GLES 3.0 compatible.
#[must_use]
pub fn multiview_shader_source() -> String {
	let base = include_str!("shader.wgsl");
	let mut src = base
		.replace(
			"\t// Print: [paper.rgb, knockout_px]. Zero in PBR and Toon.\n\tprint_paper: vec4<f32>,\n}",
			"\t// Print: [paper.rgb, knockout_px]. Zero in PBR and Toon.\n\tprint_paper: vec4<f32>,\n\tpad_stereo: vec4<f32>,\n}\n\nstruct StereoGlobals {\n\tviews: array<Globals, 2>,\n}",
		)
		.replace(
			"@group(0) @binding(0) var<uniform> globals: Globals;",
			"@group(0) @binding(0) var<uniform> stereo_globals: StereoGlobals;\nvar<private> active_view: u32 = 0u;",
		)
		.replace("globals.", "stereo_globals.views[active_view].");

	// Add flat view_idx varying to all four varying structs and initialize it.
	for (needle, replacement) in [
		(
			"\t@location(11) tangent: vec4<f32>,\n}",
			"\t@location(11) tangent: vec4<f32>,\n\t@location(12) @interpolate(flat) view_idx: u32,\n}",
		),
		(
			"\tout.tangent = tangent;\n\treturn out;",
			"\tout.tangent = tangent;\n\tout.view_idx = active_view;\n\treturn out;",
		),
		(
			"struct OutlineVaryings {\n\t@builtin(position) clip: vec4<f32>,\n\t@location(0) @interpolate(flat) color: vec3<f32>,\n\t@location(1) view_depth: f32,\n}",
			"struct OutlineVaryings {\n\t@builtin(position) clip: vec4<f32>,\n\t@location(0) @interpolate(flat) color: vec3<f32>,\n\t@location(1) view_depth: f32,\n\t@location(2) @interpolate(flat) view_idx: u32,\n}",
		),
		(
			"fn outline(world: vec4<f32>, normal: vec3<f32>, local: vec3<f32>, ink: vec4<f32>, vertex_weight: f32, params_z: u32) -> OutlineVaryings {\n\tvar out: OutlineVaryings;",
			"fn outline(world: vec4<f32>, normal: vec3<f32>, local: vec3<f32>, ink: vec4<f32>, vertex_weight: f32, params_z: u32) -> OutlineVaryings {\n\tvar out: OutlineVaryings;\n\tout.view_idx = active_view;",
		),
		(
			"struct KnockoutVaryings {\n\t@builtin(position) clip: vec4<f32>,\n\t@location(0) @interpolate(flat) color: vec3<f32>,\n\t@location(1) view_depth: f32,\n\t@location(2) uv: vec2<f32>,\n\t@location(3) alpha: f32,\n}",
			"struct KnockoutVaryings {\n\t@builtin(position) clip: vec4<f32>,\n\t@location(0) @interpolate(flat) color: vec3<f32>,\n\t@location(1) view_depth: f32,\n\t@location(2) uv: vec2<f32>,\n\t@location(3) alpha: f32,\n\t@location(4) @interpolate(flat) view_idx: u32,\n}",
		),
		(
			"\tvar out: KnockoutVaryings;\n\tout.color = stereo_globals.views[active_view].print_paper.rgb;",
			"\tvar out: KnockoutVaryings;\n\tout.view_idx = active_view;\n\tout.color = stereo_globals.views[active_view].print_paper.rgb;",
		),
		(
			"struct ShadowVaryings {\n\t@builtin(position) clip: vec4<f32>,\n\t@location(0) local: vec2<f32>,\n\t@location(1) opacity: f32,\n\t@location(2) view_depth: f32,\n}",
			"struct ShadowVaryings {\n\t@builtin(position) clip: vec4<f32>,\n\t@location(0) local: vec2<f32>,\n\t@location(1) opacity: f32,\n\t@location(2) view_depth: f32,\n\t@location(3) @interpolate(flat) view_idx: u32,\n}",
		),
		(
			"\tout.view_depth = -(stereo_globals.views[active_view].view * world).z;\n\treturn out;\n}\n\n@fragment\nfn fs_shadow",
			"\tout.view_depth = -(stereo_globals.views[active_view].view * world).z;\n\tout.view_idx = active_view;\n\treturn out;\n}\n\n@fragment\nfn fs_shadow",
		),
		// Inject @builtin(view_index) into all 7 vertex entry points.
		(
			"fn vs_static(vertex: Vertex, instance: Instance) -> Varyings {",
			"fn vs_static(vertex: Vertex, instance: Instance, @builtin(view_index) mv_view: u32) -> Varyings {\n\tactive_view = mv_view;",
		),
		(
			"fn vs_skinned(vertex: Vertex, skin: Skin, instance: Instance) -> Varyings {",
			"fn vs_skinned(vertex: Vertex, skin: Skin, instance: Instance, @builtin(view_index) mv_view: u32) -> Varyings {\n\tactive_view = mv_view;",
		),
		(
			"fn vs_outline_static(vertex: OutlineVertex, instance: OutlineInstance, @location(15) ink_vertex: vec4<f32>) -> OutlineVaryings {",
			"fn vs_outline_static(vertex: OutlineVertex, instance: OutlineInstance, @location(15) ink_vertex: vec4<f32>, @builtin(view_index) mv_view: u32) -> OutlineVaryings {\n\tactive_view = mv_view;",
		),
		(
			"fn vs_outline_skinned(vertex: OutlineVertex, skin: Skin, instance: OutlineInstance, @location(15) ink_vertex: vec4<f32>) -> OutlineVaryings {",
			"fn vs_outline_skinned(vertex: OutlineVertex, skin: Skin, instance: OutlineInstance, @location(15) ink_vertex: vec4<f32>, @builtin(view_index) mv_view: u32) -> OutlineVaryings {\n\tactive_view = mv_view;",
		),
		(
			"fn vs_knockout_static(vertex: KnockoutVertex, instance: KnockoutInstance, @location(15) ink_vertex: vec4<f32>) -> KnockoutVaryings {",
			"fn vs_knockout_static(vertex: KnockoutVertex, instance: KnockoutInstance, @location(15) ink_vertex: vec4<f32>, @builtin(view_index) mv_view: u32) -> KnockoutVaryings {\n\tactive_view = mv_view;",
		),
		(
			"fn vs_knockout_skinned(vertex: KnockoutVertex, skin: Skin, instance: KnockoutInstance, @location(15) ink_vertex: vec4<f32>) -> KnockoutVaryings {",
			"fn vs_knockout_skinned(vertex: KnockoutVertex, skin: Skin, instance: KnockoutInstance, @location(15) ink_vertex: vec4<f32>, @builtin(view_index) mv_view: u32) -> KnockoutVaryings {\n\tactive_view = mv_view;",
		),
		(
			"fn vs_shadow(@builtin(vertex_index) index: u32, instance: ShadowInstance) -> ShadowVaryings {",
			"fn vs_shadow(@builtin(vertex_index) index: u32, instance: ShadowInstance, @builtin(view_index) mv_view: u32) -> ShadowVaryings {\n\tactive_view = mv_view;",
		),
		// Restore active_view in all 6 fragment entry points.
		(
			"fn fs_mesh(in: Varyings, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {",
			"fn fs_mesh(in: Varyings, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {\n\tactive_view = in.view_idx;",
		),
		(
			"fn fs_outline(in: OutlineVaryings) -> @location(0) vec4<f32> {",
			"fn fs_outline(in: OutlineVaryings) -> @location(0) vec4<f32> {\n\tactive_view = in.view_idx;",
		),
		(
			"fn fs_outline_solid(in: OutlineVaryings) -> @location(0) vec4<f32> {",
			"fn fs_outline_solid(in: OutlineVaryings) -> @location(0) vec4<f32> {\n\tactive_view = in.view_idx;",
		),
		(
			"fn fs_knockout(in: KnockoutVaryings) -> @location(0) vec4<f32> {",
			"fn fs_knockout(in: KnockoutVaryings) -> @location(0) vec4<f32> {\n\tactive_view = in.view_idx;",
		),
		(
			"fn fs_knockout_solid(in: KnockoutVaryings) -> @location(0) vec4<f32> {",
			"fn fs_knockout_solid(in: KnockoutVaryings) -> @location(0) vec4<f32> {\n\tactive_view = in.view_idx;",
		),
		(
			"fn fs_shadow(in: ShadowVaryings) -> @location(0) vec4<f32> {",
			"fn fs_shadow(in: ShadowVaryings) -> @location(0) vec4<f32> {\n\tactive_view = in.view_idx;",
		),
	] {
		debug_assert!(
			src.contains(needle),
			"multiview shader anchor missing: {needle}"
		);
		src = src.replacen(needle, replacement, 1);
	}
	src
}

/// What a device's renderers share.
pub(crate) struct Shared {
	pub globals_layout: wgpu::BindGroupLayout,
	pub material_layout: wgpu::BindGroupLayout,
	pub morph_layout: wgpu::BindGroupLayout,
	pub background_layout: wgpu::BindGroupLayout,
	mesh_shader: wgpu::ShaderModule,
	background_shader: wgpu::ShaderModule,
	mesh_layout: wgpu::PipelineLayout,
	shadow_layout: wgpu::PipelineLayout,
	background_pipeline_layout: wgpu::PipelineLayout,
	multiview: OnceLock<MultiviewShared>,
	forward_plus: OnceLock<ForwardPlusShared>,
	pub environment: wgpu::TextureView,
	pub irradiance: [[f32; 4]; 9],
	pub linear_sampler: wgpu::Sampler,
	pub white: wgpu::TextureView,
	pub flat_normal: wgpu::TextureView,
	pub no_occlusion: wgpu::TextureView,
	pub no_morphs: wgpu::BindGroup,
	pub no_morphs_view: wgpu::TextureView,
	pipelines: Mutex<HashMap<PipelineKey, Arc<Pipelines>>>,
	assets: Mutex<UploadedAssets>,
}

/// Cache key for compiled render pipelines: `(target_format, samples, stencil, multiview_mask, forward_plus)`.
type PipelineKey = (
	wgpu::TextureFormat,
	u32,
	bool,
	Option<std::num::NonZeroU32>,
	bool,
);

/// Uploaded copies by the address of the asset they copy, with a weak
/// reference that tells when no scene holds it any more.
type UploadedAssets = HashMap<usize, (Weak<Asset>, Arc<GpuAsset>)>;

fn texture_entry(
	binding: u32,
	visibility: wgpu::ShaderStages,
	sample_type: wgpu::TextureSampleType,
	view_dimension: wgpu::TextureViewDimension,
) -> wgpu::BindGroupLayoutEntry {
	wgpu::BindGroupLayoutEntry {
		binding,
		visibility,
		ty: wgpu::BindingType::Texture {
			sample_type,
			view_dimension,
			multisampled: false,
		},
		count: None,
	}
}

fn uniform_entry(
	binding: u32,
	visibility: wgpu::ShaderStages,
	dynamic: bool,
) -> wgpu::BindGroupLayoutEntry {
	wgpu::BindGroupLayoutEntry {
		binding,
		visibility,
		ty: wgpu::BindingType::Buffer {
			ty: wgpu::BufferBindingType::Uniform,
			has_dynamic_offset: dynamic,
			min_binding_size: None,
		},
		count: None,
	}
}

fn sampler_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
	wgpu::BindGroupLayoutEntry {
		binding,
		visibility: wgpu::ShaderStages::FRAGMENT,
		ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
		count: None,
	}
}

/// A 1×1 texture of one texel.
fn pixel(
	device: &wgpu::Device,
	queue: &wgpu::Queue,
	label: &str,
	format: wgpu::TextureFormat,
	bytes: &[u8],
) -> wgpu::TextureView {
	let texture = device.create_texture(&wgpu::TextureDescriptor {
		label: Some(label),
		size: wgpu::Extent3d {
			width: 1,
			height: 1,
			depth_or_array_layers: 1,
		},
		mip_level_count: 1,
		sample_count: 1,
		dimension: wgpu::TextureDimension::D2,
		format,
		usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
		view_formats: &[],
	});
	queue.write_texture(
		texture.as_image_copy(),
		bytes,
		wgpu::TexelCopyBufferLayout {
			offset: 0,
			bytes_per_row: Some(bytes.len() as u32),
			rows_per_image: None,
		},
		wgpu::Extent3d {
			width: 1,
			height: 1,
			depth_or_array_layers: 1,
		},
	);
	texture.create_view(&wgpu::TextureViewDescriptor::default())
}

fn bake_environment(device: &wgpu::Device, queue: &wgpu::Queue) -> wgpu::TextureView {
	let texture = device.create_texture(&wgpu::TextureDescriptor {
		label: Some("leptoskit_3d environment"),
		size: wgpu::Extent3d {
			width: environment::SIZE,
			height: environment::SIZE,
			depth_or_array_layers: 6,
		},
		mip_level_count: environment::MIPS,
		sample_count: 1,
		dimension: wgpu::TextureDimension::D2,
		format: wgpu::TextureFormat::Rgba16Float,
		usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
		view_formats: &[],
	});

	for (mip, texels) in environment::bake_cubemap().into_iter().enumerate() {
		let size = (environment::SIZE >> mip).max(1);
		let bytes: Vec<u8> = texels
			.iter()
			.flat_map(|texel| texel.map(|value| half::f16::from_f32(value).to_bits()))
			.flat_map(u16::to_le_bytes)
			.collect();
		queue.write_texture(
			wgpu::TexelCopyTextureInfo {
				texture: &texture,
				mip_level: mip as u32,
				origin: wgpu::Origin3d::ZERO,
				aspect: wgpu::TextureAspect::All,
			},
			&bytes,
			wgpu::TexelCopyBufferLayout {
				offset: 0,
				bytes_per_row: Some(size * 8),
				rows_per_image: Some(size),
			},
			wgpu::Extent3d {
				width: size,
				height: size,
				depth_or_array_layers: 6,
			},
		);
	}

	texture.create_view(&wgpu::TextureViewDescriptor {
		label: Some("leptoskit_3d environment"),
		dimension: Some(wgpu::TextureViewDimension::Cube),
		..wgpu::TextureViewDescriptor::default()
	})
}

impl Shared {
	#[allow(clippy::too_many_lines)]
	fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
		use wgpu::ShaderStages as S;
		use wgpu::TextureSampleType as T;
		use wgpu::TextureViewDimension as D;
		let unfiltered = T::Float { filterable: false };
		let filtered = T::Float { filterable: true };
		let globals_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
			label: Some("leptoskit_3d globals"),
			entries: &[
				uniform_entry(0, S::VERTEX | S::FRAGMENT, true),
				texture_entry(1, S::FRAGMENT, filtered, D::Cube),
				sampler_entry(2),
				texture_entry(3, S::VERTEX | S::FRAGMENT, unfiltered, D::D2),
				texture_entry(4, S::FRAGMENT, unfiltered, D::D2),
			],
		});
		let material_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
			label: Some("leptoskit_3d material"),
			entries: &[
				uniform_entry(0, S::FRAGMENT, false),
				texture_entry(1, S::FRAGMENT, filtered, D::D2),
				texture_entry(2, S::FRAGMENT, filtered, D::D2),
				texture_entry(3, S::FRAGMENT, filtered, D::D2),
				texture_entry(4, S::FRAGMENT, filtered, D::D2),
				texture_entry(5, S::FRAGMENT, filtered, D::D2),
				sampler_entry(6),
			],
		});
		let morph_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
			label: Some("leptoskit_3d morphs"),
			entries: &[texture_entry(0, S::VERTEX, T::Uint, D::D2)],
		});
		let background_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
			label: Some("leptoskit_3d background"),
			entries: &[
				uniform_entry(0, S::FRAGMENT, false),
				texture_entry(1, S::FRAGMENT, filtered, D::D2),
				texture_entry(2, S::FRAGMENT, filtered, D::D2),
				sampler_entry(3),
			],
		});
		let mesh_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
			label: Some("leptoskit_3d meshes"),
			bind_group_layouts: &[
				Some(&globals_layout),
				Some(&material_layout),
				Some(&morph_layout),
			],
			immediate_size: 0,
		});
		let shadow_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
			label: Some("leptoskit_3d shadows"),
			bind_group_layouts: &[Some(&globals_layout)],
			immediate_size: 0,
		});

		let background_pipeline_layout =
			device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
				label: Some("leptoskit_3d background"),
				bind_group_layouts: &[Some(&background_layout)],
				immediate_size: 0,
			});
		let mesh_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
			label: Some("leptoskit_3d meshes"),
			source: wgpu::ShaderSource::Wgsl(include_str!("shader.wgsl").into()),
		});
		let background_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
			label: Some("leptoskit_3d background"),
			source: wgpu::ShaderSource::Wgsl(include_str!("background.wgsl").into()),
		});
		let linear_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
			label: Some("leptoskit_3d linear"),
			mag_filter: wgpu::FilterMode::Linear,
			min_filter: wgpu::FilterMode::Linear,
			mipmap_filter: wgpu::MipmapFilterMode::Linear,
			..wgpu::SamplerDescriptor::default()
		});
		let no_morph_texture = pixel(
			device,
			queue,
			"leptoskit_3d no morphs",
			wgpu::TextureFormat::Rgba32Uint,
			&[0; 16],
		);
		let no_morphs = device.create_bind_group(&wgpu::BindGroupDescriptor {
			label: Some("leptoskit_3d no morphs"),
			layout: &morph_layout,
			entries: &[wgpu::BindGroupEntry {
				binding: 0,
				resource: wgpu::BindingResource::TextureView(&no_morph_texture),
			}],
		});
		Self {
			environment: bake_environment(device, queue),
			irradiance: environment::irradiance_sh(),
			white: pixel(
				device,
				queue,
				"leptoskit_3d white",
				wgpu::TextureFormat::Rgba8Unorm,
				&[255; 4],
			),
			flat_normal: pixel(
				device,
				queue,
				"leptoskit_3d flat normal",
				wgpu::TextureFormat::Rgba8Unorm,
				&[128, 128, 255, 255],
			),
			no_occlusion: pixel(
				device,
				queue,
				"leptoskit_3d no occlusion",
				wgpu::TextureFormat::R32Float,
				&0.0_f32.to_le_bytes(),
			),
			no_morphs,
			no_morphs_view: no_morph_texture,
			globals_layout,
			material_layout,
			morph_layout,
			background_layout,
			mesh_shader,
			background_shader,
			mesh_layout,
			shadow_layout,
			background_pipeline_layout,
			multiview: OnceLock::new(),
			forward_plus: OnceLock::new(),
			linear_sampler,
			pipelines: Mutex::new(HashMap::new()),
			assets: Mutex::new(HashMap::new()),
		}
	}

	/// Lazily creates the Modern Forward+ shader and 4-group pipeline layout.
	fn forward_plus(
		&self,
		device: &wgpu::Device,
		group3_layout: &wgpu::BindGroupLayout,
	) -> &ForwardPlusShared {
		self.forward_plus.get_or_init(|| {
			let mesh_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
				label: Some("leptoskit_3d forward+ meshes"),
				bind_group_layouts: &[
					Some(&self.globals_layout),
					Some(&self.material_layout),
					Some(&self.morph_layout),
					Some(group3_layout),
				],
				immediate_size: 0,
			});
			let mesh_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
				label: Some("leptoskit_3d forward+ meshes"),
				source: wgpu::ShaderSource::Wgsl(
					crate::lighting::forward_plus_shader_source().into(),
				),
			});
			ForwardPlusShared {
				mesh_layout,
				mesh_shader,
			}
		})
	}

	/// Lazily creates the hardware `MULTIVIEW` stereo shader and layouts.
	pub fn multiview(&self, device: &wgpu::Device) -> &MultiviewShared {
		self.multiview.get_or_init(|| {
			use wgpu::ShaderStages as S;
			use wgpu::TextureSampleType as T;
			use wgpu::TextureViewDimension as D;
			let unfiltered = T::Float { filterable: false };
			let filtered = T::Float { filterable: true };
			let globals_layout =
				device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
					label: Some("leptoskit_3d multiview globals"),
					entries: &[
						uniform_entry(0, S::VERTEX | S::FRAGMENT, false),
						texture_entry(1, S::FRAGMENT, filtered, D::Cube),
						sampler_entry(2),
						texture_entry(3, S::VERTEX | S::FRAGMENT, unfiltered, D::D2),
						texture_entry(4, S::FRAGMENT, unfiltered, D::D2),
					],
				});
			let mesh_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
				label: Some("leptoskit_3d multiview meshes"),
				bind_group_layouts: &[
					Some(&globals_layout),
					Some(&self.material_layout),
					Some(&self.morph_layout),
				],
				immediate_size: 0,
			});
			let shadow_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
				label: Some("leptoskit_3d multiview shadows"),
				bind_group_layouts: &[Some(&globals_layout)],
				immediate_size: 0,
			});
			let mesh_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
				label: Some("leptoskit_3d multiview meshes"),
				source: wgpu::ShaderSource::Wgsl(multiview_shader_source().into()),
			});
			MultiviewShared {
				globals_layout,
				mesh_layout,
				shadow_layout,
				mesh_shader,
			}
		})
	}

	/// The pipelines for `format` at `samples` (and `stencil` depth-stencil
	/// mode and optional `multiview_mask`), compiled on first use.
	pub fn pipelines(
		&self,
		device: &wgpu::Device,
		format: wgpu::TextureFormat,
		samples: u32,
		stencil: bool,
		multiview_mask: Option<std::num::NonZeroU32>,
	) -> Arc<Pipelines> {
		let mut pipelines = self
			.pipelines
			.lock()
			.unwrap_or_else(std::sync::PoisonError::into_inner);
		pipelines
			.entry((format, samples, stencil, multiview_mask, false))
			.or_insert_with(|| {
				Arc::new(self.compile(device, format, samples, stencil, multiview_mask, None))
			})
			.clone()
	}

	/// Forward+ pipelines (`@group(3)` CSM shadows + 3D Clustered Forward+ punctual lights).
	pub fn forward_plus_pipelines(
		&self,
		device: &wgpu::Device,
		group3_layout: &wgpu::BindGroupLayout,
		format: wgpu::TextureFormat,
		samples: u32,
		stencil: bool,
	) -> Arc<Pipelines> {
		let mut pipelines = self
			.pipelines
			.lock()
			.unwrap_or_else(std::sync::PoisonError::into_inner);
		pipelines
			.entry((format, samples, stencil, None, true))
			.or_insert_with(|| {
				Arc::new(self.compile(device, format, samples, stencil, None, Some(group3_layout)))
			})
			.clone()
	}

	/// The device's copy of `asset`, uploaded on first use and kept while
	/// any scene holds the asset.
	pub fn asset(
		&self,
		device: &wgpu::Device,
		queue: &wgpu::Queue,
		caps: &Capabilities,
		asset: &Arc<Asset>,
	) -> Arc<GpuAsset> {
		let key = Arc::as_ptr(asset) as usize;
		let mut assets = self
			.assets
			.lock()
			.unwrap_or_else(std::sync::PoisonError::into_inner);

		if let Some((weak, uploaded)) = assets.get(&key)
			&& weak.upgrade().is_some_and(|live| Arc::ptr_eq(&live, asset))
		{
			return uploaded.clone();
		}
		// Drop copies of assets no scene holds any more.
		assets.retain(|_, (weak, _)| weak.strong_count() > 0);
		let uploaded = Arc::new(GpuAsset::new(device, queue, caps, self, asset));
		assets.insert(key, (Arc::downgrade(asset), uploaded.clone()));
		uploaded
	}

	/// How many assets the device holds uploaded.
	pub fn asset_count(&self) -> usize {
		let assets = self
			.assets
			.lock()
			.unwrap_or_else(std::sync::PoisonError::into_inner);
		assets
			.values()
			.filter(|(weak, _)| weak.strong_count() > 0)
			.count()
	}

	/// Compiles every pipeline for one target format, sample count, and
	/// optional hardware stereo `multiview_mask` or Forward+ `@group(3)` layout.
	fn compile(
		&self,
		device: &wgpu::Device,
		format: wgpu::TextureFormat,
		samples: u32,
		stencil: bool,
		multiview_mask: Option<std::num::NonZeroU32>,
		forward_plus_group3: Option<&wgpu::BindGroupLayout>,
	) -> Pipelines {
		let multisample = wgpu::MultisampleState {
			count: samples,
			..wgpu::MultisampleState::default()
		};

		Pipelines {
			format,
			multisample,
			stencil,
			multiview_mask,
			outlines: OnceLock::new(),
			outlines_solid: OnceLock::new(),
			knockouts: OnceLock::new(),
			knockouts_solid: OnceLock::new(),
			meshes: Variant::all()
				.map(|variant| {
					(
						variant,
						self.mesh_pipeline(
							device,
							format,
							multisample,
							stencil,
							multiview_mask,
							forward_plus_group3,
							variant,
						),
					)
				})
				.collect(),
			shadow: self.shadow_pipeline(device, format, multisample, stencil, multiview_mask),
			background: self.background_pipeline(
				device,
				format,
				multisample,
				stencil,
				multiview_mask,
			),
		}
	}

	#[allow(clippy::too_many_arguments)]
	fn mesh_pipeline(
		&self,
		device: &wgpu::Device,
		format: wgpu::TextureFormat,
		multisample: wgpu::MultisampleState,
		stencil: bool,
		multiview_mask: Option<std::num::NonZeroU32>,
		forward_plus_group3: Option<&wgpu::BindGroupLayout>,
		variant: Variant,
	) -> wgpu::RenderPipeline {
		let vertex = wgpu::vertex_attr_array![
			0 => Float32x3,
			1 => Float32x3,
			2 => Float32x4,
			3 => Unorm8x4,
			15 => Snorm8x4,
		];
		let instance = wgpu::vertex_attr_array![
			4 => Float32x4, 5 => Float32x4, 6 => Float32x4, 7 => Float32x4,
			8 => Float32x4, 9 => Float32x4, 10 => Float32x4, 11 => Uint32x4,
			14 => Float32x4,
		];
		let skin = wgpu::vertex_attr_array![12 => Uint16x4, 13 => Unorm16x4];
		let mut buffers = vec![
			Some(buffer_layout::<crate::asset::Vertex>(
				wgpu::VertexStepMode::Vertex,
				&vertex,
			)),
			Some(buffer_layout::<crate::upload::InstanceRecord>(
				wgpu::VertexStepMode::Instance,
				&instance,
			)),
		];

		if variant.skinned {
			buffers.push(Some(buffer_layout::<crate::asset::SkinVertex>(
				wgpu::VertexStepMode::Vertex,
				&skin,
			)));
		}

		let targets = color_target(format, variant.blend);
		let (layout, shader) = if multiview_mask.is_some() {
			let mv = self.multiview(device);
			(&mv.mesh_layout, &mv.mesh_shader)
		} else if let Some(group3) = forward_plus_group3 {
			let fp = self.forward_plus(device, group3);
			(&fp.mesh_layout, &fp.mesh_shader)
		} else {
			(&self.mesh_layout, &self.mesh_shader)
		};

		device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
			label: Some("leptoskit_3d mesh"),
			layout: Some(layout),
			vertex: wgpu::VertexState {
				module: shader,
				entry_point: Some(if variant.skinned {
					"vs_skinned"
				} else {
					"vs_static"
				}),

				compilation_options: wgpu::PipelineCompilationOptions::default(),
				buffers: &buffers,
			},
			primitive: wgpu::PrimitiveState {
				topology: wgpu::PrimitiveTopology::TriangleList,
				front_face: if variant.mirrored {
					wgpu::FrontFace::Cw
				} else {
					wgpu::FrontFace::Ccw
				},

				cull_mode: (!variant.double_sided).then_some(wgpu::Face::Back),
				..wgpu::PrimitiveState::default()
			},
			// Blended draws test depth but do not write depth or stencil, so
			// what is behind them still blends in and stays outside the figure
			// stencil mask.
			depth_stencil: Some(depth_state(
				!variant.blend,
				wgpu::CompareFunction::LessEqual,
				stencil,
				!variant.blend,
			)),
			multisample,
			fragment: Some(wgpu::FragmentState {
				module: shader,
				entry_point: Some("fs_mesh"),
				compilation_options: wgpu::PipelineCompilationOptions::default(),
				targets: &targets,
			}),
			multiview_mask,
			cache: None,
		})
	}

	/// The outline pipelines for `pipelines`' format, indexed by
	/// `usize::from(skinned) + usize::from(mirrored) * 2`, compiled on first
	/// use. When `occluded` is `false`, the fragment entry has no `discard`
	/// so the GPU keeps Early-Z and Early-Stencil active.
	pub fn outline_pipelines<'p>(
		&self,
		device: &wgpu::Device,
		pipelines: &'p Pipelines,
		occluded: bool,
	) -> &'p [wgpu::RenderPipeline; 4] {
		let slot = if occluded {
			&pipelines.outlines
		} else {
			&pipelines.outlines_solid
		};

		slot.get_or_init(|| {
			[
				(false, wgpu::FrontFace::Ccw),
				(true, wgpu::FrontFace::Ccw),
				(false, wgpu::FrontFace::Cw),
				(true, wgpu::FrontFace::Cw),
			]
			.map(|(skinned, front_face)| {
				self.outline_pipeline(
					device,
					pipelines.format,
					pipelines.multisample,
					pipelines.stencil,
					pipelines.multiview_mask,
					skinned,
					front_face,
					occluded,
				)
			})
		})
	}

	/// The ink outline: the mesh's back faces, pushed out along the welded
	/// outline normals, opaque and depth-tested like the meshes.
	#[allow(clippy::too_many_arguments)]
	fn outline_pipeline(
		&self,
		device: &wgpu::Device,
		format: wgpu::TextureFormat,
		multisample: wgpu::MultisampleState,
		stencil: bool,
		multiview_mask: Option<std::num::NonZeroU32>,
		skinned: bool,
		front_face: wgpu::FrontFace,
		occluded: bool,
	) -> wgpu::RenderPipeline {
		let vertex = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3];
		let ink = wgpu::vertex_attr_array![15 => Snorm8x4];
		let skin = wgpu::vertex_attr_array![12 => Uint16x4, 13 => Unorm16x4];
		let mut buffers = vec![
			Some(buffer_layout::<crate::asset::Vertex>(
				wgpu::VertexStepMode::Vertex,
				&vertex,
			)),
			Some(buffer_layout::<crate::upload::InstanceRecord>(
				wgpu::VertexStepMode::Instance,
				&OUTLINE_INSTANCE,
			)),
			Some(buffer_layout::<crate::asset::InkVertex>(
				wgpu::VertexStepMode::Vertex,
				&ink,
			)),
		];

		if skinned {
			buffers.push(Some(buffer_layout::<crate::asset::SkinVertex>(
				wgpu::VertexStepMode::Vertex,
				&skin,
			)));
		}

		let targets = color_target(format, false);
		let (layout, shader) = if multiview_mask.is_some() {
			let mv = self.multiview(device);
			(&mv.mesh_layout, &mv.mesh_shader)
		} else {
			(&self.mesh_layout, &self.mesh_shader)
		};

		device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
			label: Some("leptoskit_3d outline"),
			layout: Some(layout),
			vertex: wgpu::VertexState {
				module: shader,
				entry_point: Some(if skinned {
					"vs_outline_skinned"
				} else {
					"vs_outline_static"
				}),

				compilation_options: wgpu::PipelineCompilationOptions::default(),
				buffers: &buffers,
			},
			primitive: wgpu::PrimitiveState {
				topology: wgpu::PrimitiveTopology::TriangleList,
				front_face,
				cull_mode: Some(wgpu::Face::Front),
				..wgpu::PrimitiveState::default()
			},
			// Strict Less with a small positive depth bias (`clamp: 0.0`, safe
			// on WebGL2) guarantees zero-weight vertices (where pushed == world)
			// never overwrite double-sided back faces already drawn by the mesh
			// pass, and avoids z-fighting across differing vertex contraction
			// on mobile GPUs.
			depth_stencil: Some(wgpu::DepthStencilState {
				bias: wgpu::DepthBiasState {
					constant: 2,
					slope_scale: 1.0,
					clamp: 0.0,
				},
				..depth_state(true, wgpu::CompareFunction::Less, stencil, true)
			}),
			multisample,
			fragment: Some(wgpu::FragmentState {
				module: shader,
				entry_point: Some(if occluded {
					"fs_outline"
				} else {
					"fs_outline_solid"
				}),

				compilation_options: wgpu::PipelineCompilationOptions::default(),
				targets: &targets,
			}),
			multiview_mask,
			cache: None,
		})
	}

	/// Paper knockout pipelines for `pipelines`: indexed as
	/// `cull_slot * 2 + usize::from(skinned)`, where `cull_slot` is `0` for
	/// closed unmirrored meshes (`Face::Front`), `1` for closed mirrored
	/// meshes (`Face::Back`), and `2` for open single-sided sheets (`None`).
	pub fn knockout_pipelines<'p>(
		&self,
		device: &wgpu::Device,
		pipelines: &'p Pipelines,
		discard: bool,
	) -> &'p [wgpu::RenderPipeline; 6] {
		let slot = if discard {
			&pipelines.knockouts
		} else {
			&pipelines.knockouts_solid
		};

		slot.get_or_init(|| {
			let culls = [Some(wgpu::Face::Front), Some(wgpu::Face::Back), None];
			std::array::from_fn(|index| {
				let cull_mode = culls[index / 2];
				let skinned = index % 2 == 1;
				self.knockout_pipeline(
					device,
					pipelines.format,
					pipelines.multisample,
					pipelines.multiview_mask,
					cull_mode,
					skinned,
					discard,
				)
			})
		})
	}

	/// Single-pass stencil paper knockout: expands each figure past its key
	/// ink line and draws only where the stencil differs from that figure's
	/// reference (`CompareFunction::NotEqual`), using `CompareFunction::Less`
	/// with a small positive depth bias (`clamp: 0.0`, WebGL2-safe).
	#[allow(clippy::too_many_arguments)]
	fn knockout_pipeline(
		&self,
		device: &wgpu::Device,
		format: wgpu::TextureFormat,
		multisample: wgpu::MultisampleState,
		multiview_mask: Option<std::num::NonZeroU32>,
		cull_mode: Option<wgpu::Face>,
		skinned: bool,
		discard: bool,
	) -> wgpu::RenderPipeline {
		let vertex =
			wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x4, 3 => Unorm8x4];
		let ink = wgpu::vertex_attr_array![15 => Snorm8x4];
		let skin = wgpu::vertex_attr_array![12 => Uint16x4, 13 => Unorm16x4];
		let mut buffers = vec![
			Some(buffer_layout::<crate::asset::Vertex>(
				wgpu::VertexStepMode::Vertex,
				&vertex,
			)),
			Some(buffer_layout::<crate::upload::InstanceRecord>(
				wgpu::VertexStepMode::Instance,
				&KNOCKOUT_INSTANCE,
			)),
			Some(buffer_layout::<crate::asset::InkVertex>(
				wgpu::VertexStepMode::Vertex,
				&ink,
			)),
		];

		if skinned {
			buffers.push(Some(buffer_layout::<crate::asset::SkinVertex>(
				wgpu::VertexStepMode::Vertex,
				&skin,
			)));
		}

		let targets = color_target(format, false);
		let (layout, shader) = if multiview_mask.is_some() {
			let mv = self.multiview(device);
			(&mv.mesh_layout, &mv.mesh_shader)
		} else {
			(&self.mesh_layout, &self.mesh_shader)
		};

		let depth = wgpu::DepthStencilState {
			format: crate::upload::DEPTH_STENCIL_FORMAT,
			depth_write_enabled: Some(false),
			depth_compare: Some(wgpu::CompareFunction::Less),
			stencil: stencil_knockout_state(),
			// `clamp: 0.0` avoids `DownlevelFlags::DEPTH_BIAS_CLAMP` (absent on
			// WebGL2).
			bias: wgpu::DepthBiasState {
				constant: 3,
				slope_scale: 1.0,
				clamp: 0.0,
			},
		};

		device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
			label: Some("leptoskit_3d knockout"),
			layout: Some(layout),
			vertex: wgpu::VertexState {
				module: shader,
				entry_point: Some(if skinned {
					"vs_knockout_skinned"
				} else {
					"vs_knockout_static"
				}),

				compilation_options: wgpu::PipelineCompilationOptions::default(),
				buffers: &buffers,
			},
			primitive: wgpu::PrimitiveState {
				topology: wgpu::PrimitiveTopology::TriangleList,
				front_face: wgpu::FrontFace::Ccw,
				cull_mode,
				..wgpu::PrimitiveState::default()
			},
			depth_stencil: Some(depth),
			multisample,
			fragment: Some(wgpu::FragmentState {
				module: shader,
				entry_point: Some(if discard {
					"fs_knockout"
				} else {
					"fs_knockout_solid"
				}),

				compilation_options: wgpu::PipelineCompilationOptions::default(),
				targets: &targets,
			}),
			multiview_mask,
			cache: None,
		})
	}

	/// The soft disc under each model: one instanced quad per shadow.
	fn shadow_pipeline(
		&self,
		device: &wgpu::Device,
		format: wgpu::TextureFormat,
		multisample: wgpu::MultisampleState,
		stencil: bool,
		multiview_mask: Option<std::num::NonZeroU32>,
	) -> wgpu::RenderPipeline {
		let attributes = wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4];
		let targets = color_target(format, true);
		let (layout, shader) = if multiview_mask.is_some() {
			let mv = self.multiview(device);
			(&mv.shadow_layout, &mv.mesh_shader)
		} else {
			(&self.shadow_layout, &self.mesh_shader)
		};

		device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
			label: Some("leptoskit_3d shadow"),
			layout: Some(layout),
			vertex: wgpu::VertexState {
				module: shader,
				entry_point: Some("vs_shadow"),
				compilation_options: wgpu::PipelineCompilationOptions::default(),
				buffers: &[Some(buffer_layout::<[[f32; 4]; 2]>(
					wgpu::VertexStepMode::Instance,
					&attributes,
				))],
			},
			primitive: wgpu::PrimitiveState {
				topology: wgpu::PrimitiveTopology::TriangleStrip,
				..wgpu::PrimitiveState::default()
			},
			depth_stencil: Some(depth_state(
				false,
				wgpu::CompareFunction::LessEqual,
				stencil,
				false,
			)),
			multisample,
			fragment: Some(wgpu::FragmentState {
				module: shader,
				entry_point: Some("fs_shadow"),
				compilation_options: wgpu::PipelineCompilationOptions::default(),
				targets: &targets,
			}),
			multiview_mask,
			cache: None,
		})
	}

	/// The full-screen background: a colour or the camera image, drawn
	/// behind everything.
	fn background_pipeline(
		&self,
		device: &wgpu::Device,
		format: wgpu::TextureFormat,
		multisample: wgpu::MultisampleState,
		stencil: bool,
		multiview_mask: Option<std::num::NonZeroU32>,
	) -> wgpu::RenderPipeline {
		let targets = color_target(format, false);

		device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
			label: Some("leptoskit_3d background"),
			layout: Some(&self.background_pipeline_layout),
			vertex: wgpu::VertexState {
				module: &self.background_shader,
				entry_point: Some("vs_background"),
				compilation_options: wgpu::PipelineCompilationOptions::default(),
				buffers: &[],
			},
			primitive: wgpu::PrimitiveState::default(),
			depth_stencil: Some(depth_state(
				false,
				wgpu::CompareFunction::Always,
				stencil,
				false,
			)),
			multisample,
			fragment: Some(wgpu::FragmentState {
				module: &self.background_shader,
				entry_point: Some("fs_background"),
				compilation_options: wgpu::PipelineCompilationOptions::default(),
				targets: &targets,
			}),
			multiview_mask,
			cache: None,
		})
	}
}

#[cfg(test)]
mod tests {
	/// Proves `DEPTH_STENCIL_FORMAT` (`Depth24PlusStencil8`) needs no optional
	/// wgpu features and guarantees 4× MSAA render-attachment support across
	/// WebGPU, GLES 3.0, WebGL2, Metal, Vulkan, and DX12.
	#[test]
	fn depth_stencil_format_supports_4x_msaa_without_optional_features() {
		let format = crate::upload::DEPTH_STENCIL_FORMAT;
		assert_eq!(format, wgpu::TextureFormat::Depth24PlusStencil8);
		assert_eq!(format.required_features(), wgpu::Features::empty());
		let guaranteed = format.guaranteed_format_features(wgpu::Features::empty());
		assert!(
			guaranteed
				.allowed_usages
				.contains(wgpu::TextureUsages::RENDER_ATTACHMENT)
		);
		assert!(
			guaranteed
				.flags
				.contains(wgpu::TextureFormatFeatureFlags::MULTISAMPLE_X4)
		);
		assert_ne!(
			wgpu::TextureFormat::Depth32FloatStencil8.required_features(),
			wgpu::Features::empty()
		);
	}
}

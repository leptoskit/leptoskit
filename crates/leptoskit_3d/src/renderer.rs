//! The forward renderer: culls, sorts, and draws a [`World`] into any wgpu
//! texture, for one view or several (stereo), over a clear colour or a
//! camera image.

mod kept;
mod meshes;

use std::collections::HashMap;
use std::sync::Arc;

use glam::Mat3;
use glam::Mat4;
use glam::Vec3;
use glam::Vec4;
use xxhash_rust::xxh3::xxh3_128;

use crate::asset::Aabb;
use crate::asset::AlphaMode;
use crate::asset::MaskShadow;
use crate::casters::Caster;
use crate::casters::CasterList;
use crate::casters::CasterRecord;
use crate::casters::CasterVolumes;
use crate::casters::FrameCasters;
use crate::casters::Mark;
use crate::compute_skin::DeformedFrame;
use crate::compute_skin::FrameSkinner;
use crate::contact_shadows::ContactShadows;
use crate::gpu::Coverage;
use crate::gpu::Error;
use crate::gpu::ForwardPlus;
use crate::gpu::Gpu;
use crate::gpu::MeshClass;
use crate::gpu::Pipelines;
use crate::gpu::Shared;
use crate::gpu::Variant;
use crate::graph::FrameProfile;
use crate::graph::GpuFrameTime;
use crate::graph::GpuTimestampProfiler;
use crate::graph::PassKind;
use crate::graph::PassTiming;
use crate::graph::RenderGraph;
use crate::graph::TransientTextureDesc;
use crate::graph::TransientTexturePool;
use crate::ibl::BakedEnvironment;
use crate::ibl::HdrImage;
use crate::ibl::IblBaker;
use crate::ibl::probe_to_sh_uniforms;
use crate::lighting::ModernLightingState;
use crate::lighting::ShadowPlan;
use crate::morph_sums::MorphSource;
use crate::morph_sums::MorphSums;
use crate::morph_sums::SlopesAt;
use crate::post::HdrPostProcessor;
use crate::probes::LightProbes;
use crate::probes::air::LitAir;
use crate::probes::gpu::ProbesUniform;
use crate::probes::gpu::SceneProbes;
use crate::protocol::Backdrop;
use crate::protocol::Blend;
use crate::protocol::EnvironmentProbe;
use crate::protocol::Ink;
use crate::protocol::NodeId;
use crate::protocol::Print;
use crate::protocol::PrintMode;
use crate::protocol::PrintOverride;
use crate::protocol::Shading;
use crate::protocol::ShadowConfig;
use crate::protocol::Style;
use crate::raycast;
use crate::sky::SceneSky;
use crate::sky::SkyLight;
use crate::sky::SkyUniform;
use crate::upload::*;
use crate::world::World;
use kept::Kept;
use meshes::has_style;

mod adapting;
use adapting::Adapting;
use adapting::Holds;
use adapting::Metered;
mod contact_shadows;
use contact_shadows::ContactShade;
mod depth_first;
use depth_first::DepthFirst;
pub(crate) mod moved;
use moved::Moved;
mod over_time;
use over_time::Drawn;
use over_time::OverTime;
mod plots;
use plots::Plots;
mod sampled_scene;
use sampled_scene::{SampledScene, scene_texture};
mod surroundings;
pub mod water;
pub use surroundings::Surroundings;

enum Output<'a> {
	View,
	Surface(&'a mut dyn ScenePass),
	Strip(surroundings::Selection<'a>),
}

impl Output<'_> {
	/// The same once more.
	fn again(&mut self) -> Output<'_> {
		match self {
			Self::View => Output::View,
			Self::Surface(surface) => Output::Surface(*surface),
			Self::Strip(selection) => Output::Strip(*selection),
		}
	}
}

#[cfg(not(target_arch = "wasm32"))]
impl<'a> Output<'a> {
	/// The camera's view, with `water` where there is any.
	fn with(water: &'a mut Option<&mut water::Water>) -> Self {
		match water {
			Some(water) => Self::Surface(*water),
			None => Self::View,
		}
	}
}

// A pass which needs sampleable colour and depth before post-processing.
// A second camera, if any, shares the frame's uploads and pipeline set.
trait ScenePass {
	/// Water level and receding wet line, in world metres.
	fn shore(&self) -> [f32; 2];

	/// Whether what it last recorded differs from what it recorded before.
	fn is_new(&self) -> bool;

	fn extra_view(
		&self,
		gpu: &Gpu,
		eye: ViewParams,
		hdr: bool,
	) -> Result<Option<ViewParams>, Error>;

	/// Makes what the next frame of `views` is drawn into, unless it's there. From
	/// then on [`Self::depth`] is that frame's.
	fn prepare(&mut self, gpu: &Gpu, views: &[ViewParams], format: wgpu::TextureFormat, hdr: bool);

	#[allow(clippy::too_many_arguments)]
	fn record(
		&mut self,
		gpu: &Gpu,
		encoder: &mut wgpu::CommandEncoder,
		frame: &FramePass<'_>,
		instances: &Growable,
		shadows: &Growable,
		morphs: &wgpu::BindGroup,
		output: &wgpu::TextureView,
		light: crate::Light,
		hdr: bool,
		profiler: Option<&mut GpuTimestampProfiler>,
	);
	/// The depth of the scene it drew last.
	fn depth(&self) -> Option<&wgpu::TextureView>;

	/// Takes the frame's picture once it's mixed with the ones before it.
	fn smoothed(&mut self, picture: &wgpu::TextureView);
}

/// The most views one target may have.
pub const MAX_VIEWS: usize = 4;
/// The bytes from one view's globals to the next: the largest alignment a
/// device may ask of a dynamic uniform offset. `StereoView` in
/// `shader/view_stereo.wgsl` is padded the same way.
pub(crate) const GLOBALS_STRIDE: u64 = (size_of::<GlobalsUniform>() as u64).next_multiple_of(256);
pub(crate) const NONE: u32 = u32::MAX;
/// The depth of what is infinitely far away: what a pass clears to, and where
/// the sky is drawn.
const FAR_DEPTH: f32 = 1.0;

/// One view of the scene: where it looks from, how it projects, and the
/// part of the target it fills.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewParams {
	/// World to view space, right-handed, looking along -z.
	pub view: Mat4,
	/// View to clip space, with depth from 0 to 1.
	pub projection: Mat4,
	/// `[x, y, width, height]` in the target's pixels, from its top-left.
	pub viewport: [f32; 4],
}

/// Where a target's views draw.
#[derive(Clone, Copy, Debug)]
pub enum TargetColor<'a> {
	/// One texture; each view draws into its own viewport of it, such as
	/// the halves of a side-by-side stereo image.
	View(&'a wgpu::TextureView),
	/// One texture (or array layer) per view, in the views' order, such as
	/// the layers of an `OpenXR` swapchain image.
	Layers(&'a [&'a wgpu::TextureView]),
	/// Single-pass hardware stereo `MULTIVIEW` into a 2-layer `D2Array` color
	/// texture view, with an optional 2-layer `D2Array` `Depth32Float` depth
	/// swapchain view (for `XR_KHR_composition_layer_depth` reprojection).
	/// Requires `wgpu::Features::MULTIVIEW` and exactly two views.
	Multiview {
		/// 2-layer `D2Array` color texture view.
		color: &'a wgpu::TextureView,
		/// Optional 2-layer `D2Array` `Depth32Float` swapchain texture view
		/// written directly with `StoreOp::Store` (when `sample_count == 1`
		/// and stencil is unused).
		depth: Option<&'a wgpu::TextureView>,
	},
}

/// A camera frame's pixels.
#[derive(Clone, Copy, Debug)]
pub enum CameraPlanes<'a> {
	/// Luma in one texture's red channel and chroma in another's red and
	/// green, full-range BT.601, as `ARKit` and `ARCore` deliver frames.
	YCbCr {
		/// The luma plane.
		y: &'a wgpu::TextureView,
		/// The chroma plane, usually half the luma's size.
		cbcr: &'a wgpu::TextureView,
	},
	/// One RGBA texture, read as linear light: use a view in an sRGB format
	/// for sRGB-encoded pixels.
	Rgba(&'a wgpu::TextureView),
}

/// A camera image drawn behind the scene.
#[derive(Clone, Copy, Debug)]
pub struct CameraImage<'a> {
	/// The image.
	pub planes: CameraPlanes<'a>,
	/// Maps a point of the viewport (`x` and `y` from 0 to 1, y down, as
	/// `[x, y, 1]`) to the image's texture coordinates: the display
	/// transform an AR session reports for the view's orientation and
	/// aspect.
	pub transform: Mat3,
}

/// What a target draws behind the scene.
// A camera image is larger than a colour, but a target is borrowed for one
// frame, never stored, so boxing it would only add an allocation.
#[allow(variant_size_differences)]
#[derive(Clone, Copy, Debug, Default)]
pub enum Background<'a> {
	/// What the scene's ops chose. A scene that asks for the camera draws
	/// transparent where the host passes no camera image.
	#[default]
	Scene,
	/// A clear colour, linear RGBA with straight alpha.
	Color([f32; 4]),
	/// A camera image.
	Camera(CameraImage<'a>),
}

/// Real-world depth that hides the parts of the scene behind it, for
/// augmented reality.
#[derive(Clone, Copy, Debug)]
pub struct Occlusion<'a> {
	/// Distance from the camera per texel, in a single-channel float
	/// texture (`R32Float` or `R16Float`). Zero means unknown.
	pub depth: &'a wgpu::TextureView,
	/// Maps a point of the viewport (`[x, y, 1]`, y down, from 0 to 1) to
	/// the depth texture's coordinates.
	pub transform: Mat3,
	/// Metres per unit of the texture's values; 1 for metres, 0.001 for
	/// millimetres.
	pub scale: f32,
	/// How far behind the real surface the scene may be before it hides,
	/// in metres.
	pub tolerance: f32,
}

/// A texture to draw into, with the views to draw and what goes behind
/// them.
#[derive(Clone, Copy, Debug)]
pub struct RenderTarget<'a> {
	/// The texture views, single-sampled, in [`RenderTarget::format`].
	pub color: TargetColor<'a>,
	/// Their format.
	pub format: wgpu::TextureFormat,
	/// Their size in pixels.
	pub size: [u32; 2],
	/// The views; empty draws one view from the scene's camera over the
	/// whole target.
	pub views: &'a [ViewParams],
	/// What draws behind the scene.
	pub background: Background<'a>,
	/// Real-world depth, for occlusion.
	pub occlusion: Option<Occlusion<'a>>,
}

impl<'a> RenderTarget<'a> {
	/// The whole of `view`, `width` by `height` pixels in `format`, from the
	/// scene's camera, over the scene's background.
	pub fn new(
		view: &'a wgpu::TextureView,
		format: wgpu::TextureFormat,
		width: u32,
		height: u32,
	) -> Self {
		Self {
			color: TargetColor::View(view),
			format,
			size: [width, height],
			views: &[],
			background: Background::Scene,
			occlusion: None,
		}
	}
}

/// What one frame drew.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FrameStats {
	/// Draw calls, per view.
	pub draws: u32,
	/// Mesh instances drawn, per view.
	pub instances: u32,
	/// Triangles drawn, per view.
	pub triangles: u64,
	/// Mesh instances skipped because no view could see them.
	pub culled: u32,
	/// Mesh instances in view that this frame left out, or drew more simply,
	/// because a pipeline for them is still being compiled, and models that are
	/// still loading. A model counts wherever it is: nobody knows how large it is
	/// until it is there. At 0 the picture has all that it should.
	pub waiting: u32,
	/// Soft shadows drawn.
	pub shadows: u32,
	/// Ink outline draw calls, per view.
	pub outlines: u32,
	/// Draw calls in all of the shadow maps together, whether or not this frame had to
	/// draw them again: see [`shadow_maps`](Self::shadow_maps).
	pub shadow_draws: u32,
	/// Triangles drawn in all of the shadow maps together.
	pub shadow_triangles: u64,
	/// Shadow maps that this frame drew. The others still held what they should, so
	/// it is none while the camera, the light, and all that casts stand still.
	pub shadow_maps: u32,
	/// Textures of the models in the scene that this GPU cannot read, such
	/// as `BCn` blocks on a phone. Their materials draw without them, and the
	/// log names them.
	pub unreadable_textures: u32,
}

/// What uploaded models held at the last frame, across renderers sharing a GPU.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TextureStats {
	/// Image bytes still held in ordinary memory by models uploaded on
	/// this GPU. Counts a shared picture once, including ground layers.
	pub image_bytes: u64,
	/// Material texture bytes held on this GPU, including mips and normal
	/// spread. Excludes driver padding, render targets and geometry.
	pub texture_bytes: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct GlobalsUniform {
	view_projection: [[f32; 4]; 4],
	view: [[f32; 4]; 4],
	camera: [f32; 4],
	light_direction: [f32; 4],
	light_color: [f32; 4],
	sh: [[f32; 4]; 9],
	params: [f32; 4],
	viewport: [f32; 4],
	occlusion_x: [f32; 4],
	occlusion_y: [f32; 4],
	occlusion_params: [f32; 2],
	shore: [f32; 2],
	style: StyleUniform,
	sky: SkyUniform,
	/// Half the sun's width, what physical light is multiplied by, the haze's
	/// density, and how much of the sky's light reaches it close by.
	air: [f32; 4],
	/// A pixel's direction in the world, as a matrix from `[x, y, 1]`.
	sky_rays: [[f32; 4]; 3],
	/// How far patterns move on in this frame.
	pattern: f32,
	/// The haze that the clear air close by would have.
	clear_air: f32,
	/// Where a pixel finds the light of its haze, if the probes light it: the layer
	/// for a haze of one, and the place across and down.
	lit_air_layer: f32,
	_padding: f32,
	lit_air: [f32; 4],
	probes: ProbesUniform,
}

/// A view's style, as the shader's `style`, `shade`, `ink`, `ink_noise`,
/// `print_bands`, and `print_paper` read it.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
struct StyleUniform {
	/// x: 0 PBR, 1 Toon, 2 Print.
	/// Toon: `[1, bands, softness, specular]`.
	/// Print: `[2, side_heavy, side_drop, side_from]`.
	style: [f32; 4],
	/// Toon: `[shade.rgb, hatch]`.
	/// Print: `[side_to, hatch_gain, hatch_max, cross_duty]`.
	shade: [f32; 4],
	/// PBR/Toon: `[line_px, facing, shade_weight, wobble]`.
	/// Print: `[line_px, fade_lo_px, fade_hi_px, wobble]`.
	ink: [f32; 4],
	/// Where the wobble's noise is read, and the world size of one of the
	/// view's pixels at a clip w of 1.
	ink_noise: [f32; 4],
	/// Print: `[t_lit, t_deep, t_cross, rim]`. Zero in PBR and Toon.
	print_bands: [f32; 4],
	/// Print: `[paper.rgb, knockout_px]`. Zero in PBR and Toon.
	print_paper: [f32; 4],
}

/// The smallest radius, in pixels, a part may have on screen and still be
/// outlined: below it a line would swallow the part.
const MIN_OUTLINED_RADIUS: f32 = 4.0;

/// The step the boil is on at `time`: how many times the wobble has been
/// drawn afresh at `rate` a second.
fn boil_step(time: f64, rate: f32) -> u64 {
	if rate > 0.0 && time > 0.0 {
		(time * f64::from(rate)).floor() as u64
	} else {
		0
	}
}

/// Where the wobble's noise is read for `seed` at boil `step`: three
/// offsets from 0 to 256, the same for the same seed and step.
fn noise_offset(seed: u32, step: u64) -> [f32; 3] {
	// SplitMix64.
	let mut state = (u64::from(seed) << 32) ^ step;
	let mut next = || {
		state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
		let mut z = state;
		z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
		z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
		z ^ (z >> 31)
	};
	[0; 3].map(|_| (next() >> 40) as f32 / (1_u64 << 24) as f32 * 256.0)
}

/// The world size of one of `view`'s pixels at a clip w of 1, from its
/// projection's vertical scale.
fn pixel_size(view: &ViewParams) -> f32 {
	let scale = view.projection.y_axis.y.abs() * view.viewport[3];

	if scale > 0.0 && scale.is_finite() {
		2.0 / scale
	} else {
		0.0
	}
}

/// World-space unit vector pointing towards the directional light for `view`.
///
/// When [`Light::camera_space`] is `true`, [`Light::direction`] is in camera
/// space (`+x` right, `+y` up, `-z` forward) and is rotated into world space
/// by the view's inverse.
fn light_toward(light: &crate::protocol::Light, view_inverse: &Mat4) -> Vec3 {
	let toward = -Vec3::from(light.direction).normalize_or(Vec3::NEG_Y);

	if light.camera_space {
		(Mat3::from_mat4(*view_inverse) * toward).normalize_or(Vec3::Y)
	} else {
		toward
	}
}

/// The world-space direction through a point `[x, y]` of `view`, each from -1
/// to 1 and y up, as the columns of a matrix that `[x, y, 1]` goes through. Not
/// unit length.
fn sky_rays(view: &ViewParams, view_inverse: &Mat4) -> [[f32; 4]; 3] {
	let projection = &view.projection;
	let (across, up) = (projection.x_axis.x, projection.y_axis.y);

	// A parallel projection looks the same way everywhere.
	let rays = if projection.z_axis.w == 0.0 {
		[Vec3::ZERO, Vec3::ZERO, Vec3::NEG_Z]
	} else {
		[
			Vec3::X / across,
			Vec3::Y / up,
			Vec3::new(projection.z_axis.x / across, projection.z_axis.y / up, -1.0),
		]
	};
	let turn = Mat3::from_mat4(*view_inverse);
	rays.map(|ray| (turn * ray).extend(0.0).to_array())
}

/// The outline's width in `view`'s pixels.
fn line_pixels(ink: &Ink, view: &ViewParams) -> f32 {
	ink.width / 1000.0 * view.viewport[3]
}

/// What a view's globals say of the scene's style at `time`. The default
/// style packs to zeroes but for the shade, which only toon shading reads.
fn style_uniform(style: &Style, time: f64, view: &ViewParams) -> StyleUniform {
	if let Shading::Print(print) = style.shading {
		let (line_px, wobble, noise) = match &style.ink {
			None => (0.0, 0.0, [0.0; 3]),
			Some(ink) => (
				line_pixels(ink, view),
				ink.wobble,
				noise_offset(ink.seed, boil_step(time, ink.boil)),
			),
		};

		let knockout_px = print.knockout_width / 1000.0 * view.viewport[3];

		return StyleUniform {
			style: [2.0, print.side_heavy, print.side_drop, print.side_from],
			shade: [
				print.side_to,
				print.hatch_gain,
				print.hatch_max,
				print.cross_duty,
			],
			ink: [line_px, print.fade_px[0], print.fade_px[1], wobble],
			ink_noise: [noise[0], noise[1], noise[2], pixel_size(view)],
			print_bands: [print.t_lit, print.t_deep, print.t_cross, print.rim],
			print_paper: [print.paper[0], print.paper[1], print.paper[2], knockout_px],
		};
	}

	let (shading, shade) = match style.shading {
		Shading::Pbr => ([0.0; 4], [1.0, 1.0, 1.0, 0.0]),
		Shading::Toon(toon) => (
			[1.0, f32::from(toon.bands), toon.softness, toon.specular],
			[toon.shade[0], toon.shade[1], toon.shade[2], toon.hatch],
		),
		Shading::Print(_) => unreachable!(),
	};

	let (ink, ink_noise) = match &style.ink {
		None => ([0.0; 4], [0.0; 4]),
		Some(ink) => {
			let [x, y, z] = noise_offset(ink.seed, boil_step(time, ink.boil));
			(
				[
					line_pixels(ink, view),
					ink.facing,
					ink.shade_weight,
					ink.wobble,
				],
				[x, y, z, pixel_size(view)],
			)
		}
	};

	StyleUniform {
		style: shading,
		shade,
		ink,
		ink_noise,
		print_bands: [0.0; 4],
		print_paper: [0.0; 4],
	}
}

/// A part's line in relief-print mode: always carries ink RGB for hatching,
/// and multiplies a print override's `ink_weight` with any `SetInk` weight.
fn part_ink_print(
	part: &crate::world::Overrides,
	material: &crate::asset::Material,
	resolved: &PrintOverride,
	blended: bool,
	ink: Option<&Ink>,
) -> [f32; 4] {
	let [red, green, blue] = part
		.ink
		.color
		.unwrap_or_else(|| ink.map_or(Ink::default().color, |ink| ink.color));
	let weight = if ink.is_none() {
		0.0
	} else if let Some(print_weight) = resolved.ink_weight {
		print_weight * part.ink.weight.unwrap_or(1.0)
	} else {
		let default = if material.unlit || blended { 0.0 } else { 1.0 };
		part.ink.weight.unwrap_or(default)
	};

	[red, green, blue, weight]
}

/// Whether what is behind a part shows through it.
fn is_blended(material: &crate::asset::Material, overrides: &crate::world::Overrides) -> bool {
	material.alpha == AlphaMode::Blend
		|| overrides.color[3] * overrides.opacity < 1.0
		|| overrides.blend == Blend::Additive
}

/// A part's line as its instance record carries it: its colour, and its
/// weight, 0 for none. Unlit, blended, and additive parts have none unless
/// the guest set one, and a scene without ink has none at all.
fn part_ink(
	part: &crate::world::Overrides,
	material: &crate::asset::Material,
	blended: bool,
	ink: Option<&Ink>,
) -> [f32; 4] {
	let Some(ink) = ink else {
		return [0.0; 4];
	};
	let default = if material.unlit || blended { 0.0 } else { 1.0 };
	let [red, green, blue] = part.ink.color.unwrap_or(ink.color);
	[red, green, blue, part.ink.weight.unwrap_or(default)]
}

/// Whether a part `radius` pixels across on screen is worth a line `line`
/// pixels wide: big enough that the line would not swallow it.
fn outline_worthy(radius: f32, line: f32) -> bool {
	radius >= (2.0 * line).max(MIN_OUTLINED_RADIUS)
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct BackgroundUniform {
	transform_x: [f32; 4],
	transform_y: [f32; 4],
	mode: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct ShadowRecord {
	center: [f32; 4],
	radii: [f32; 4],
}

/// The six planes of a view's frustum, each `ax + by + cz + d >= 0` inside.
#[derive(Clone, Copy, Default)]
struct Frustum([Vec4; 6]);

impl Frustum {
	fn new(view_projection: &Mat4) -> Self {
		let rows = [
			view_projection.row(0),
			view_projection.row(1),
			view_projection.row(2),
			view_projection.row(3),
		];
		Self([
			rows[3] + rows[0],
			rows[3] - rows[0],
			rows[3] + rows[1],
			rows[3] - rows[1],
			rows[2],
			rows[3] - rows[2],
		])
	}

	fn sees(&self, bounds: &Aabb) -> bool {
		self.0.iter().all(|plane| {
			let normal = plane.truncate();
			let corner = Vec3::select(normal.cmpge(Vec3::ZERO), bounds.max, bounds.min);
			normal.dot(corner) + plane.w >= 0.0
		})
	}
}

/// A row of the 3×3 as `[a, b, c, 0]`, for the shader's `dot(row.xyz, p)`.
fn row(matrix: &Mat3, index: usize) -> [f32; 4] {
	let row = matrix.row(index);
	[row.x, row.y, row.z, 0.0]
}

fn linear_to_srgb(value: f32) -> f32 {
	if value <= 0.003_130_8 {
		value * 12.92
	} else {
		1.055 * value.powf(1.0 / 2.4) - 0.055
	}
}

/// A mesh primitive ready to draw, before it is merged with others like it.
/// Per-draw settings for the relief-print paper knockout hull.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct KnockoutDraw {
	/// Whether the primitive has open boundary edges (double-sided knockout).
	open_edges: bool,
	/// Whether its material uses `AlphaMode::Mask`.
	masked: bool,
}

struct Item {
	view_mask: u8,
	variant: Variant,
	asset: usize,
	material: usize,
	first_index: u32,
	index_count: u32,
	vertex_count: u32,
	vertex_offset: u64,
	ink_offset: u64,
	skin_offset: Option<u64>,
	/// Whether it draws an ink outline.
	outlined: bool,
	/// Relief-print paper knockout settings when this item draws one.
	knockout: Option<KnockoutDraw>,
	/// Its figure among [`FrameScratch::figures`], or [`NONE`] without a
	/// knockout style.
	figure: u32,
	/// Its figure's stencil reference (`1..=255`) when that figure draws a
	/// knockout this frame, `0` otherwise.
	stencil_ref: u8,
	morphs: MorphSource,
	/// Whether it can share an instanced draw with identical items.
	batchable: bool,
	depth: f32,
	record: InstanceRecord,
}

impl Item {
	/// A draw of it alone, whose record is the one at `index`.
	fn draw(&self, index: u32) -> Draw {
		Draw {
			view_mask: self.view_mask,
			variant: self.variant,
			asset: self.asset,
			material: self.material,
			first_index: self.first_index,
			index_count: self.index_count,
			vertex_count: self.vertex_count,
			vertex_offset: self.vertex_offset,
			ink_offset: self.ink_offset,
			outlined: self.outlined,
			knockout: self.knockout,
			stencil_ref: self.stencil_ref,
			skin_offset: self.skin_offset,
			morphs: self.morphs,
			instances: index..index + 1,
		}
	}
}

pub(crate) struct Draw {
	pub(crate) view_mask: u8,
	pub(crate) variant: Variant,
	pub(crate) asset: usize,
	pub(crate) material: usize,
	pub(crate) first_index: u32,
	pub(crate) index_count: u32,
	pub(crate) vertex_count: u32,
	pub(crate) vertex_offset: u64,
	pub(crate) ink_offset: u64,
	pub(crate) skin_offset: Option<u64>,
	/// Whether any of its instances draws an ink outline; the others have
	/// no weight, so the outline shader drops them.
	outlined: bool,
	/// Relief-print paper knockout settings when any instance draws one.
	knockout: Option<KnockoutDraw>,
	stencil_ref: u8,
	pub(crate) morphs: MorphSource,
	pub(crate) instances: std::ops::Range<u32>,
}

impl Draw {
	/// Whether its material cuts parts of it out. Ground's never does.
	fn is_masked(&self, assets: &[Arc<GpuAsset>]) -> bool {
		!self.variant.blend
			&& !self.variant.class.is_ground()
			&& assets[self.asset].materials[self.material].masked
	}
}

/// Shared resources and toggles passed into each render pass of one frame.
struct FramePass<'a> {
	views: &'a [ViewParams],
	pipelines: &'a Pipelines,
	/// Non-contact pipelines for secondary passes (such as planar water
	/// reflections) that do not use main-view screen-space contact shadows.
	reflection_pipelines: Option<&'a Pipelines>,
	outlines: Option<&'a [wgpu::RenderPipeline; 4]>,
	knockout_solid: Option<&'a [wgpu::RenderPipeline; 6]>,
	knockout_discard: Option<&'a [wgpu::RenderPipeline; 6]>,
	globals: &'a wgpu::BindGroup,
	forward_plus: Option<&'a wgpu::BindGroup>,
	sun_layout: Option<&'a wgpu::BindGroupLayout>,
	background: Option<&'a wgpu::BindGroup>,
	/// What draws the sky, and the clouds it reads.
	sky: Option<(&'a wgpu::RenderPipeline, &'a wgpu::BindGroup)>,
	/// Reflections see clouds even if the backdrop hides the sky.
	clouds: Option<&'a wgpu::TextureView>,
	assets: &'a [Arc<GpuAsset>],
	draws: &'a [Draw],
	deformed: Option<&'a DeformedFrame<'a>>,
	clear: wgpu::Color,
	shadow_count: u32,
	use_stencil: bool,
	occluded: bool,
	/// Whether the picture is mixed with the ones before it.
	smooths: bool,
	/// What draws the depth of each view before the view itself, if anything does.
	depth_first: Option<&'a DepthFirst>,
	/// Active surface marks (decals) for this frame, or `None` when empty.
	marks: Option<crate::marks::PreparedMarks<'a>>,
}

/// How large things look in one view: its view matrix, its focal length in
/// pixels, and its outline's width in pixels.
#[derive(Clone, Copy, Debug, Default)]
struct ViewScale {
	view: Mat4,
	focal: f32,
	line: f32,
}

/// What every view can see, the first view's eye for sorting, and the scene's
/// ink with how large things look in each view.
struct Sight<'a> {
	frustums: [Frustum; MAX_VIEWS],
	eye: Mat4,
	ink: Option<Ink>,
	print: Option<Print>,
	scales: [ViewScale; MAX_VIEWS],
	views: usize,
	/// Minimum projected diameter (in reflection pixels) for view 1 when it is a
	/// blurred planar water reflection (`0.0` disables sub-pixel reflection culling).
	reflection_min_px: f32,
	/// What can cast into each shadow map; no maps when shadows are off.
	casts: &'a CasterVolumes,
}

impl Sight<'_> {
	/// Whether `bounds` projects large enough in the planar water reflection
	/// viewport (view 1) to contribute a visible sample after wave blurring.
	fn reflection_keeps(&self, bounds: &Aabb) -> bool {
		if self.reflection_min_px <= 0.0 || self.views < 2 || bounds.is_empty() {
			return true;
		}

		let radius = (bounds.max - bounds.min).length() * 0.5;
		let scale = &self.scales[1];
		let depth = -(scale.view * bounds.center().extend(1.0)).z;

		if depth <= radius {
			return true;
		}

		2.0 * radius * scale.focal >= self.reflection_min_px * depth
	}

	/// The mirror and main view can see different geometry. Batched
	/// instances take the union of their views, and so does a part whose bounds
	/// can't be trusted.
	fn visibility(&self, bounds: &Aabb, unbounded: bool) -> u8 {
		if unbounded {
			return u8::MAX;
		}

		if self.views == 1 {
			return u8::from(self.frustums[0].sees(bounds));
		}
		let mut mask = self.frustums[..self.views]
			.iter()
			.enumerate()
			.fold(0u8, |mask, (index, frustum)| {
				mask | (u8::from(frustum.sees(bounds)) << index)
			});

		if mask & 0b10 != 0 && !self.reflection_keeps(bounds) {
			mask &= !0b10;
		}

		mask
	}

	/// The shadow maps that something at `bounds` may shade, one bit each, or all
	/// of them where its bounds can't be trusted.
	fn shadow_maps(&self, bounds: &Aabb, unbounded: bool) -> u32 {
		if unbounded {
			self.casts.all()
		} else {
			self.casts.holding(bounds) & self.casts.large_enough(bounds)
		}
	}

	/// How far in front of the first view the middle of `bounds` is.
	fn depth(&self, bounds: &Aabb) -> f32 {
		-(self.eye * bounds.center().extend(1.0)).z
	}

	fn sees(&self, bounds: &Aabb) -> bool {
		self.frustums[..self.views]
			.iter()
			.any(|frustum| frustum.sees(bounds))
	}

	/// Whether some view sees `bounds` large enough for a line of `weight`.
	fn worth_outlining(&self, bounds: &Aabb, weight: f32) -> bool {
		if bounds.is_empty() {
			return false;
		}

		let radius = (bounds.max - bounds.min).length() * 0.5;
		let center = bounds.center().extend(1.0);

		self.scales[..self.views].iter().any(|scale| {
			let depth = -(scale.view * center).z;
			// A part wholly behind the view is never worth outlining for it;
			// a view inside the bounds sees the part fill it.
			if depth < -radius {
				false
			} else if depth <= radius {
				true
			} else {
				outline_worthy(radius * scale.focal / depth, scale.line * weight)
			}
		})
	}

	/// Whether some view sees `bounds` at least half a pixel across:
	/// relief-print mode keeps outlining fine parts and only drops
	/// sub-pixel specks (and anything strictly behind a view).
	fn visible_for_print_outline(&self, bounds: &Aabb) -> bool {
		if bounds.is_empty() {
			return false;
		}

		let radius = (bounds.max - bounds.min).length() * 0.5;
		let center = bounds.center().extend(1.0);

		self.scales[..self.views].iter().any(|scale| {
			let depth = -(scale.view * center).z;
			(depth >= -radius && depth <= radius)
				|| (depth > radius && radius * scale.focal / depth >= 0.5)
		})
	}
}

/// A mesh node of a model borrowed directly from [`World`] (zero per-frame
/// allocations or clones).
struct Part<'a> {
	id: NodeId,
	asset: &'a crate::asset::Asset,
	instance: &'a crate::world::Instance,
	pose: &'a crate::animation::Pose,
	index: usize,
	slot: usize,
	/// What [`Plots::of`] says of the model.
	plot: u32,
	joints: u32,
	/// The same for the last frame, while frames are mixed over time.
	last_joints: u32,
	skinned_bounds: Option<Aabb>,
	skin_mirrored: Option<bool>,
	figure: u32,
	time: f64,
}

/// A figure met this frame: whether any of its opaque parts in view draws a
/// paper knockout, and the stencil reference it takes if one does.
#[derive(Clone, Copy, Debug, Default)]
struct Figure {
	knockout: bool,
	stencil_ref: u8,
}

/// The figure `id` prints as part of: the highest model instance reached by
/// following [`Op::Attach`](crate::protocol::Op::Attach) links up from `id`,
/// or `id` itself. A weapon attached to a hand shares its wielder's stencil
/// reference, with no paper seam between them, while a model spawned under
/// another (a figure on a stage) is a figure of its own.
fn figure_root(world: &World, id: NodeId) -> NodeId {
	let mut figure = id;
	let mut cursor = id;

	// At most one step per node, so no shape of the tree can hang a frame.
	for _ in 0..world.nodes.len() {
		let Some(parent) = world
			.nodes
			.get(&cursor)
			.filter(|node| node.attached)
			.and_then(|node| node.parent)
		else {
			break;
		};

		if world
			.nodes
			.get(&parent)
			.is_some_and(|node| node.instance.is_some())
		{
			figure = parent;
		}

		cursor = parent;
	}

	figure
}

/// A primitive's instance attributes: its matrix, its part's overrides,
/// and where its joints and morph weights start (`[joints, morph]`). One without
/// joints has its model's plot in their place.
fn instance_record(
	part: &crate::world::Overrides,
	material: &crate::asset::Material,
	model: Mat4,
	[joints, morph]: [u32; 2],
	ink: [f32; 4],
	units: f32,
) -> InstanceRecord {
	let emissive = match (part.emissive, part.emissive_strength) {
		(None, None) => [0.0, 0.0, 0.0, -1.0],
		(color, strength) => {
			let color = color.unwrap_or(material.emissive);
			let strength = strength.unwrap_or(material.emissive_strength);
			[color[0], color[1], color[2], strength]
		}
	};

	let rim = part.rim;

	InstanceRecord {
		model: model.to_cols_array_2d(),
		tint: [
			part.color[0],
			part.color[1],
			part.color[2],
			part.color[3] * part.opacity,
		],
		emissive,
		rim: [rim.color[0], rim.color[1], rim.color[2], rim.strength],
		params: [
			joints,
			morph,
			rim.power.to_bits(),
			part_word(part.blend == Blend::Additive, part.wetness, units),
		],
		ink,
	}
}

/// A primitive's instance attributes in relief-print mode.
#[allow(clippy::too_many_arguments)]
fn print_instance_record(
	part: &crate::world::Overrides,
	material: &crate::asset::Material,
	resolved: &PrintOverride,
	model: Mat4,
	[joints, morph]: [u32; 2],
	ink: [f32; 4],
	extra_texel: u32,
	knockout: bool,
	units: f32,
) -> InstanceRecord {
	let base = [
		material.base_color[0] * part.color[0],
		material.base_color[1] * part.color[1],
		material.base_color[2] * part.color[2],
	];
	let lit = resolved.lit.unwrap_or(base);
	let shade = resolved.shade.unwrap_or(lit.map(|channel| channel * 0.65));
	let deep = resolved.deep.unwrap_or(lit.map(|channel| channel * 0.35));
	let specular = resolved.specular.unwrap_or(0.0);
	let hatch_min = resolved.hatch_min.unwrap_or(0.0);
	// Unlit parts (glows, eyes, screens) take no light anywhere else, so
	// they print flat unless a target asks for bands.
	let mode = resolved.mode.unwrap_or(if material.unlit {
		PrintMode::Flat
	} else {
		PrintMode::Banded
	});

	let flags = u32::from(mode == PrintMode::Flat)
		| (u32::from(resolved.cross_hatch.unwrap_or(false)) << 1)
		| (u32::from(resolved.rim.unwrap_or(false)) << 2)
		| (u32::from(knockout) << 3);
	let print_meta = (flags << 24) | (extra_texel & 0x00ff_ffff);

	InstanceRecord {
		model: model.to_cols_array_2d(),
		tint: [lit[0], lit[1], lit[2], part.color[3] * part.opacity],
		emissive: [shade[0], shade[1], shade[2], specular],
		rim: [deep[0], deep[1], deep[2], hatch_min],
		params: [
			joints,
			morph,
			print_meta,
			part_word(part.blend == Blend::Additive, part.wetness, units),
		],
		ink,
	}
}

/// An instance's `params.w`: bit 0 set when the part is additive, bits 1 to 8
/// how wet it is, out of 255, and in the high half, as a half float, `log2` of
/// how long a unit of its mesh's space is in metres (0 when nothing reads it
/// or when the unit is 1 m, avoiding half-float overflow above 65504 and
/// subnormal flush-to-zero on quantized meshes).
fn part_word(additive: bool, wetness: f32, units: f32) -> u32 {
	let wetness = (wetness * f32::from(u8::MAX)).round() as u8;
	let log_units = if units > 0.0 && units.is_finite() {
		let value = units.clamp(1.0e-12, 1.0e12).log2();

		if value.abs() < half::f16::MIN_POSITIVE.to_f32() {
			0.0
		} else {
			value
		}
	} else {
		0.0
	};

	u32::from(additive)
		| (u32::from(wetness) << 1)
		| (u32::from(half::f16::from_f32(log_units).to_bits()) << 16)
}

impl InstanceRecord {
	/// The bit of `params.w` that is set when the normals follow the surface. The
	/// morph header then says where its slopes are.
	pub(crate) const FOLLOWS_SURFACE: u32 = 1 << 9;

	fn following(mut self, surface: bool) -> Self {
		self.params[3] |= u32::from(surface) * Self::FOLLOWS_SURFACE;
		self
	}
}

/// How much wider than its footprint a model's shadow is, so the soft edge
/// shows past the model.
const SHADOW_SPREAD: f32 = 1.3;
/// The smallest half-width a shadow has, in metres.
const SHADOW_MIN_RADIUS: f32 = 0.05;

/// The soft shadow under a model with `bounds` standing at `ground`, if it
/// casts one any view sees. It fades as the model rises.
fn shadow_record(
	bounds: Aabb,
	ground: f32,
	opacity: f32,
	sight: &Sight<'_>,
) -> Option<ShadowRecord> {
	if opacity <= 0.0 || bounds.is_empty() {
		return None;
	}

	let extent = (bounds.max - bounds.min) * 0.5;
	let radius_x = extent.x.max(SHADOW_MIN_RADIUS) * SHADOW_SPREAD;
	let radius_z = extent.z.max(SHADOW_MIN_RADIUS) * SHADOW_SPREAD;
	let height = (bounds.min.y - ground).max(0.0);
	let fade = (1.0 - height / (2.0 * radius_x.max(radius_z))).clamp(0.0, 1.0);
	let center = bounds.center();
	let area = Aabb {
		min: Vec3::new(center.x - radius_x, ground, center.z - radius_z),
		max: Vec3::new(center.x + radius_x, ground, center.z + radius_z),
	};

	(fade > 0.0 && sight.sees(&area)).then_some(ShadowRecord {
		center: [center.x, ground, center.z, opacity * fade],
		radii: [radius_x, radius_z, 0.0, 0.0],
	})
}

struct Attachments {
	key: (u32, u32, wgpu::TextureFormat, u32, bool, u32, bool, bool),
	color: Option<wgpu::TextureView>,
	depth: wgpu::TextureView,
	depth_read: Option<wgpu::TextureView>,
	store_depth: bool,
}

/// Compact sortable key for opaque items in [`FrameScratch::batch_items`],
/// avoiding heap allocations and 260-byte [`Item`] moves during sorting.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct OpaqueKey {
	variant: Variant,
	stencil_ref: u8,
	asset: usize,
	material: usize,
	first_index: u32,
	vertex_offset: u64,
	skin_offset: Option<u64>,
	morphs: MorphSource,
	view_mask: u8,
	depth: u32,
	order: u32,
}

/// Maps `depth` to an unsigned integer ordered identically to [`f32::total_cmp`].
fn depth_sort_key(depth: f32) -> u32 {
	let bits = depth.to_bits();
	let flip = ((bits.cast_signed() >> 31).cast_unsigned() >> 1) | 0x8000_0000;
	bits ^ flip
}

/// Reusable per-frame scratch buffers kept on [`Renderer`] so steady-state
/// frames perform zero heap allocations and zero clones of [`World`] state.
#[derive(Default)]
struct FrameScratch {
	items: Vec<Item>,
	opaque_keys: Vec<OpaqueKey>,
	transparent_keys: Vec<(u32, u32)>,
	records: Vec<InstanceRecord>,
	draws: Vec<Draw>,
	texels: Vec<[f32; 4]>,
	/// Which of those say where ground stands.
	plots: Plots,
	print_extras: HashMap<[u32; 8], u32>,
	/// This frame's figures under a knockout style, in the order met, and
	/// each figure's index by its root node.
	figures: Vec<Figure>,
	figure_index: HashMap<NodeId, u32>,
	shadow_records: Vec<ShadowRecord>,
	/// The uploaded assets this frame draws, which [`Item::asset`] indexes.
	assets: Vec<Arc<GpuAsset>>,
	asset_index: HashMap<usize, usize>,
	ids: Vec<NodeId>,
	joints: Vec<Mat4>,
	/// The morph targets of parts with many at work, such as faces.
	morph_sums: MorphSums,
	culled: u32,
	/// What casts shadows and was worked out in this frame. Never among `items`:
	/// most of it is out of view.
	casters: CasterList,
	/// What each shadow map shows.
	marks: Vec<Mark>,
	/// What stays from frame to frame, in a scene whose look does not depend on
	/// the view.
	kept: Kept,
	/// Whether this frame is drawn from `kept`.
	keeps: bool,
	/// What moved by itself since the last frame.
	moved: Moved,
	/// Works everything out in every frame, to compare with.
	#[cfg(test)]
	keeps_nothing: bool,
}

impl FrameScratch {
	/// The index of `asset` among this frame's assets, uploading it first if
	/// the device has no copy.
	fn asset_slot(
		&mut self,
		shared: &Shared,
		gpu: &Gpu,
		asset: &Arc<crate::asset::Asset>,
	) -> usize {
		let key = Arc::as_ptr(asset) as usize;

		if let Some(index) = self.asset_index.get(&key) {
			return *index;
		}

		let uploaded = shared.asset(gpu.device(), gpu.queue(), gpu.capabilities(), asset);
		self.assets.push(uploaded);
		let slot = self.assets.len() - 1;
		self.asset_index.insert(key, slot);
		slot
	}

	/// Writes a primitive's active morph weights after a header texel with
	/// zero heap allocations, returning the header's texel or [`NONE`].
	fn push_morphs(
		&mut self,
		base: u32,
		vertex_count: u32,
		weights: &[f32],
		slopes: SlopesAt,
	) -> u32 {
		let active_count = weights.iter().filter(|&&weight| weight != 0.0).count();

		if active_count == 0 && slopes == SlopesAt::None {
			return NONE;
		}

		let header = self.texels.len() as u32;
		self.texels.push([
			base as f32,
			vertex_count as f32,
			active_count as f32,
			slopes.word(),
		]);

		let mut pending: Option<(usize, f32)> = None;

		for (index, &weight) in weights.iter().enumerate() {
			if weight == 0.0 {
				continue;
			}

			if let Some((first_idx, first_w)) = pending.take() {
				self.texels
					.push([first_idx as f32, first_w, index as f32, weight]);
			} else {
				pending = Some((index, weight));
			}
		}

		if let Some((first_idx, first_w)) = pending {
			self.texels.push([first_idx as f32, first_w, 0.0, 0.0]);
		}

		header
	}

	/// Deduplicates and writes two per-primitive relief-print texels into
	/// `self.texels`: `[spot.rgb, hatch_per_m]` and `[noise.xyz, wobble_freq]`.
	fn push_print_extra(&mut self, spot_hatch: [f32; 4], noise_freq: [f32; 4]) -> u32 {
		let key = [
			spot_hatch[0].to_bits(),
			spot_hatch[1].to_bits(),
			spot_hatch[2].to_bits(),
			spot_hatch[3].to_bits(),
			noise_freq[0].to_bits(),
			noise_freq[1].to_bits(),
			noise_freq[2].to_bits(),
			noise_freq[3].to_bits(),
		];

		if let Some(&index) = self.print_extras.get(&key) {
			return index;
		}

		let index = self.texels.len() as u32;
		self.texels.push(spot_hatch);
		self.texels.push(noise_freq);
		self.print_extras.insert(key, index);
		index
	}

	/// Whether the parts of `world` look the same from every view, so that they
	/// can be kept.
	fn can_keep(world: &World) -> bool {
		!matches!(world.settings.style.shading, Shading::Print(_))
	}

	/// Collects every visible primitive of every instance directly from
	/// `world` with zero clones, culling what no view sees.
	///
	/// Returns `false` when the last frame's draws are still the ones to make.
	#[allow(clippy::too_many_arguments)]
	fn build(
		&mut self,
		world: &mut World,
		shared: &Shared,
		gpu: &Gpu,
		views: &[ViewParams],
		casts: &CasterVolumes,
		selection: Option<surroundings::Selection<'_>>,
		reflection_min_px: f32,
	) -> bool {
		for asset in world.take_prepared() {
			shared.asset(gpu.device(), gpu.queue(), gpu.capabilities(), &asset);
		}

		// A selection is drawn once, and not as the scene's next frame.
		self.keeps = selection.is_none() && Self::can_keep(world);

		#[cfg(test)]
		if self.keeps_nothing {
			self.keeps = false;
		}

		if !self.keeps {
			self.kept.forget();
			self.assets.clear();
			self.asset_index.clear();
			self.moved.look_through(world);
			self.plots.clear();

			for (id, node) in &world.nodes {
				if let Some(instance) = &node.instance {
					self.plots.put(*id, instance);
				}
			}
		} else if !self.follow(world, shared, gpu, views, casts, reflection_min_px) {
			self.moved.rest();
			return false;
		} else {
			self.moved.is_new = true;
		}

		let world = &*world;
		let follows = self.moved.on && selection.is_none();
		self.moved.turn(&mut self.texels, follows);
		self.moved.forget_turned(world);
		self.items.clear();
		self.texels.clear();
		self.print_extras.clear();
		self.figures.clear();
		self.figure_index.clear();
		self.shadow_records.clear();
		self.casters.clear();
		self.morph_sums.turn(follows);
		self.culled = 0;

		// Texel 0 is never a valid offset, so a zeroed record reads nothing.
		self.texels.push([0.0; 4]);
		self.texels.extend(self.plots.texels());
		let ink = world.settings.style.ink;

		let print = match world.settings.style.shading {
			Shading::Print(print) => Some(print),
			_ => None,
		};

		let print_knockout = print.is_some_and(|print| print.knockout_width > 0.0);
		let mut scales = [ViewScale::default(); MAX_VIEWS];
		let mut frustums = [Frustum::default(); MAX_VIEWS];

		for ((scale, frustum), view) in scales.iter_mut().zip(frustums.iter_mut()).zip(views) {
			*scale = ViewScale {
				view: view.view,
				focal: view.projection.y_axis.y.abs() * view.viewport[3] * 0.5,
				line: ink.map_or(0.0, |ink| line_pixels(&ink, view)),
			};
			*frustum = Frustum::new(&(view.projection * view.view));
		}

		let sight = Sight {
			frustums,
			eye: views[0].view,
			ink,
			print,
			scales,
			views: views.len(),
			reflection_min_px,
			casts,
		};

		if self.keeps {
			self.build_kept(world, shared, gpu, &sight);
			return true;
		}

		let shadow = world.settings.light.shadow;

		self.ids.clear();
		self.ids.extend(world.nodes.keys().copied());
		self.ids.sort_unstable();

		for i in 0..self.ids.len() {
			let id = self.ids[i];
			let node = &world.nodes[&id];
			let Some(instance) = node.instance.as_ref().filter(|_| !node.hidden) else {
				continue;
			};
			let (Some(asset), Some(pose)) = (&instance.asset, &instance.pose) else {
				continue;
			};
			let figure = if print_knockout {
				let next = self.figures.len() as u32;
				let figure = *self
					.figure_index
					.entry(figure_root(world, id))
					.or_insert(next);

				if figure == next {
					self.figures.push(Figure::default());
				}

				figure
			} else {
				NONE
			};

			let bounds = self.build_model(
				shared, gpu, id, asset, instance, pose, world.time, &sight, figure, selection,
			);

			if instance.cast_shadow
				&& let Some(record) = shadow_record(bounds, node.world.w_axis.y, shadow, &sight)
			{
				self.shadow_records.push(record);
			}
		}

		self.assign_stencil_refs();
		true
	}

	/// Gives each figure whose knockout draws this frame a stencil reference,
	/// in the order the figures were met, and every opaque item of that figure
	/// its reference.
	fn assign_stencil_refs(&mut self) {
		let mut drawn = 0_usize;

		for figure in &mut self.figures {
			if figure.knockout {
				figure.stencil_ref = ((drawn % 255) + 1) as u8;
				drawn += 1;
			}
		}

		for item in &mut self.items {
			if let Some(figure) = self.figures.get(item.figure as usize)
				&& !item.variant.blend
			{
				item.stencil_ref = figure.stencil_ref;
			}
		}
	}

	/// Adds a model's visible parts, returning its bounds in this pose.
	#[allow(clippy::too_many_arguments)]
	fn build_model(
		&mut self,
		shared: &Shared,
		gpu: &Gpu,
		id: NodeId,
		asset: &Arc<crate::asset::Asset>,
		instance: &crate::world::Instance,
		pose: &crate::animation::Pose,
		time: f64,
		sight: &Sight<'_>,
		figure: u32,
		selection: Option<surroundings::Selection<'_>>,
	) -> Aabb {
		let slot = self.asset_slot(shared, gpu, asset);
		let plot = self.plots.of(id);
		let mut bounds = Aabb::EMPTY;

		for (index, node) in asset.nodes.iter().enumerate() {
			let Some(mesh) = node.mesh else {
				continue;
			};

			if instance.hidden[index]
				|| instance.overrides[index].opacity <= 0.0
				|| selection.is_some_and(|include| !include(id, &node.name))
			{
				continue;
			}

			// A skinned part's joints, written once into reusable scratch and
			// uploaded into `texels` for all its primitives.
			let (joints, skinned_bounds, skin_mirrored) =
				if raycast::write_joint_matrices(asset, instance, index, &mut self.joints) {
					let first = self.texels.len() as u32;

					for matrix in &self.joints {
						for row_idx in 0..3 {
							self.texels.push(matrix.row(row_idx).to_array());
						}
					}

					let mirrored = self.joints.first().map(|m| m.determinant() < 0.0);
					let sbounds = raycast::skinned_bounds(asset, instance, index);

					(first, sbounds, mirrored)
				} else {
					(NONE, None, None)
				};
			let last_joints = if joints != NONE && self.moved.on {
				self.push_last_joints((id, index), asset, instance.was.as_deref())
			} else {
				NONE
			};

			for primitive in &asset.meshes[mesh].primitives {
				let part = Part {
					id,
					asset,
					instance,
					pose,
					index,
					slot,
					plot,
					joints,
					last_joints,
					skinned_bounds,
					skin_mirrored,
					figure,
					time,
				};
				bounds = bounds.union(self.build_primitive(&part, primitive, sight));
			}
		}

		bounds
	}

	/// Adds one primitive to the shadow `maps`, one bit each, if any.
	fn cast(
		&mut self,
		maps: u32,
		part: &Part<'_>,
		primitive: &crate::asset::Primitive,
		morph: u32,
		source: MorphSource,
	) {
		if maps == 0 {
			return;
		}

		let material = &part.asset.materials[primitive.material];
		let cutout = matches!(material.alpha, AlphaMode::Mask(_)).then_some(primitive.material);
		let skinned = primitive.skin_base.is_some() && part.skinned_bounds.is_some();
		let world = &part.instance.world[part.index];
		let mirrored = part
			.skin_mirrored
			.filter(|_| skinned)
			.unwrap_or_else(|| world.determinant() < 0.0);
		let hidden = if cutout.is_some()
			|| material.double_sided
			|| primitive.has_open_edges
			|| morph != NONE
		{
			0
		} else if mirrored {
			2
		} else {
			1
		};
		let record = CasterRecord::new(world, [part.joints, morph]);
		self.casters.push(Caster {
			hidden,
			morphs: source,
			by_alpha: cutout.is_some() && material.mask_shadow == MaskShadow::ByAlpha,
			..Caster::new(maps, part.slot, primitive, skinned, cutout, record)
		});
	}

	/// Writes what a primitive's morph targets do to it this frame, and where its
	/// slopes are, returning the header's texel or [`NONE`], and where both are
	/// read.
	fn push_shape(
		&mut self,
		part: &Part<'_>,
		primitive: &crate::asset::Primitive,
	) -> (u32, MorphSource) {
		let asset = &self.assets[part.slot];

		if asset.morphs.is_none() || (primitive.morph.is_none() && primitive.slopes.is_none()) {
			return (NONE, MorphSource::None);
		}

		let count = primitive.vertex_count;
		let (base, targets) = primitive
			.morph
			.map_or((0, 0), |range| (range.texel, range.targets as usize));
		let weights = &part.pose.weights[part.index];
		let weights = &weights[..weights.len().min(targets)];
		let sum = self.morph_sums.add(part.asset, primitive, weights);

		if let Some(first) = sum {
			let slopes = match primitive.slopes {
				Some(_) => SlopesAt::Sum,
				None => SlopesAt::None,
			};
			let header = self.push_morphs(first, count, &[1.0], slopes);
			return (header, MorphSource::Sums);
		}

		let slopes = match &primitive.slopes {
			Some(slopes) => SlopesAt::Asset(slopes.first),
			None => SlopesAt::None,
		};

		match self.push_morphs(base, count, weights, slopes) {
			NONE => (NONE, MorphSource::None),
			header => (header, MorphSource::Asset),
		}
	}

	/// The class of a part's material. Prints are drawn from flat colours, not from
	/// what is on the ground.
	fn class(&self, part: &Part<'_>, material: usize, sight: &Sight<'_>) -> MeshClass {
		if sight.print.is_some() {
			return MeshClass::Plain;
		}

		let uploaded = &self.assets[part.slot].materials[material];
		MeshClass::of(&part.asset.materials[material], uploaded)
	}

	/// Adds one primitive's draw unless no view sees it, and its shadow unless
	/// no shadow map needs it, returning its bounds.
	fn build_primitive(
		&mut self,
		part: &Part<'_>,
		primitive: &crate::asset::Primitive,
		sight: &Sight<'_>,
	) -> Aabb {
		let index = part.index;
		let skinned = primitive.skin_base.is_some() && part.skinned_bounds.is_some();

		let bounds = match (part.skinned_bounds, skinned) {
			(Some(bounds), true) => bounds,
			_ => primitive.bounds.transformed(&part.instance.world[index]),
		};

		let weights = &part.pose.weights[index];
		// Weights outside 0 to 1 can push vertices past the bounds the loader
		// measured, so such parts are never culled.
		let unusual = weights.iter().any(|weight| !(0.0..=1.0).contains(weight));
		let view_mask = sight.visibility(&bounds, unusual);
		let seen = view_mask != 0;

		self.culled += u32::from(!seen);

		let material = &part.asset.materials[primitive.material];
		let overrides = &part.instance.overrides[index];
		let blend = is_blended(material, overrides);
		let masked = matches!(material.alpha, AlphaMode::Mask(_));
		let maps = if blend || !part.instance.cast_shadow {
			0
		} else {
			sight.shadow_maps(&bounds, unusual)
		};

		if !seen && maps == 0 {
			return bounds;
		}

		let (morph, morphs) = self.push_shape(part, primitive);

		self.cast(maps, part, primitive, morph, morphs);

		// The pose is stored and the shadow is cast. Nothing else is wanted of
		// what no view sees.
		if !seen {
			return bounds;
		}

		let (outlined, knockout, record) = if let Some(print) = sight.print {
			self.build_print_record(
				part, primitive, material, overrides, blend, skinned, &bounds, morph, print, sight,
			)
		} else {
			let mut ink = part_ink(overrides, material, blend, sight.ink.as_ref());
			let inked = !blend && ink[3] > 0.0 && sight.worth_outlining(&bounds, ink[3]);

			if !blend && !inked {
				// Too small for a line: no ink drawn on its surface either.
				ink[3] = 0.0;
			}

			let outlined = inked
				&& material.alpha == AlphaMode::Opaque
				&& sight.ink.is_some_and(|ink| ink.width > 0.0);

			let record = instance_record(
				overrides,
				material,
				if skinned {
					Mat4::IDENTITY
				} else {
					part.instance.world[index]
				},
				[if skinned { part.joints } else { part.plot }, morph],
				ink,
				if sight.ink.is_some() {
					part.asset.units.get(index).copied().unwrap_or(1.0)
				} else {
					0.0
				},
			);
			(outlined, false, record)
		};
		let mirrored = part
			.skin_mirrored
			.filter(|_| skinned)
			.unwrap_or_else(|| part.instance.world[index].determinant() < 0.0);

		let vertex_size = size_of::<crate::asset::Vertex>() as u64;
		let ink_size = size_of::<crate::asset::InkVertex>() as u64;
		let skin_size = size_of::<crate::asset::SkinVertex>() as u64;

		if knockout && let Some(figure) = self.figures.get_mut(part.figure as usize) {
			figure.knockout = true;
		}

		let class = self.class(part, primitive.material, sight);
		let coverage = if !blend && !class.is_ground() && masked {
			Coverage::Masked
		} else {
			Coverage::Solid
		};
		let record = record.following(primitive.slopes.is_some() && skinned && morph != NONE);
		let uploaded_asset = &self.assets[part.slot];
		let varyings = if sight.print.is_none() && !class.is_ground() {
			let plain_colors = uploaded_asset
				.primitive_plain_colors(primitive.base_vertex, primitive.vertex_count);
			uploaded_asset.materials[primitive.material].varyings(plain_colors, record.is_plain())
		} else {
			crate::gpu::Varyings::Full
		};
		let item = Item {
			view_mask,
			variant: Variant {
				coverage,
				class,
				skinned,
				blend,
				double_sided: material.double_sided,
				mirrored,
				probes: false,
				varyings,
			},
			asset: part.slot,
			material: primitive.material,
			first_index: primitive.first_index,
			index_count: primitive.index_count,
			vertex_count: primitive.vertex_count,
			vertex_offset: u64::from(primitive.base_vertex) * vertex_size,
			ink_offset: u64::from(primitive.base_vertex) * ink_size,
			outlined,
			knockout: knockout.then_some(KnockoutDraw {
				open_edges: primitive.has_open_edges,
				masked,
			}),
			figure: part.figure,
			stencil_ref: 0,
			skin_offset: primitive
				.skin_base
				.filter(|_| skinned)
				.map(|base| u64::from(base) * skin_size),
			morphs,
			batchable: true,
			depth: sight.depth(&bounds),
			record,
		};

		if self.moved.on && !blend {
			self.trace(part, &item);
		}

		self.items.push(item);
		bounds
	}

	/// Builds a relief-print instance record along with its `(outlined, knockout)` flags.
	#[allow(clippy::too_many_arguments)]
	fn build_print_record(
		&mut self,
		part: &Part<'_>,
		primitive: &crate::asset::Primitive,
		material: &crate::asset::Material,
		overrides: &crate::world::Overrides,
		blend: bool,
		skinned: bool,
		bounds: &Aabb,
		morph: u32,
		print: Print,
		sight: &Sight<'_>,
	) -> (bool, bool, InstanceRecord) {
		let index = part.index;
		let mut resolved = part.instance.print_by_material[primitive.material];
		resolved.overlay(&part.instance.print_by_node[index]);
		let mut ink = part_ink_print(overrides, material, &resolved, blend, sight.ink.as_ref());
		let inked = !blend && ink[3] > 0.0 && sight.visible_for_print_outline(bounds);

		if !blend && !inked {
			ink[3] = 0.0;
		}

		let outlined = inked
			&& material.alpha == AlphaMode::Opaque
			&& sight.ink.is_some_and(|ink| ink.width > 0.0);
		let knockout = !blend && print.knockout_width > 0.0 && resolved.knockout.unwrap_or(true);
		let spot = resolved.spot.unwrap_or(print.paper);
		let hatch_per_m = resolved.hatch_per_m.unwrap_or(print.hatch_per_m);

		let noise = match sight.ink {
			Some(ink) => {
				let part_seed = part.asset.seeds.get(index).copied().unwrap_or(0) ^ ink.seed;
				let step = resolved.boil_step.map_or_else(
					|| boil_step(part.time, ink.boil) % 3,
					|step| u64::from(step % 3),
				);
				noise_offset(part_seed, step)
			}
			None => [0.0; 3],
		};

		let extra = self.push_print_extra(
			[spot[0], spot[1], spot[2], hatch_per_m],
			[noise[0], noise[1], noise[2], print.wobble_frequency],
		);
		let units = part.asset.units.get(index).copied().unwrap_or(1.0);
		let record = print_instance_record(
			overrides,
			material,
			&resolved,
			if skinned {
				Mat4::IDENTITY
			} else {
				part.instance.world[index]
			},
			[if skinned { part.joints } else { NONE }, morph],
			ink,
			extra,
			knockout,
			units,
		);
		(outlined, knockout, record)
	}

	/// What casts shadows: what this frame worked out, and what is kept.
	fn caster_lists(&self) -> [&CasterList; 2] {
		[&self.casters, &self.kept.casting.list]
	}

	/// Turns what `build` collected into records and draws, and uploads them.
	/// The casters of the frame's shadow `maps` go with them.
	fn batch(&mut self, instances: &mut Growable, maps: usize, gpu: &Gpu) {
		self.draws.clear();
		self.casters.finish(maps, &self.assets, gpu);

		if self.keeps {
			self.kept.cast(maps, gpu);
			self.mark_maps(maps);
			self.batch_kept(instances, gpu);
			return;
		}

		self.mark_maps(maps);

		self.batch_items();
		instances.upload(
			gpu.device(),
			gpu.queue(),
			bytemuck::cast_slice(&self.records),
		);
	}

	/// Marks each of `maps` shadow maps with what it shows.
	fn mark_maps(&mut self, maps: usize) {
		let mut marks = std::mem::take(&mut self.marks);
		let (mut data, mut sums) = (None, None);
		let [new, kept] = self.caster_lists();
		let texels = bytemuck::cast_slice(&self.texels);
		marks.clear();
		marks.extend((0..maps).map(|map| {
			new.mark_of(map).and(kept.mark_of(map)).in_pose(
				|| *data.get_or_insert_with(|| xxh3_128(texels)),
				|| *sums.get_or_insert_with(|| self.morph_sums.hash()),
			)
		}));
		self.marks = marks;
	}

	/// Sorts the items and merges identical opaque ones into instanced draws
	/// using reusable compact sort keys (zero per-frame heap allocations).
	fn batch_items(&mut self) {
		self.records.clear();
		self.opaque_keys.clear();
		self.transparent_keys.clear();

		for (order, item) in self.items.iter().enumerate() {
			let order = order as u32;
			let depth = depth_sort_key(item.depth);

			if item.variant.blend {
				self.transparent_keys.push((!depth, order));
			} else {
				self.opaque_keys.push(OpaqueKey {
					variant: item.variant,
					stencil_ref: item.stencil_ref,
					asset: item.asset,
					material: item.material,
					first_index: item.first_index,
					vertex_offset: item.vertex_offset,
					skin_offset: item.skin_offset,
					morphs: item.morphs,
					view_mask: item.view_mask,
					depth,
					order,
				});
			}
		}

		// Opaque front to back within each pipeline and material, so the depth
		// test rejects hidden fragments early.
		self.opaque_keys.sort_unstable();
		self.transparent_keys.sort_unstable();

		let items = std::mem::take(&mut self.items);
		let opaque_keys = std::mem::take(&mut self.opaque_keys);
		let transparent_keys = std::mem::take(&mut self.transparent_keys);

		for index in opaque_keys
			.iter()
			.map(|key| key.order as usize)
			.chain(transparent_keys.iter().map(|&(_, order)| order as usize))
		{
			let item = &items[index];
			let instance = self.records.len() as u32;
			self.records.push(item.record);
			self.draw(item, instance);
		}

		self.items = items;
		self.opaque_keys = opaque_keys;
		self.transparent_keys = transparent_keys;
	}

	/// Adds one item to the draws, to the last of them if it is of the same
	/// kind. Its record is the one at `index`.
	fn draw(&mut self, item: &Item, index: u32) {
		if let Some(last) = self.draws.last_mut()
			&& item.batchable
			&& !last.variant.blend
			&& last.variant == item.variant
			&& last.view_mask == item.view_mask
			&& last.stencil_ref == item.stencil_ref
			&& last.asset == item.asset
			&& last.material == item.material
			&& last.first_index == item.first_index
			&& last.vertex_offset == item.vertex_offset
			&& last.ink_offset == item.ink_offset
			&& last.skin_offset == item.skin_offset
			&& last.morphs == item.morphs
			&& last.instances.end == index
		{
			last.instances.end += 1;
			last.view_mask |= item.view_mask;
			last.outlined |= item.outlined;
			last.knockout = last.knockout.or(item.knockout);
			return;
		}

		self.draws.push(item.draw(index));
	}
}

/// Controls when GPU compute skinning pre-skins skinned meshes before rendering.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SkinMode {
	/// Styled or incompatible passes always skin in the vertex shader.
	VertexOnly,
	/// Compute-skin only meshes with secondary bone weights (`JOINTS_1`).
	EightBoneOnly,
	/// Pre-skin all skinned meshes once so multi-pass / still frames reuse them.
	PreferCompute,
}

/// Whether frames are timed on the GPU, and how the times come back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Timing {
	Off,
	/// Each frame waits for its own.
	Waited,
	/// They arrive a few frames later, and no frame waits.
	Deferred,
}

/// Whether a frame is for a picture to read back, which must be complete.
#[cfg_attr(
	target_arch = "wasm32",
	expect(dead_code, reason = "the web draws for a screen only")
)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Still {
	/// It is for a screen.
	No,
	/// It is the picture, unless frames are mixed over time. Then another one comes
	/// after it, and nobody sees this one.
	Unfinished,
	/// It is the last.
	Finished,
}

/// What a picture is drawn into, and what it is read back from.
#[cfg(not(target_arch = "wasm32"))]
struct Canvas {
	texture: wgpu::Texture,
	view: wgpu::TextureView,
	bytes: wgpu::Buffer,
}

#[cfg(not(target_arch = "wasm32"))]
impl Canvas {
	fn new(renderer: &Renderer, [width, height]: [u32; 2]) -> Result<Self, Error> {
		let texture = renderer.offscreen(width, height)?;

		Ok(Self {
			view: texture.create_view(&wgpu::TextureViewDescriptor::default()),
			bytes: readback_buffer(renderer.gpu.device(), &texture),
			texture,
		})
	}

	fn size(&self) -> [u32; 2] {
		[self.texture.width(), self.texture.height()]
	}
}

/// How many bytes apart the rows of `texture` are where they are read back.
#[cfg(not(target_arch = "wasm32"))]
fn readback_row(texture: &wgpu::Texture) -> u32 {
	(texture.width() * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
}

/// A buffer that the first layer of `texture` can be read back from.
#[cfg(not(target_arch = "wasm32"))]
fn readback_buffer(device: &wgpu::Device, texture: &wgpu::Texture) -> wgpu::Buffer {
	device.create_buffer(&wgpu::BufferDescriptor {
		label: Some("leptoskit_3d readback"),
		size: u64::from(readback_row(texture)) * u64::from(texture.height()),
		usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
		mapped_at_creation: false,
	})
}

/// Inputs that determine the topology and transient textures of the modern render graph.
#[derive(Clone, Copy, PartialEq, Eq)]
struct GraphKey {
	flags: u16,
	size: [u32; 2],
	bloom_mips: u8,
}

impl GraphKey {
	const FORWARD_PLUS: u16 = 1 << 0;
	const PUNCTUAL: u16 = 1 << 1;
	const SHADOWS: u16 = 1 << 2;
	const HDR_POST: u16 = 1 << 3;
	const CONTACT: u16 = 1 << 4;
	const SMOOTHS: u16 = 1 << 5;
	const BLOOM: u16 = 1 << 6;
	const AUTO_EXPOSURE: u16 = 1 << 7;
	const LOCAL_EXPOSURE: u16 = 1 << 8;
	const MARKS: u16 = 1 << 9;

	fn has(self, bit: u16) -> bool {
		(self.flags & bit) != 0
	}
}

/// Cached compiled render graph and realized pool mapping for a [`GraphKey`].
struct CachedGraph {
	key: GraphKey,
	hdr: Option<Arc<CachedHdrGraph>>,
}

#[derive(Clone)]
struct CachedHdrGraph {
	compiled: crate::graph::CompiledGraph,
	slot_to_pool: Vec<usize>,
	hdr_res: crate::graph::ResourceId,
	bloom_res: Vec<crate::graph::ResourceId>,
}

/// Lazily initialized slot for [`FrameSkinner`] on compute-capable GPUs.
enum SkinnerSlot {
	Unchecked,
	Unavailable,
	Ready(Box<FrameSkinner>),
}

impl SkinnerSlot {
	fn as_ref(&self) -> Option<&FrameSkinner> {
		match self {
			Self::Ready(skinner) => Some(skinner),
			Self::Unchecked | Self::Unavailable => None,
		}
	}

	fn as_mut(&mut self) -> Option<&mut FrameSkinner> {
		match self {
			Self::Ready(skinner) => Some(skinner),
			Self::Unchecked | Self::Unavailable => None,
		}
	}

	fn get_or_init(&mut self, gpu: &Gpu) -> Option<&mut FrameSkinner> {
		if matches!(self, Self::Unchecked) {
			*self = match FrameSkinner::new(gpu) {
				Some(skinner) => Self::Ready(Box::new(skinner)),
				None => Self::Unavailable,
			};
		}

		self.as_mut()
	}
}

/// Draws a [`World`] with wgpu.
///
/// It owns its scene: apply ops with [`Renderer::world_mut`], move time on
/// with [`Renderer::advance`], and draw with [`Renderer::render`]. Its
/// buffers, bind groups, and attachments are kept between frames, so keep one
/// renderer per scene. Every renderer on one [`Gpu`] shares its pipelines, its
/// environment, and its uploaded assets.
pub struct Renderer {
	gpu: Gpu,
	shared: Arc<Shared>,
	world: World,
	instances: Growable,
	shadows: Growable,
	globals: wgpu::Buffer,
	background_uniform: wgpu::Buffer,
	data: Option<(wgpu::Texture, wgpu::TextureView, u32)>,
	data_gen: u64,
	pub(crate) cached_globals_bg: Option<(u64, wgpu::BindGroup)>,
	cached_mv_globals_bg: Option<(u64, wgpu::BindGroup)>,
	cached_occ_bg: Option<(u64, bool, wgpu::TextureView, wgpu::BindGroup)>,
	cached_bg: Option<(wgpu::TextureView, wgpu::TextureView, wgpu::BindGroup)>,
	attachments: Option<Attachments>,
	scratch: FrameScratch,
	stats: FrameStats,
	texture_stats: TextureStats,
	environment: Option<Arc<BakedEnvironment>>,
	/// The scene's sky, while it has one.
	sky: Option<SceneSky>,
	/// How much of the sky is seen, while there is a sky and the scene knows.
	probes: Option<SceneProbes>,
	/// What has them light the haze, on devices that can compute.
	lit_air: Option<LitAir>,
	rdg_pool: TransientTexturePool,
	cached_graph: Option<CachedGraph>,
	last_profile: FrameProfile,
	timestamp_profiler: Option<GpuTimestampProfiler>,
	timing: Timing,
	gpu_time: Option<GpuFrameTime>,
	/// The passes `gpu_time` covers, kept because each frame plans a new
	/// profile.
	gpu_timings: Vec<PassTiming>,
	/// Frames rendered so far.
	frames: u64,
	hdr_post: Option<HdrPostProcessor>,
	hdr_post_checked: bool,
	/// What frames are mixed with, while they are.
	over_time: Option<OverTime>,
	modern_lighting: Option<ModernLightingState>,
	modern_lighting_checked: bool,
	/// What draws shadow maps, on its way from the thread that compiles it.
	#[cfg(not(target_arch = "wasm32"))]
	pending_lighting: Option<std::thread::JoinHandle<Option<ModernLightingState>>>,
	/// Whether the frame is for a picture to read back. The web has none.
	still: Still,
	/// What the last of those pictures was drawn into.
	#[cfg(not(target_arch = "wasm32"))]
	canvas: Option<Canvas>,
	/// Does everything in every frame, to compare with.
	#[cfg(all(test, not(target_arch = "wasm32")))]
	pub(crate) spares_nothing: bool,
	/// The meshes that the last frame drew without their own pipelines, which a
	/// thread was still on.
	awaited: Vec<Variant>,
	/// How many meshes of the last frame had no pipeline of their own.
	waiting: u32,
	/// The scene's shadows, enabled only if this frame can draw them.
	shadow_config: ShadowConfig,
	shadow_plan: ShadowPlan,
	last_dt: f32,
	/// What has the exposure follow the light, while the scene asks for that.
	adapting: Option<Adapting>,
	/// What finds the contact shadows, while there are any.
	contact_shade: Option<ContactShade>,
	/// What draws the depth they need, there as long as they are.
	depth_first: Option<DepthFirst>,
	/// Live batched GPU compute skinner on `RenderTier::Modern` (`supports_compute`).
	frame_skinner: SkinnerSlot,
	/// Lazily initialized GPU pass for projected surface marks (decals).
	marks: Option<crate::marks::MarksRenderer>,
}

impl Renderer {
	/// A renderer with an empty scene, drawing on `gpu`.
	pub fn new(gpu: &Gpu) -> Self {
		Self::with_world(gpu, World::new())
	}

	/// A renderer drawing `world` on `gpu`.
	pub fn with_world(gpu: &Gpu, world: World) -> Self {
		let shared = gpu.shared().clone();
		let globals = gpu.device().create_buffer(&wgpu::BufferDescriptor {
			label: Some("leptoskit_3d globals"),
			size: GLOBALS_STRIDE * MAX_VIEWS as u64,
			usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
			mapped_at_creation: false,
		});
		let background_uniform = gpu.device().create_buffer(&wgpu::BufferDescriptor {
			label: Some("leptoskit_3d background"),
			size: size_of::<BackgroundUniform>() as u64,
			usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
			mapped_at_creation: false,
		});
		Self {
			gpu: gpu.clone(),
			shared,
			world,
			instances: Growable::new("leptoskit_3d instances", wgpu::BufferUsages::VERTEX),
			shadows: Growable::new("leptoskit_3d shadows", wgpu::BufferUsages::VERTEX),
			globals,
			background_uniform,
			data: None,
			data_gen: 0,
			cached_globals_bg: None,
			cached_mv_globals_bg: None,
			cached_occ_bg: None,
			cached_bg: None,
			attachments: None,
			scratch: FrameScratch::default(),
			stats: FrameStats::default(),
			texture_stats: TextureStats::default(),
			environment: None,
			sky: None,
			probes: None,
			lit_air: None,
			rdg_pool: TransientTexturePool::new(),
			cached_graph: None,
			last_profile: FrameProfile::default(),
			timestamp_profiler: None,
			timing: Timing::Off,
			gpu_time: None,
			gpu_timings: Vec::new(),
			frames: 0,
			hdr_post: None,
			hdr_post_checked: false,
			over_time: None,
			modern_lighting: None,
			modern_lighting_checked: false,
			#[cfg(not(target_arch = "wasm32"))]
			pending_lighting: None,
			still: Still::No,
			#[cfg(not(target_arch = "wasm32"))]
			canvas: None,
			#[cfg(all(test, not(target_arch = "wasm32")))]
			spares_nothing: false,
			awaited: Vec::new(),
			waiting: 0,
			shadow_config: ShadowConfig::default(),
			shadow_plan: ShadowPlan::default(),
			last_dt: 1.0 / 60.0,
			adapting: None,
			contact_shade: None,
			depth_first: None,
			frame_skinner: SkinnerSlot::Unchecked,
			marks: None,
		}
	}

	/// The scene.
	pub fn world(&self) -> &World {
		&self.world
	}

	/// The scene, to apply ops and hand it assets.
	pub fn world_mut(&mut self) -> &mut World {
		&mut self.world
	}

	/// The device it draws on.
	pub fn gpu(&self) -> &Gpu {
		&self.gpu
	}

	/// Gives the scene back, to draw it on another device. Its assets upload
	/// again to the new renderer's device.
	pub fn into_world(self) -> World {
		self.world
	}

	/// What the last frame drew.
	pub fn stats(&self) -> FrameStats {
		self.stats
	}

	/// What the GPU and the models uploaded to it held at the last frame.
	pub fn texture_stats(&self) -> TextureStats {
		self.texture_stats
	}

	/// Number of active surface marks rendered in the most recent frame.
	#[must_use]
	pub fn active_surface_marks(&self) -> u32 {
		self.marks
			.as_ref()
			.map_or(0, crate::marks::MarksRenderer::active_count)
	}

	/// Configures the concurrent surface-mark cap (desktop vs mobile budget).
	pub fn set_surface_mark_budget(&mut self, budget: crate::marks::SurfaceMarkBudget) {
		self.world.set_surface_mark_budget(budget);
	}

	/// Returns the active surface-mark budget for this scene.
	#[must_use]
	pub fn surface_mark_budget(&self) -> crate::marks::SurfaceMarkBudget {
		self.world.surface_mark_budget()
	}

	/// Installs a GPU-baked HDR environment map (cubemap + SH9 irradiance) on
	/// this renderer; pass `None` to revert to the shared default studio sky.
	pub fn set_environment(&mut self, environment: Option<Arc<BakedEnvironment>>) {
		self.environment = environment;
		self.data_gen = self.data_gen.wrapping_add(1);
	}

	/// Bakes an equirectangular [`HdrImage`] on the GPU via compute shader and
	/// installs it as this renderer's active IBL environment map.
	///
	/// Returns `None` on `RenderTier::Compat` devices lacking compute shaders.
	pub fn bake_and_set_environment(
		&mut self,
		image: &HdrImage,
		face_size: u32,
	) -> Option<Arc<BakedEnvironment>> {
		let baker = IblBaker::new(&self.gpu)?;
		let env = baker.bake(&self.gpu, image, face_size);
		self.set_environment(Some(Arc::clone(&env)));
		Some(env)
	}

	/// Enables or disables hardware GPU timestamp profiling of Render Graph
	/// passes (effective when `Capabilities::supports_timestamps` is `true`).
	///
	/// Each [`Self::render`] then waits for the GPU to finish, so the timings
	/// are that frame's own. A real-time loop wants [`Self::set_gpu_timing`],
	/// which never waits.
	pub fn set_gpu_profiling(&mut self, enabled: bool) {
		self.time_with(if enabled { Timing::Waited } else { Timing::Off });
	}

	/// Times frames on the GPU without waiting for it: [`Self::gpu_time`] and
	/// [`Self::last_frame_profile`] report the newest frame whose timestamps
	/// have come back, usually a few frames old.
	///
	/// Returns whether the device can time its passes.
	pub fn set_gpu_timing(&mut self, enabled: bool) -> bool {
		self.time_with(if enabled {
			Timing::Deferred
		} else {
			Timing::Off
		});
		self.gpu_time = None;
		enabled && self.timestamp_profiler.is_some()
	}

	/// How long the GPU took over the newest frame [`Self::set_gpu_timing`] has
	/// measured, and that frame's number as [`Self::frames`] counts. It stays
	/// the same until another measurement comes back. `None` before the first,
	/// and on devices without timestamps (WebGL2, and browsers that withhold
	/// them).
	#[must_use]
	pub fn gpu_time(&self) -> Option<GpuFrameTime> {
		self.gpu_time
	}

	/// How many frames it has rendered.
	#[must_use]
	pub fn frames(&self) -> u64 {
		self.frames
	}

	/// Whether what the last frame left as this one needs it is used again.
	#[cfg_attr(
		not(all(test, not(target_arch = "wasm32"))),
		expect(clippy::unused_self, reason = "only tests can turn it off")
	)]
	fn spares(&self) -> bool {
		#[cfg(all(test, not(target_arch = "wasm32")))]
		if self.spares_nothing {
			return false;
		}

		true
	}

	fn time_with(&mut self, timing: Timing) {
		self.timing = timing;

		if timing != Timing::Off && self.timestamp_profiler.is_none() {
			self.timestamp_profiler =
				GpuTimestampProfiler::new(self.gpu.device(), self.gpu.queue());
		}
	}

	/// Starts timing the frame about to be recorded, if frames are timed.
	fn begin_timing(&mut self) {
		if let Some(profiler) = &mut self.timestamp_profiler {
			match self.timing {
				Timing::Off => {}
				Timing::Waited => profiler.begin_frame(),
				Timing::Deferred => {
					profiler.begin_deferred(self.gpu.device(), self.frames + 1);
				}
			}
		}
	}

	/// Submits the frame, and reads the timestamps that are ready for it.
	fn submit(&mut self, mut encoder: wgpu::CommandEncoder) {
		let queue = self.gpu.queue();
		let profiler = self.timestamp_profiler.as_mut();

		match (self.timing, profiler) {
			(Timing::Deferred, Some(profiler)) => {
				profiler.resolve_finished(&mut encoder);
				queue.submit([encoder.finish()]);
				profiler.submitted(queue);

				if let Some((frame, timing)) = profiler.collect() {
					self.gpu_time = Some(GpuFrameTime {
						frame,
						duration: timing.duration,
					});
					self.gpu_timings = timing.passes;
				}

				self.last_profile.gpu_timings.clone_from(&self.gpu_timings);
			}
			#[cfg(not(target_arch = "wasm32"))]
			(Timing::Waited, Some(profiler)) => {
				queue.submit([encoder.finish()]);
				// The timestamps are only final once the frame is.
				let device = self.gpu.device();
				let _ = device.poll(wgpu::PollType::wait_indefinitely());
				let mut encoder =
					device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
				profiler.resolve(&mut encoder);
				queue.submit([encoder.finish()]);
				self.last_profile.gpu_timings = profiler.readback_sync(device);
			}
			_ => {
				queue.submit([encoder.finish()]);
			}
		}

		self.frames += 1;
	}

	/// Returns the Render Graph execution profile (pass list, dead-pass count,
	/// transient texture aliasing ratio, and optional GPU timestamps) of the
	/// most recent frame.
	#[must_use]
	pub fn last_frame_profile(&self) -> &FrameProfile {
		&self.last_profile
	}

	/// Moves the scene's time forward by `elapsed` seconds.
	pub fn advance(&mut self, elapsed: f32) {
		self.last_dt = if elapsed.is_finite() && elapsed >= 0.0 {
			elapsed.min(0.25)
		} else {
			0.0
		};

		if let Some(adapting) = &mut self.adapting {
			adapting.advance(self.last_dt, self.world.has_changed());
		}

		self.world.advance(elapsed);
	}

	/// Draws the scene into `target`, replacing what it held.
	pub fn render(&mut self, target: &RenderTarget<'_>) -> Result<FrameStats, Error> {
		self.render_frame(target, Output::View)
	}

	fn render_frame(
		&mut self,
		target: &RenderTarget<'_>,
		mut output: Output<'_>,
	) -> Result<FrameStats, Error> {
		let is_next = !matches!(output, Output::Strip(_));

		if is_next && self.world.take_cut() {
			self.cut();
		}

		if is_next && self.needs_rehearsal(target)? {
			// Nobody sees them, so they are not counted or timed.
			let timing = std::mem::replace(&mut self.timing, Timing::Off);
			let frames = self.frames;
			let drawn = (0..adapting::REHEARSALS)
				.try_for_each(|_| self.draw_frame(target, output.again(), true).map(drop));
			self.timing = timing;
			self.frames = frames;
			drawn?;
		}

		self.draw_frame(target, output, false)
	}

	/// Draws a frame. One that `rehearses` is not shown: it only tells how dark the
	/// place is that the next one shows.
	// Frame resources borrow several fields of the renderer until submission.
	#[allow(clippy::too_many_lines, clippy::cognitive_complexity)]
	fn draw_frame(
		&mut self,
		target: &RenderTarget<'_>,
		output: Output<'_>,
		rehearses: bool,
	) -> Result<FrameStats, Error> {
		let (mut effect, selection) = match output {
			Output::View => (None, None),
			Output::Surface(surface) => (Some(surface), None),
			Output::Strip(include) => (None, Some(include)),
		};

		let [width, height] = target.size;

		if width == 0 || height == 0 {
			return Ok(FrameStats::default());
		}

		let limit = self.gpu.device().limits().max_texture_dimension_2d;

		if width > limit || height > limit {
			return Err(Error::TooLarge {
				width,
				height,
				limit,
			});
		}

		let (mut view_buf, view_count) = self.views(target)?;
		let views = &view_buf[..view_count];

		let multiview_mask = match target.color {
			TargetColor::Layers(layers) if layers.len() != views.len() => {
				return Err(Error::Target("a layered target needs one layer per view"));
			}

			TargetColor::Multiview { .. } => {
				if views.len() != 2 {
					return Err(Error::Target("a multiview target requires exactly 2 views"));
				}

				let device = self.gpu.device();
				if !device.features().contains(wgpu::Features::MULTIVIEW)
					|| device.limits().max_multiview_view_count < 2
				{
					return Err(Error::Target(
						"multiview target requires wgpu::Features::MULTIVIEW and max_multiview_view_count >= 2",
					));
				}
				std::num::NonZeroU32::new(0b11)
			}
			_ => None,
		};

		let (use_forward_plus, use_hdr_post) = if selection.is_some() {
			// The camera's cascade and light clusters cannot cover the other three faces.
			self.shadow_config.enabled = false;
			(false, false)
		} else {
			self.prepare_modern_features(target, views, multiview_mask.is_some(), effect.is_some())
		};

		let mut count = view_count;

		if let Some(pass) = effect.as_ref() {
			if view_count != 1
				|| !matches!(target.color, TargetColor::View(_))
				|| view_buf[0].viewport != [0., 0., width as f32, height as f32]
				|| target.occlusion.is_some()
				|| matches!(target.background, Background::Camera(_))
				|| matches!(self.world.settings.style.shading, Shading::Print(_))
			{
				return Err(Error::Target(
					"scene pass needs one full view without AR or print",
				));
			}

			if let Some(extra) = pass.extra_view(&self.gpu, view_buf[0], use_hdr_post)? {
				view_buf[count] = extra;
				count += 1;
			}
		}

		let views = &view_buf[..count];
		let smooths = use_hdr_post && self.can_smooth_over_time(target);
		// The frames that a still is mixed from are never seen by themselves.
		let spares = self.spares();
		let is_seen = !smooths || self.still != Still::Unfinished || !spares;
		self.scratch.moved.begin(smooths);
		let scene_format = if use_hdr_post {
			wgpu::TextureFormat::Rgba16Float
		} else {
			target.format
		};

		if selection.is_none() {
			self.world
				.set_aspect(views[0].viewport[2] / views[0].viewport[3].max(1.0));
		}

		let mut encoder =
			self.gpu
				.device()
				.create_command_encoder(&wgpu::CommandEncoderDescriptor {
					label: Some("leptoskit_3d"),
				});
		self.update_sky(&mut encoder);
		self.plan_shadows(views);

		let reflection_min_px = if effect.is_some() && views.len() == 2 {
			2.0
		} else {
			0.0
		};
		let changed = self.scratch.build(
			&mut self.world,
			&self.shared,
			&self.gpu,
			views,
			&self.shadow_plan.volumes,
			selection,
			reflection_min_px,
		);
		self.texture_stats = self.shared.sweep_uploads();

		if changed {
			self.scratch
				.batch(&mut self.instances, self.shadow_plan.maps(), &self.gpu);
			self.upload_data();
			self.scratch.morph_sums.upload(&self.gpu, &self.shared);
		}

		// Zero-cost fast path when the scene has no surface marks.
		let has_marks = if selection.is_some()
			|| multiview_mask.is_some()
			|| self.world.marks.is_empty()
			|| self.world.marks.budget().max_marks == 0
		{
			if let Some(marks) = &mut self.marks {
				marks.prepare(&self.gpu, &self.world, views, |_| false);
			}
			false
		} else {
			let mut mark_frustums = [Frustum::default(); MAX_VIEWS];

			for (frustum, view) in mark_frustums.iter_mut().zip(views) {
				*frustum = Frustum::new(&(view.projection * view.view));
			}

			let active_frustums = &mark_frustums[..views.len()];
			let marks = self
				.marks
				.get_or_insert_with(|| crate::marks::MarksRenderer::new(&self.gpu));
			marks.prepare(&self.gpu, &self.world, views, |bounds| {
				active_frustums.iter().any(|f| f.sees(bounds))
			}) > 0
		};

		if smooths {
			self.over_time
				.get_or_insert_with(|| OverTime::new(&self.gpu));
		} else if selection.is_none() {
			self.over_time = None;
		}

		let over_time = self
			.over_time
			.as_mut()
			.filter(|_| smooths)
			.map(|over_time| over_time.begin(&self.gpu, &views[0]));
		// Nothing but the picture is shifted. What is culled, kept, and shaded by
		// follows the view itself, and stays as it is while that stands still.
		let mut drawn_buf = view_buf;

		if let Some(frame) = &over_time {
			for view in &mut drawn_buf[..count] {
				*view = over_time::shifted(view, frame.shift);
			}
		}

		let drawn_views = &drawn_buf[..count];
		let phase = over_time.as_ref().map_or(0.0, |frame| frame.phase);

		if has_marks && let Some(marks) = &self.marks {
			marks.write_views(&self.gpu, drawn_views);
		}

		// When real Cascaded Shadow Maps are active, skip the fake ground disc.
		let shadow_count = if self.shadow_config.enabled || selection.is_some() {
			0
		} else if changed || self.shadows.buffer.is_none() {
			self.upload_shadows()
		} else {
			self.scratch.shadow_records.len() as u32
		};

		let light = self.light();
		let exposure = self.exposure();
		// The style alone decides, so the attachments and the pipeline set
		// stay put while knockout figures walk in and out of view.
		let use_stencil = uses_stencil(&self.world);

		let external_mv_depth = match target.color {
			TargetColor::Multiview {
				depth: Some(depth), ..
			} if !use_stencil => Some(depth),
			_ => None,
		};

		let samples = if external_mv_depth.is_some() || effect.is_some() || over_time.is_some() {
			1
		} else {
			self.gpu.samples(scene_format, use_stencil)
		};

		let globals = self.write_globals(
			target,
			drawn_views,
			scene_format,
			use_hdr_post || selection.is_some(),
			effect.as_ref().map(|pass| pass.shore()),
			phase,
		);

		if let Some(air) = self.lit_air.as_ref().filter(|_| globals.air[2] > 0.0) {
			let timestamps = self
				.timestamp_profiler
				.as_mut()
				.filter(|_| self.timing != Timing::Off)
				.and_then(|profiler| profiler.compute_pass_timestamps("lit_air"));
			air.record(&mut encoder, count, timestamps);
		}

		if let Some(pass) = effect.as_mut() {
			pass.prepare(&self.gpu, drawn_views, scene_format, use_hdr_post);
		}

		let metered = self
			.metered(target, use_hdr_post)
			.filter(|_| selection.is_none());

		if metered.is_none() && selection.is_none() {
			self.adapting = None;
		}

		let mut follows_cut = false;

		if let Some(metered) = &metered {
			let adapting = self
				.adapting
				.get_or_insert_with(|| Adapting::new(&self.gpu));
			follows_cut = adapting.begin(&self.gpu, &mut encoder, metered, &views[0]);

			if let Some(over_time) = &self.over_time {
				over_time.expose(&mut encoder, adapting);
			}

			if let Some(post) = self.hdr_post.as_ref().filter(|_| use_hdr_post) {
				post.expose(&mut encoder, adapting.exposure());
			}

			for view in (0..count).filter(|_| metered.holds != Holds::Light) {
				let exposure = view as u64 * GLOBALS_STRIDE
					+ std::mem::offset_of!(GlobalsUniform, params) as u64;
				adapting.expose(&mut encoder, &self.globals, exposure);
			}
		}

		// What a target shows, no pass can read.
		let shown = self
			.adapting
			.as_mut()
			.filter(|_| metered.is_some_and(|metered| metered.holds != Holds::Light))
			.map(|adapting| adapting.picture(&self.gpu, target.size, target.format));

		// Of a frame with contact shadows, the settings of those and its depth.
		let contact = self
			.contact_shadows(target, views)
			.filter(|_| smooths && use_forward_plus)
			.zip(match (&effect, &self.over_time) {
				(Some(pass), _) => pass.depth().cloned(),
				(None, over_time) => over_time.as_ref().map(|kept| kept.depth().clone()),
			});

		if selection.is_none() {
			self.prepare_contact_shadows(contact.is_some(), target.size);
		}

		let (pipelines, reflection_pipelines) = if use_forward_plus {
			let lighting = self.modern_lighting.as_ref().expect("checked above");
			let main = self.shared.forward_plus_pipelines(
				self.gpu.device(),
				ForwardPlus {
					group3: lighting.group3_layout.clone(),
					shadows: self.shadow_config.enabled,
					contact: contact.is_some(),
					reflection: false,
				},
				scene_format,
				samples,
				use_stencil,
			);
			let refl = effect
				.is_some()
				.then(|| self.shared.reflection_pipelines(self.gpu.device(), &main))
				.flatten();
			(main, refl)
		} else {
			(
				self.shared.pipelines(
					self.gpu.device(),
					scene_format,
					samples,
					use_stencil,
					multiview_mask,
				),
				None,
			)
		};

		// Where the picture's own alpha says what shows through, an edge drawn by
		// samples would count twice.
		let occluded = target.occlusion.is_some();
		let covers_samples = samples > 1 && self.hides_all(target);
		let styled = has_style(&self.world);
		let probes = self.probes.is_some();
		let FrameScratch { draws, assets, .. } = &mut self.scratch;

		for draw in draws {
			draw.variant = draw.variant.in_scene(styled, probes);
			draw.variant.coverage = if covers_samples && draw.is_masked(assets) {
				Coverage::Covered
			} else if occluded || draw.is_masked(assets) {
				Coverage::Masked
			} else {
				Coverage::Solid
			};
		}

		let allow_compute_skin = !styled
			&& selection.is_none()
			&& self.world.settings.style.ink.is_none()
			&& !matches!(self.world.settings.style.shading, Shading::Print(_));
		// Pre-skin once on GPU compute whenever geometry rests or renders across
		// multiple scene passes (planar water reflection or depth-first contact prepass).
		let skin_mode = if !allow_compute_skin {
			SkinMode::VertexOnly
		} else if self.still != Still::No || !changed || views.len() > 1 || contact.is_some() {
			SkinMode::PreferCompute
		} else {
			SkinMode::EightBoneOnly
		};
		self.prepare_compute_skin(skin_mode, changed, spares);

		let mut appears = self.compile_meshes(&pipelines, selection.is_some());

		if let Some(refl) = &reflection_pipelines {
			appears |= self.compile_meshes(refl, selection.is_some());
		}
		let moved = &mut self.scratch.moved;
		moved.is_sudden |= appears;
		let mut is_new = moved.is_new
			|| appears
			|| self
				.marks
				.as_ref()
				.is_some_and(crate::marks::MarksRenderer::changed_this_frame);

		if let Some(over_time) = self.over_time.as_mut().filter(|_| smooths) {
			let shadows = self.shadow_config.enabled;
			is_new |= over_time.relit(&self.world.settings, &globals, self.data_gen, shadows);
		}

		let outline_count = self
			.scratch
			.draws
			.iter()
			.filter(|draw| draw.outlined && !draw.variant.blend)
			.count() as u32;
		let outlines = (outline_count > 0).then(|| {
			self.shared
				.outline_pipelines(self.gpu.device(), &pipelines, occluded)
		});
		let knockout_solid = (use_stencil
			&& !occluded
			&& self
				.scratch
				.draws
				.iter()
				.any(|draw| !draw.variant.blend && draw.knockout.is_some_and(|ko| !ko.masked)))
		.then(|| {
			self.shared
				.knockout_pipelines(self.gpu.device(), &pipelines, false)
		});
		let knockout_discard = (use_stencil
			&& self.scratch.draws.iter().any(|draw| {
				!draw.variant.blend && draw.knockout.is_some_and(|ko| occluded || ko.masked)
			}))
		.then(|| {
			self.shared
				.knockout_pipelines(self.gpu.device(), &pipelines, true)
		});
		let array_layers = if multiview_mask.is_some() { 2 } else { 1 };
		let needs_depth_read = has_marks
			&& self
				.marks
				.as_ref()
				.is_some_and(|m| m.mode() == crate::marks::MarksMode::Modern);
		let has_blended_draws = self.scratch.draws.iter().any(|draw| draw.variant.blend);
		let needs_msaa_color_store = needs_depth_read && samples > 1 && has_blended_draws;

		if external_mv_depth.is_none() && effect.is_none() && over_time.is_none() {
			self.prepare_attachments(
				width,
				height,
				scene_format,
				samples,
				use_stencil,
				array_layers,
				needs_depth_read,
				needs_msaa_color_store,
			);
		}

		self.ensure_globals_bind_group(target.occlusion.as_ref(), multiview_mask.is_some());
		self.ensure_background_bind_group(target, scene_format, use_hdr_post);

		let mut clear = if effect.is_some() && self.sky.is_none() {
			wgpu::Color::TRANSPARENT
		} else {
			self.clear_color(target, scene_format, use_hdr_post)
		};

		// What covers samples leaves the picture's alpha to what is behind it.
		if covers_samples {
			clear.a = 1.0;
		}

		if selection.is_none() {
			self.begin_timing();
		}

		if let (Some(skinner), Some((_, data_view, _))) = (self.frame_skinner.as_mut(), &self.data)
			&& skinner.needs_dispatch()
		{
			let skin_ts = self
				.timestamp_profiler
				.as_mut()
				.filter(|_| self.timing != Timing::Off && selection.is_none())
				.and_then(|p| p.compute_pass_timestamps("compute_skin"));
			skinner.record(
				&self.gpu,
				&self.shared,
				&mut encoder,
				&self.scratch.assets,
				data_view,
				self.data_gen,
				&self.scratch.morph_sums,
				skin_ts,
			);
		}

		// Compile and realize the declarative Render Graph when Modern Forward+ or HDR Post is active.
		let hdr_graph_plan =
			self.plan_modern_render_graph(use_forward_plus, use_hdr_post, smooths, [width, height]);

		let deformed = self.frame_skinner.as_ref().and_then(FrameSkinner::frame);

		// 1. Modern Forward+ pre-passes: GPU Clustered light culling + CSM/local shadow maps.
		let mut sun_layout = None;
		let forward_plus_bg = if use_forward_plus {
			let primary_view = &views[0];
			let lamps = &self.world.settings.punctual_lights[..];
			let lamps = self.sky.as_mut().map_or(lamps, |sky| sky.expose(lamps));
			let data_view = &self.data.as_ref().expect("data uploaded").1;
			let casters = FrameCasters {
				lists: self.scratch.caster_lists(),
				assets: &self.scratch.assets,
				morph_sums: self.scratch.morph_sums.group(&self.shared),
				deformed: deformed.as_ref(),
				marks: &self.scratch.marks,
				anew: !spares,
			};
			let profiler = if self.timing == Timing::Off {
				None
			} else {
				self.timestamp_profiler.as_mut()
			};

			let ml = self
				.modern_lighting
				.as_mut()
				.expect("modern lighting initialized");
			if effect.is_some() && self.shadow_config.enabled {
				sun_layout = Some(ml.group3_layout.clone());
			}
			let bg = ml.prepare_and_record(
				&self.gpu,
				&mut encoder,
				primary_view.view,
				primary_view.projection,
				primary_view.viewport,
				lamps,
				&self.shadow_config,
				&self.shadow_plan,
				data_view,
				casters,
				phase,
				profiler,
			);
			Some(bg)
		} else {
			None
		};

		let globals = active_globals_bg(
			self.cached_globals_bg.as_ref(),
			self.cached_mv_globals_bg.as_ref(),
			self.cached_occ_bg.as_ref(),
			target.occlusion.is_some(),
			multiview_mask.is_some(),
		);
		let background = matches!(target.background, Background::Camera(_))
			.then(|| self.cached_bg.as_ref().map(|(_, _, bg)| bg))
			.flatten();
		let sky_drawn = self.sky.is_some()
			&& matches!(target.background, Background::Scene)
			&& self.world.settings.backdrop == Backdrop::Sky;
		let sky = sky_drawn.then(|| {
			let shared = self.shared.sky(&self.gpu);
			let pipeline = self
				.shared
				.sky_pipeline(self.gpu.device(), &pipelines, shared);
			(pipeline, &shared.background)
		});

		let prepared_marks = if has_marks {
			let depth_read = match (&effect, &over_time) {
				(Some(pass), _) => pass.depth(),
				(None, Some(_)) => self.over_time.as_ref().map(OverTime::depth),
				(None, None) => self
					.attachments
					.as_ref()
					.and_then(|attachments| attachments.depth_read.as_ref()),
			};
			let marks_color_samples = if needs_depth_read && samples > 1 && !has_blended_draws {
				1
			} else {
				samples
			};
			self.marks.as_mut().and_then(|marks| {
				marks.prepare_draw(
					&self.gpu,
					&self.shared,
					scene_format,
					marks_color_samples,
					samples,
					use_stencil,
					depth_read,
				)
			})
		} else {
			None
		};

		let frame = FramePass {
			views: drawn_views,
			pipelines: &pipelines,
			reflection_pipelines: reflection_pipelines.as_deref(),
			outlines,
			knockout_solid,
			knockout_discard,
			globals,
			forward_plus: forward_plus_bg,
			sun_layout: sun_layout.as_ref(),
			background,
			sky,
			clouds: (effect.is_some() && self.sky.is_some())
				.then(|| &self.shared.sky(&self.gpu).cloud_map),
			assets: &self.scratch.assets,
			draws: &self.scratch.draws,
			deformed: deformed.as_ref(),
			clear,
			shadow_count,
			use_stencil,
			occluded,
			smooths,
			depth_first: contact.as_ref().and(self.depth_first.as_ref()),
			marks: prepared_marks,
		};

		if let (Some((settings, depth)), Some(over_time), Some(contacts), Some(depth_first)) = (
			&contact,
			&over_time,
			&mut self.contact_shade,
			frame.depth_first,
		) {
			let view = &drawn_views[0];
			let mut profiler = self
				.timestamp_profiler
				.as_mut()
				.filter(|_| self.timing != Timing::Off);
			let timestamps = profiler
				.as_deref_mut()
				.and_then(|profiler| profiler.render_pass_timestamps("depth_first"));
			depth_first.record(
				&mut encoder,
				&frame,
				0,
				&self.instances,
				self.scratch.morph_sums.group(&self.shared),
				depth,
				timestamps,
			);
			contacts.record(
				&self.gpu,
				&mut encoder,
				view,
				over_time,
				*settings,
				light_toward(&light, &view.view.inverse()),
				depth,
				profiler,
			);
		}

		let scene_profiler_active = self.timing != Timing::Off && selection.is_none();

		match target.color {
			TargetColor::View(view) => {
				let output =
					hdr_graph_plan
						.as_ref()
						.map_or(shown.as_ref().unwrap_or(view), |plan| {
							self.rdg_pool.view(
								plan.slot_to_pool[plan.compiled.resource_slots[&plan.hdr_res]],
							)
						});

				let mut drawn = Drawn {
					picture: output,
					depth: None,
					water: None,
					globals,
					moved: &self.scratch.moved,
					assets: &self.scratch.assets,
					morph_sums: self.scratch.morph_sums.group(&self.shared),
					deformed: deformed.as_ref(),
					exposure,
					is_new,
					anew: !spares,
				};

				if let Some(surface) = &mut effect {
					let profiler = self
						.timestamp_profiler
						.as_mut()
						.filter(|_| self.timing != Timing::Off);
					surface.record(
						&self.gpu,
						&mut encoder,
						&frame,
						&self.instances,
						&self.shadows,
						self.scratch.morph_sums.group(&self.shared),
						output,
						light,
						use_hdr_post,
						profiler,
					);
					drawn.depth = surface.depth().cloned();
					drawn.water = Some(surface.shore()[0]);
					drawn.is_new |= surface.is_new();
				} else {
					let stored = over_time.as_ref().and(self.over_time.as_ref());
					let stored = stored.map(|over_time| {
						let depth = over_time.depth().clone();
						Attachments {
							key: (width, height, scene_format, 1, false, 1, true, false),
							color: None,
							depth_read: Some(depth.clone()),
							depth,
							store_depth: true,
						}
					});
					let profiler = self
						.timestamp_profiler
						.as_mut()
						.filter(|_| scene_profiler_active);
					record_pass_inner(
						stored
							.as_ref()
							.or(self.attachments.as_ref())
							.expect("attachments prepared"),
						&self.instances,
						&self.shadows,
						self.scratch.morph_sums.group(&self.shared),
						&mut encoder,
						output,
						0..views.len(),
						&frame,
						"scene_main",
						profiler,
					);
				}

				let mut picture = output;
				let mut profiler = self
					.timestamp_profiler
					.as_mut()
					.filter(|_| self.timing != Timing::Off);

				if let Some((frame, mixes)) = over_time.as_ref().zip(self.over_time.as_mut()) {
					let profiler = profiler.as_deref_mut();
					picture = mixes.mix(&self.gpu, &mut encoder, frame, &drawn, profiler);
				}

				if let Some(surface) = effect.filter(|_| over_time.is_some()) {
					surface.smoothed(picture);
				}

				if let Some(adapting) = self.adapting.as_mut().filter(|_| metered.is_some()) {
					let settles = follows_cut && (rehearses || use_hdr_post);
					let profiler = profiler.as_deref_mut();
					adapting.look(&self.gpu, &mut encoder, picture, settles, profiler);

					if let Some(post) = self.hdr_post.as_ref().filter(|_| settles && use_hdr_post) {
						post.expose(&mut encoder, adapting.exposure());
					}

					if shown.is_some() {
						adapting.show(&self.gpu, &mut encoder, view);
					}

					if !rehearses {
						adapting.finish(&views[0]);
					}
				}

				if let Some(plan) = hdr_graph_plan {
					let post = self.hdr_post.as_mut().expect("hdr post initialized");
					let config = &self.world.settings.post_process;
					let (size, dt) = ([width, height], self.last_dt);
					let is_exposed = metered.is_some();

					if is_seen {
						post.execute(
							&self.gpu,
							&mut encoder,
							&self.rdg_pool,
							&plan.compiled,
							&plan.slot_to_pool,
							picture,
							&plan.bloom_res,
							size,
							view,
							target.format,
							exposure,
							dt,
							config,
							is_exposed,
							profiler,
						);
					} else {
						post.meter(
							&self.gpu,
							&mut encoder,
							picture,
							size,
							dt,
							config,
							is_exposed,
							profiler,
						);
					}
				}
			}
			TargetColor::Layers(layers) => {
				let mut profiler = self
					.timestamp_profiler
					.as_mut()
					.filter(|_| scene_profiler_active);
				for (index, view) in layers.iter().enumerate() {
					let pass_profiler = if index == 0 {
						profiler.as_deref_mut()
					} else {
						None
					};
					record_pass_inner(
						self.attachments.as_ref().expect("attachments prepared"),
						&self.instances,
						&self.shadows,
						self.scratch.morph_sums.group(&self.shared),
						&mut encoder,
						view,
						index..index + 1,
						&frame,
						"scene_main",
						pass_profiler,
					);
				}
			}
			TargetColor::Multiview { color, .. } => {
				let scene_ts = self
					.timestamp_profiler
					.as_mut()
					.filter(|_| scene_profiler_active)
					.and_then(|p| p.render_pass_timestamps("scene_main"));
				record_multiview_pass_inner(
					self.attachments.as_ref(),
					&self.instances,
					&self.shadows,
					self.scratch.morph_sums.group(&self.shared),
					&mut encoder,
					color,
					external_mv_depth,
					multiview_mask,
					&frame,
					scene_ts,
				);
			}
		}

		// A capture fills a texture. Counting it as the first displayed frame
		// would let the first real frame draw before its shadows are ready.
		if selection.is_some() {
			self.gpu.queue().submit([encoder.finish()]);

			return Ok(self.stats);
		}

		self.submit(encoder);

		if self.over_time.as_ref().is_some_and(OverTime::is_settling) {
			self.world.ask_for_frame();
		}

		if self.adapting.as_ref().is_some_and(Adapting::is_settling) {
			self.world.linger();
		}

		let instances = self
			.scratch
			.draws
			.iter()
			.map(|draw| draw.instances.len() as u32)
			.sum();
		let [(draws, triangles), (kept_draws, kept_triangles)] =
			self.scratch.caster_lists().map(CasterList::totals);
		let (shadow_draws, shadow_triangles) = (draws + kept_draws, triangles + kept_triangles);
		let lighting = self.modern_lighting.as_ref().filter(|_| use_forward_plus);
		let shadow_maps = lighting.map_or(0, ModernLightingState::maps_drawn);
		let unfinished = if self.awaits_shadow_maps() {
			instances
		} else {
			self.waiting
		};
		let waiting = self.world.loading() + unfinished;
		self.stats = FrameStats {
			draws: self.scratch.draws.len() as u32,
			instances,
			triangles: self
				.scratch
				.draws
				.iter()
				.map(|draw| u64::from(draw.index_count / 3) * draw.instances.len() as u64)
				.sum(),
			culled: self.scratch.culled,
			waiting,
			shadows: shadow_count,
			outlines: outline_count,
			shadow_draws,
			shadow_triangles,
			shadow_maps,
			unreadable_textures: self
				.scratch
				.assets
				.iter()
				.map(|asset| asset.unreadable_textures)
				.sum(),
		};
		Ok(self.stats)
	}

	/// Prepares live batched GPU compute skinning jobs for 8-bone meshes and cached
	/// still frames when compute shaders are supported in an unstyled PBR scene.
	fn prepare_compute_skin(&mut self, mode: SkinMode, changed: bool, spares: bool) {
		if mode == SkinMode::VertexOnly {
			if let Some(skinner) = self.frame_skinner.as_mut() {
				skinner.clear();
			}

			return;
		}

		let has_skinned = self
			.scratch
			.draws
			.iter()
			.any(|draw| draw.variant.skinned && draw.skin_offset.is_some())
			|| self
				.scratch
				.casters
				.casters()
				.iter()
				.any(|caster| caster.skin_offset.is_some());

		if !has_skinned {
			if let Some(skinner) = self.frame_skinner.as_mut() {
				skinner.clear();
			}

			return;
		}

		let Some(skinner) = self.frame_skinner.get_or_init(&self.gpu) else {
			return;
		};
		let scratch = &self.scratch;
		skinner.prepare(
			&self.gpu,
			&scratch.assets,
			&scratch.draws,
			|idx| scratch.instance_record_at(idx),
			&scratch.casters,
			&scratch.moved,
			mode == SkinMode::PreferCompute,
			changed,
			spares,
		);
	}

	/// Plans this frame's shadow maps around its first view; none where the
	/// scene or the device has no shadow maps.
	fn plan_shadows(&mut self, views: &[ViewParams]) {
		let settings = &self.world.settings;
		self.shadow_plan.update(
			views,
			light_toward(&self.light(), &views[0].view.inverse()),
			&settings.punctual_lights,
			&self.shadow_config,
		);
	}

	fn views(&self, target: &RenderTarget<'_>) -> Result<([ViewParams; MAX_VIEWS], usize), Error> {
		if target.views.len() > MAX_VIEWS {
			return Err(Error::Target("a target has more views than the limit"));
		}

		let placeholder = ViewParams {
			view: Mat4::IDENTITY,
			projection: Mat4::IDENTITY,
			viewport: [0.0; 4],
		};
		let mut out = [placeholder; MAX_VIEWS];

		if !target.views.is_empty() {
			out[..target.views.len()].copy_from_slice(target.views);

			return Ok((out, target.views.len()));
		}

		let [width, height] = target.size;
		let (view, projection) = self.world.camera.matrices(width as f32 / height as f32);
		out[0] = ViewParams {
			view,
			projection,
			viewport: [0.0, 0.0, width as f32, height as f32],
		};
		Ok((out, 1))
	}
}

impl Renderer {
	/// Uploads this frame's joint matrices and morph weights.
	fn upload_data(&mut self) {
		// Most scenes put nothing in it, and then it holds what no draw reads.
		if self.scratch.texels.len() == 1 && self.data.is_some() {
			return;
		}

		let rows = (self.scratch.texels.len() as u32)
			.div_ceil(DATA_WIDTH)
			.max(1);
		self.scratch
			.texels
			.resize((rows * DATA_WIDTH) as usize, [0.0; 4]);
		let replace = self
			.data
			.as_ref()
			.is_none_or(|(_, _, capacity)| *capacity < rows);

		if replace {
			let capacity = rows.next_power_of_two();
			let texture = self.gpu.device().create_texture(&wgpu::TextureDescriptor {
				label: Some("leptoskit_3d frame data"),
				size: wgpu::Extent3d {
					width: DATA_WIDTH,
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
			let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
			self.data = Some((texture, view, capacity));
			self.data_gen = self.data_gen.wrapping_add(1);
		}

		if let Some((texture, ..)) = &self.data {
			self.gpu.queue().write_texture(
				texture.as_image_copy(),
				bytemuck::cast_slice(&self.scratch.texels),
				wgpu::TexelCopyBufferLayout {
					offset: 0,
					bytes_per_row: Some(DATA_WIDTH * 16),
					rows_per_image: None,
				},
				wgpu::Extent3d {
					width: DATA_WIDTH,
					height: rows,
					depth_or_array_layers: 1,
				},
			);
		}
	}

	fn upload_shadows(&mut self) -> u32 {
		self.shadows.upload(
			self.gpu.device(),
			self.gpu.queue(),
			bytemuck::cast_slice(&self.scratch.shadow_records),
		);
		self.scratch.shadow_records.len() as u32
	}

	/// Keeps the sky in step with the scene's setting.
	fn update_sky(&mut self, encoder: &mut wgpu::CommandEncoder) {
		let Some(wanted) = &self.world.settings.sky else {
			if self.sky.take().is_some() {
				self.probes = None;
				self.lit_air = None;
				self.data_gen = self.data_gen.wrapping_add(1);
			}

			return;
		};

		if self.sky.is_none() {
			let shared = self.shared.sky(&self.gpu);
			self.sky = Some(SceneSky::new(self.gpu.device(), shared, wanted));
			self.data_gen = self.data_gen.wrapping_add(1);
		}

		let mut wanted = *wanted;
		// A style's light is flat, and has no use for probes.
		let probes = self.world.light_probes.clone();
		let probes = probes.filter(|_| !has_style(&self.world));

		if probes.is_some() {
			// They know what comes from below.
			wanted.ground = [0.0; 3];
		}

		if let Some(sky) = &mut self.sky {
			sky.update(self.gpu.queue(), encoder, &wanted, self.frames);
		}

		self.update_probes(probes.as_ref());
	}

	/// Keeps the probes in step with those that are `wanted`, and with the sky.
	fn update_probes(&mut self, wanted: Option<&Arc<LightProbes>>) {
		let shown = self.probes.as_ref().map(|probes| &probes.source);

		if shown.map(Arc::as_ptr) != wanted.map(Arc::as_ptr) {
			let (device, queue) = (self.gpu.device(), self.gpu.queue());
			self.probes = wanted.map(|probes| SceneProbes::new(device, queue, probes));
			let lights_haze = self.gpu.capabilities().supports_compute;
			self.lit_air = match (&self.probes, &self.sky) {
				(Some(probes), Some(sky)) if lights_haze => {
					let sampler = &self.shared.linear_sampler;
					let air = LitAir::new(device, sampler, &self.globals, sky.air(), probes);
					Some(air)
				}
				_ => None,
			};
			self.data_gen = self.data_gen.wrapping_add(1);
		}

		if let (Some(probes), Some(sky)) = (&mut self.probes, &self.world.settings.sky) {
			probes.update(self.gpu.queue(), sky);
		}
	}

	/// The directional light and the ambient strength: the sky's, while there
	/// is one.
	fn light(&self) -> crate::protocol::Light {
		let light = self.world.settings.light;

		let Some(SceneSky { light: sky, .. }) = &self.sky else {
			return light;
		};

		crate::protocol::Light {
			direction: (-sky.toward_sun).to_array(),
			color: sky.sun.to_array(),
			intensity: 1.0,
			ambient: sky.strength,
			camera_space: false,
			..light
		}
	}

	/// What the finished picture is multiplied by. With a sky, its light has
	/// been already.
	fn exposure(&self) -> f32 {
		if self.sky.is_some() {
			1.0
		} else {
			self.world.settings.exposure
		}
	}

	fn write_globals(
		&self,
		target: &RenderTarget<'_>,
		views: &[ViewParams],
		scene_format: wgpu::TextureFormat,
		is_hdr: bool,
		shore: Option<[f32; 2]>,
		phase: f32,
	) -> GlobalsUniform {
		let settings = &self.world.settings;
		let light = self.light();
		let sky = self.sky.as_ref().map(|sky| &sky.light);
		let sh = if let Some(probe) = &settings.environment_probe {
			let unit = sky.map_or(1.0, SkyLight::per_nit);
			probe_to_sh_uniforms(&EnvironmentProbe {
				intensity: probe.intensity * unit,
				..*probe
			})
		} else if let Some(sky) = sky {
			sky.irradiance
		} else if let Some(env) = &self.environment {
			env.irradiance
		} else {
			self.shared.irradiance
		};

		let env_last_mip = match &self.environment {
			Some(env) if sky.is_none() => env.mips.saturating_sub(1),
			_ => crate::environment::MIPS - 1,
		} as f32;
		let sky_uniform = sky.map(SkyLight::drawn).unwrap_or_default();
		let air = sky.map_or([0.0, 1.0, 0.0, 0.0], SkyLight::air);
		let probes = self
			.probes
			.as_ref()
			.map(|probes| probes.uniform)
			.unwrap_or_default();
		let encode_param = if is_hdr {
			-1.0
		} else if scene_format.is_srgb() {
			0.0
		} else {
			1.0
		};

		let (occlusion_x, occlusion_y, occlusion_params, occluding) = match &target.occlusion {
			Some(occlusion) => (
				row(&occlusion.transform, 0),
				row(&occlusion.transform, 1),
				[occlusion.scale, occlusion.tolerance],
				1.0,
			),
			None => ([0.0; 4], [0.0; 4], [0.0; 2], 0.0),
		};

		let mut bytes = [0_u8; GLOBALS_STRIDE as usize * MAX_VIEWS];

		for (index, view) in views.iter().enumerate() {
			let view_inverse = view.view.inverse();
			let camera = view_inverse.w_axis;
			let toward = light_toward(&light, &view_inverse);
			let uniform = GlobalsUniform {
				view_projection: (view.projection * view.view).to_cols_array_2d(),
				view: view.view.to_cols_array_2d(),
				camera: camera.to_array(),
				light_direction: [toward.x, toward.y, toward.z, light.intensity],
				light_color: [
					light.color[0],
					light.color[1],
					light.color[2],
					light.ambient,
				],
				sh,
				params: [self.exposure(), encode_param, occluding, env_last_mip],
				viewport: view.viewport,
				occlusion_x,
				occlusion_y,
				occlusion_params,
				// An inverted range leaves every height dry.
				shore: shore.unwrap_or([1., 0.]),
				style: style_uniform(&settings.style, self.world.time, view),
				sky: sky_uniform,
				air,
				sky_rays: sky_rays(view, &view_inverse),
				pattern: phase,
				clear_air: sky.map_or(0.0, SkyLight::clear_air),
				lit_air_layer: LitAir::layer(air[2]),
				_padding: 0.0,
				lit_air: match &self.lit_air {
					Some(_) => LitAir::place(index, view.viewport),
					None => [0.0; 4],
				},
				probes,
			};

			let start = index * GLOBALS_STRIDE as usize;
			bytes[start..start + size_of::<GlobalsUniform>()]
				.copy_from_slice(bytemuck::bytes_of(&uniform));
		}

		let byte_len = GLOBALS_STRIDE as usize * views.len();
		self.gpu
			.queue()
			.write_buffer(&self.globals, 0, &bytes[..byte_len]);
		*bytemuck::from_bytes(&bytes[..size_of::<GlobalsUniform>()])
	}

	#[allow(clippy::too_many_arguments)]
	fn prepare_attachments(
		&mut self,
		width: u32,
		height: u32,
		format: wgpu::TextureFormat,
		samples: u32,
		stencil: bool,
		array_layers: u32,
		needs_depth_read: bool,
		needs_msaa_color_store: bool,
	) {
		let key = (
			width,
			height,
			format,
			samples,
			stencil,
			array_layers,
			needs_depth_read,
			needs_msaa_color_store,
		);

		if self
			.attachments
			.as_ref()
			.is_some_and(|attachments| attachments.key == key)
		{
			return;
		}
		let device = self.gpu.device();
		let view_dim = if array_layers > 1 {
			Some(wgpu::TextureViewDimension::D2Array)
		} else {
			Some(wgpu::TextureViewDimension::D2)
		};
		// A pass clears both and keeps neither, so a tile-based GPU never needs
		// memory for them. When MSAA resolves before marks (`!needs_msaa_color_store`),
		// MSAA color stays transient (zero 26 MB DRAM spill on Apple Silicon).
		let color_usage =
			if !needs_msaa_color_store && array_layers == 1 && cfg!(not(target_arch = "wasm32")) {
				wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TRANSIENT_ATTACHMENT
			} else {
				wgpu::TextureUsages::RENDER_ATTACHMENT
			};
		let depth_usage = if needs_depth_read {
			wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING
		} else if array_layers == 1 && cfg!(not(target_arch = "wasm32")) {
			wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TRANSIENT_ATTACHMENT
		} else {
			wgpu::TextureUsages::RENDER_ATTACHMENT
		};

		let make_texture = |label, format, usage| {
			device.create_texture(&wgpu::TextureDescriptor {
				label: Some(label),
				size: wgpu::Extent3d {
					width,
					height,
					depth_or_array_layers: array_layers,
				},
				mip_level_count: 1,
				sample_count: samples,
				dimension: wgpu::TextureDimension::D2,
				format,
				usage,
				view_formats: &[],
			})
		};
		let depth_format = if stencil {
			DEPTH_STENCIL_FORMAT
		} else {
			DEPTH_FORMAT
		};
		let depth_tex = make_texture("leptoskit_3d depth", depth_format, depth_usage);
		let depth = depth_tex.create_view(&wgpu::TextureViewDescriptor {
			dimension: view_dim,
			..wgpu::TextureViewDescriptor::default()
		});
		let depth_read = needs_depth_read.then(|| {
			depth_tex.create_view(&wgpu::TextureViewDescriptor {
				dimension: view_dim,
				aspect: wgpu::TextureAspect::DepthOnly,
				..wgpu::TextureViewDescriptor::default()
			})
		});
		let color = (samples > 1).then(|| {
			make_texture("leptoskit_3d samples", format, color_usage).create_view(
				&wgpu::TextureViewDescriptor {
					dimension: view_dim,
					..wgpu::TextureViewDescriptor::default()
				},
			)
		});

		self.attachments = Some(Attachments {
			key,
			store_depth: needs_depth_read,
			color,
			depth,
			depth_read,
		});
	}

	fn create_globals_bind_group(
		&self,
		occlusion: &wgpu::TextureView,
		multiview: bool,
	) -> wgpu::BindGroup {
		let data = &self.data.as_ref().expect("the data texture was uploaded").1;
		let env_view = match (&self.sky, &self.environment) {
			(Some(sky), _) => sky.environment(),
			(None, Some(env)) => &env.cubemap_view,
			(None, None) => &self.shared.environment,
		};
		// Only a sky has haze, so without one any texture will do.
		let air_view = self
			.sky
			.as_ref()
			.map_or(&self.shared.no_probes.light, SceneSky::air);
		let air_view = self.lit_air.as_ref().map_or(air_view, |air| &air.view);
		let no_probes = &self.shared.no_probes;
		let (probe_index, probe_light) = self
			.probes
			.as_ref()
			.map_or((&no_probes.index, &no_probes.light), |probes| {
				(&probes.index, &probes.light)
			});
		let (layout, size) = if multiview {
			(
				&self.shared.multiview(self.gpu.device()).globals_layout,
				GLOBALS_STRIDE * 2,
			)
		} else {
			(
				&self.shared.globals_layout,
				size_of::<GlobalsUniform>() as u64,
			)
		};

		self.gpu
			.device()
			.create_bind_group(&wgpu::BindGroupDescriptor {
				label: Some("leptoskit_3d globals"),
				layout,
				entries: &[
					wgpu::BindGroupEntry {
						binding: 0,
						resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
							buffer: &self.globals,
							offset: 0,
							size: wgpu::BufferSize::new(size),
						}),
					},
					wgpu::BindGroupEntry {
						binding: 1,
						resource: wgpu::BindingResource::TextureView(env_view),
					},
					wgpu::BindGroupEntry {
						binding: 2,
						resource: wgpu::BindingResource::Sampler(&self.shared.linear_sampler),
					},
					wgpu::BindGroupEntry {
						binding: 3,
						resource: wgpu::BindingResource::TextureView(data),
					},
					wgpu::BindGroupEntry {
						binding: 4,
						resource: wgpu::BindingResource::TextureView(occlusion),
					},
					wgpu::BindGroupEntry {
						binding: 5,
						resource: wgpu::BindingResource::TextureView(air_view),
					},
					wgpu::BindGroupEntry {
						binding: 6,
						resource: wgpu::BindingResource::TextureView(probe_index),
					},
					wgpu::BindGroupEntry {
						binding: 7,
						resource: wgpu::BindingResource::TextureView(probe_light),
					},
				],
			})
	}

	fn ensure_globals_bind_group(&mut self, occlusion: Option<&Occlusion<'_>>, multiview: bool) {
		if let Some(occ) = occlusion {
			let hit = self
				.cached_occ_bg
				.as_ref()
				.is_some_and(|(cached_gen, mv, view, _)| {
					*cached_gen == self.data_gen && *mv == multiview && view == occ.depth
				});

			if !hit {
				let bg = self.create_globals_bind_group(occ.depth, multiview);
				self.cached_occ_bg = Some((self.data_gen, multiview, occ.depth.clone(), bg));
			}

			return;
		}

		self.cached_occ_bg = None;
		let stale = if multiview {
			self.cached_mv_globals_bg
				.as_ref()
				.is_none_or(|(cached_gen, _)| *cached_gen != self.data_gen)
		} else {
			self.cached_globals_bg
				.as_ref()
				.is_none_or(|(cached_gen, _)| *cached_gen != self.data_gen)
		};

		if stale {
			let bg = self.create_globals_bind_group(&self.shared.no_occlusion, multiview);
			let entry = Some((self.data_gen, bg));

			if multiview {
				self.cached_mv_globals_bg = entry;
			} else {
				self.cached_globals_bg = entry;
			}
		}
	}

	fn ensure_background_bind_group(
		&mut self,
		target: &RenderTarget<'_>,
		scene_format: wgpu::TextureFormat,
		is_hdr: bool,
	) {
		let Background::Camera(image) = target.background else {
			self.cached_bg = None;

			return;
		};

		let (mode, first, second) = match image.planes {
			CameraPlanes::YCbCr { y, cbcr } => (1.0, y, cbcr),
			CameraPlanes::Rgba(rgba) => (0.0, rgba, rgba),
		};

		let uniform = BackgroundUniform {
			transform_x: row(&image.transform, 0),
			transform_y: row(&image.transform, 1),
			mode: [
				mode,
				if is_hdr || scene_format.is_srgb() {
					0.0
				} else {
					1.0
				},
				0.0,
				0.0,
			],
		};
		self.gpu
			.queue()
			.write_buffer(&self.background_uniform, 0, bytemuck::bytes_of(&uniform));

		let hit = self
			.cached_bg
			.as_ref()
			.is_some_and(|(a, b, _)| a == first && b == second);

		if !hit {
			let bg = self
				.gpu
				.device()
				.create_bind_group(&wgpu::BindGroupDescriptor {
					label: Some("leptoskit_3d background"),
					layout: &self.shared.background_layout,
					entries: &[
						wgpu::BindGroupEntry {
							binding: 0,
							resource: self.background_uniform.as_entire_binding(),
						},
						wgpu::BindGroupEntry {
							binding: 1,
							resource: wgpu::BindingResource::TextureView(first),
						},
						wgpu::BindGroupEntry {
							binding: 2,
							resource: wgpu::BindingResource::TextureView(second),
						},
						wgpu::BindGroupEntry {
							binding: 3,
							resource: wgpu::BindingResource::Sampler(&self.shared.linear_sampler),
						},
					],
				});
			self.cached_bg = Some((first.clone(), second.clone(), bg));
		}
	}

	/// Whether this frame can be mixed with the ones before it. A picture that
	/// something else shows through, or shares, has to be whole by itself.
	fn can_smooth_over_time(&self, target: &RenderTarget<'_>) -> bool {
		let settings = &self.world.settings;

		settings.post_process.anti_aliasing == crate::protocol::AntiAliasing::OverTime
			&& self.hides_all(target)
			&& target.occlusion.is_none()
			&& !uses_stencil(&self.world)
			&& is_whole(target)
	}

	/// How the picture is metered, if the scene's exposure follows the light and a
	/// frame can have that.
	fn metered(&self, target: &RenderTarget<'_>, use_hdr_post: bool) -> Option<Metered> {
		let settings = &self.world.settings;
		let can_adapt = matches!(target.color, TargetColor::View(_))
			&& is_whole(target)
			&& self.hides_all(target)
			&& !matches!(settings.style.shading, Shading::Print(_));
		let holds = if use_hdr_post {
			Holds::Light
		} else if target.format.is_srgb() {
			Holds::Shown
		} else {
			Holds::Encoded
		};

		settings
			.post_process
			.adaptation
			.filter(|_| can_adapt)
			.map(|settings| Metered {
				settings,
				exposure: self.exposure(),
				holds,
			})
	}

	/// Whether nothing tells yet how dark the next frame's place is, and the frame
	/// itself could only tell too late, since its picture comes with its tone curve.
	fn needs_rehearsal(&self, target: &RenderTarget<'_>) -> Result<bool, Error> {
		let use_hdr_post = self.wants_hdr_post(target);

		if use_hdr_post || self.metered(target, use_hdr_post).is_none() {
			return Ok(false);
		}

		let (views, _) = self.views(target)?;
		let adapting = self.adapting.as_ref();
		Ok(adapting.is_none_or(|adapting| adapting.is_cut(&views[0])))
	}

	/// Whether everything is drawn without the shadow maps that a thread is still on.
	fn awaits_shadow_maps(&self) -> bool {
		#[cfg(target_arch = "wasm32")]
		let is_pending = false;
		#[cfg(not(target_arch = "wasm32"))]
		let is_pending = self.pending_lighting.is_some();

		is_pending && self.world.settings.shadows.enabled
	}

	/// The scene's contact shadows, if a frame that sees it from `views` can have
	/// them. They look around in perspective, and go on from the frames before.
	fn contact_shadows(
		&self,
		target: &RenderTarget<'_>,
		views: &[ViewParams],
	) -> Option<ContactShadows> {
		let settings = &self.world.settings;
		let has_perspective = views[0].projection.w_axis.w == 0.0;
		let can_have_them = has_perspective
			&& matches!(settings.style.shading, Shading::Pbr)
			&& self.can_smooth_over_time(target)
			&& !self.awaits_shadow_maps();

		settings
			.post_process
			.contact_shadows
			.filter(|_| can_have_them)
	}

	/// Has this frame's meshes read contact shadows of its `size`, or none.
	fn prepare_contact_shadows(&mut self, are_drawn: bool, size: [u32; 2]) {
		let gpu = &self.gpu;
		let map = are_drawn.then(|| {
			let shade = self
				.contact_shade
				.get_or_insert_with(|| ContactShade::new(gpu, size));
			self.depth_first.get_or_insert_with(|| DepthFirst::new(gpu));
			shade.begin(gpu, size)
		});
		let is_over = map.is_none() && self.contact_shade.take().is_some();

		if is_over {
			self.depth_first = None;
		}

		if let Some(lighting) = self
			.modern_lighting
			.as_mut()
			.filter(|_| map.is_some() || is_over)
		{
			lighting.read_contacts(gpu.device(), map);
		}
	}

	/// Whether nothing behind the picture shows through its background.
	fn hides_all(&self, target: &RenderTarget<'_>) -> bool {
		let settings = &self.world.settings;

		match (target.background, settings.backdrop) {
			(Background::Color(color), _) | (Background::Scene, Backdrop::Color(color)) => {
				color[3] >= 1.0
			}
			(Background::Scene, Backdrop::Sky) => settings.sky.is_some(),
			(Background::Scene, Backdrop::Transparent | Backdrop::Camera)
			| (Background::Camera(_), _) => false,
		}
	}

	/// The colour the target clears to, premultiplied and encoded for its
	/// format.
	fn clear_color(
		&self,
		target: &RenderTarget<'_>,
		scene_format: wgpu::TextureFormat,
		is_hdr: bool,
	) -> wgpu::Color {
		let color = match target.background {
			Background::Color(color) => color,
			Background::Camera(_) => [0.0, 0.0, 0.0, 1.0],

			Background::Scene => match self.world.settings.backdrop {
				Backdrop::Color(color) => color,
				Backdrop::Transparent | Backdrop::Camera | Backdrop::Sky => [0.0; 4],
			},
		};

		let encode = |value: f32| {
			let value = value.clamp(0.0, 1.0);
			f64::from(if is_hdr || scene_format.is_srgb() {
				value
			} else {
				linear_to_srgb(value)
			})
		};
		let alpha = f64::from(color[3].clamp(0.0, 1.0));
		wgpu::Color {
			r: encode(color[0]) * alpha,
			g: encode(color[1]) * alpha,
			b: encode(color[2]) * alpha,
			a: alpha,
		}
	}

	/// Has the next frame start without the ones before it, where
	/// [`AntiAliasing::OverTime`](crate::AntiAliasing::OverTime) mixes them or an
	/// [`Adaptation`](crate::Adaptation) follows them. A camera that jumps far or
	/// turns away does so by itself, so this is for a cut between two views that lie
	/// close together.
	pub fn cut(&mut self) {
		if let Some(over_time) = &mut self.over_time {
			over_time.forget();
		}

		if let Some(adapting) = &mut self.adapting {
			adapting.cut();
		}
	}

	/// Draws the scene offscreen from its camera and reads it back as RGBA
	/// bytes, four per pixel, row by row, with premultiplied alpha.
	///
	/// With [`AntiAliasing::OverTime`](crate::AntiAliasing::OverTime) it draws as
	/// many frames as the finished picture takes. For a film, draw each frame with
	/// [`render`](Self::render) and read it with [`read_back`](Self::read_back).
	#[cfg(not(target_arch = "wasm32"))]
	pub fn render_to_rgba(&mut self, width: u32, height: u32) -> Result<Vec<u8>, Error> {
		self.draw_to_rgba(width, height, None)
	}

	#[cfg(not(target_arch = "wasm32"))]
	fn draw_to_rgba(
		&mut self,
		width: u32,
		height: u32,
		mut water: Option<&mut water::Water>,
	) -> Result<Vec<u8>, Error> {
		let size = [width, height];
		let kept = self.canvas.take().filter(|canvas| canvas.size() == size);
		let canvas = match kept {
			Some(canvas) => canvas,
			None => Canvas::new(self, size)?,
		};
		let format = wgpu::TextureFormat::Rgba8Unorm;
		let target = RenderTarget::new(&canvas.view, format, width, height);
		self.cut();
		self.still = Still::Unfinished;
		let mut drawn = self.render_frame(&target, Output::with(&mut water));

		for left in (0..over_time::PLACES).rev() {
			if drawn.is_err() || self.over_time.is_none() {
				break;
			}

			if left == 0 {
				self.still = Still::Finished;
			}

			drawn = self.render_frame(&target, Output::with(&mut water));
		}

		self.still = Still::No;
		drawn?;
		let pixels = self.read_back_from(&canvas.texture, &canvas.bytes)?;
		self.canvas = Some(canvas);
		Ok(pixels)
	}

	/// A texture to draw into and read back: `Rgba8Unorm`, `width` by
	/// `height`.
	pub fn offscreen(&self, width: u32, height: u32) -> Result<wgpu::Texture, Error> {
		let limit = self.gpu.device().limits().max_texture_dimension_2d;

		if width == 0 || height == 0 || width > limit || height > limit {
			return Err(Error::TooLarge {
				width,
				height,
				limit,
			});
		}

		Ok(self.gpu.device().create_texture(&wgpu::TextureDescriptor {
			label: Some("leptoskit_3d offscreen"),
			size: wgpu::Extent3d {
				width,
				height,
				depth_or_array_layers: 1,
			},
			mip_level_count: 1,
			sample_count: 1,
			dimension: wgpu::TextureDimension::D2,
			format: wgpu::TextureFormat::Rgba8Unorm,
			usage: wgpu::TextureUsages::RENDER_ATTACHMENT
				| wgpu::TextureUsages::COPY_SRC
				| wgpu::TextureUsages::TEXTURE_BINDING,
			view_formats: &[],
		}))
	}

	/// Reads an 8-bit RGBA or BGRA texture's first layer back as RGBA bytes.
	#[cfg(not(target_arch = "wasm32"))]
	pub fn read_back(&self, texture: &wgpu::Texture) -> Result<Vec<u8>, Error> {
		self.read_back_from(texture, &readback_buffer(self.gpu.device(), texture))
	}

	/// The same by way of `buffer`, which is of [`readback_buffer`]'s size.
	#[cfg(not(target_arch = "wasm32"))]
	fn read_back_from(
		&self,
		texture: &wgpu::Texture,
		buffer: &wgpu::Buffer,
	) -> Result<Vec<u8>, Error> {
		use wgpu::TextureFormat as F;

		let swap = match texture.format() {
			F::Rgba8Unorm | F::Rgba8UnormSrgb => false,
			F::Bgra8Unorm | F::Bgra8UnormSrgb => true,
			format => return Err(Error::UnsupportedFormat(format)),
		};

		let (width, height) = (texture.width(), texture.height());
		let device = self.gpu.device();
		let row = width as usize * 4;
		let padded = readback_row(texture);
		let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
			label: Some("leptoskit_3d readback"),
		});
		encoder.copy_texture_to_buffer(
			texture.as_image_copy(),
			wgpu::TexelCopyBufferInfo {
				buffer,
				layout: wgpu::TexelCopyBufferLayout {
					offset: 0,
					bytes_per_row: Some(padded),
					rows_per_image: None,
				},
			},
			wgpu::Extent3d {
				width,
				height,
				depth_or_array_layers: 1,
			},
		);

		self.gpu.queue().submit([encoder.finish()]);
		let (sender, receiver) = std::sync::mpsc::channel();
		buffer.map_async(wgpu::MapMode::Read, .., move |result| {
			let _ = sender.send(result);
		});
		device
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

		for line in mapped.chunks(padded as usize) {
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

	/// Whether the picture is drawn as light first, and gets its tone curve after.
	fn wants_hdr_post(&self, target: &RenderTarget<'_>) -> bool {
		let caps = self.gpu.capabilities();
		caps.is_modern()
			&& caps.supports_hdr_rgba16f_render
			&& caps.supports_compute
			&& self.world.settings.post_process.is_active()
			&& matches!(target.color, TargetColor::View(_))
	}

	fn prepare_modern_features(
		&mut self,
		target: &RenderTarget<'_>,
		views: &[ViewParams],
		is_multiview: bool,
		single_sample: bool,
	) -> (bool, bool) {
		let caps = self.gpu.capabilities();
		let can_forward_plus = caps.is_modern()
			&& caps.supports_compute
			&& caps.supports_storage_in_fragment
			&& !is_multiview;
		let want_hdr_post = self.wants_hdr_post(target);
		let format = if want_hdr_post {
			wgpu::TextureFormat::Rgba16Float
		} else {
			target.format
		};

		let samples = if single_sample || want_hdr_post && self.can_smooth_over_time(target) {
			1
		} else {
			self.gpu.samples(format, uses_stencil(&self.world))
		};

		self.shadow_config = self.world.settings.shadows;

		// A sky's own sun casts them, and the sky says how wide it is.
		if let Some(sky) = &self.world.settings.sky {
			let width = (sky.sun_radius * 2.0).to_degrees();
			self.shadow_config.sun_width = width.min(crate::sanitize::MAX_SHADOW_SUN_WIDTH);
		}

		let has_contact = want_hdr_post && self.contact_shadows(target, views).is_some();
		self.shadow_config.enabled = can_forward_plus
			&& self.shadow_config.enabled
			&& self.can_draw_shadow_maps(format, samples, has_contact);

		// Asked again, since a thread may be on the shadow maps only now.
		let want_forward_plus = can_forward_plus
			&& (!self.world.settings.punctual_lights.is_empty()
				|| self.shadow_config.enabled
				|| want_hdr_post && self.contact_shadows(target, views).is_some());

		if want_forward_plus && !self.modern_lighting_checked {
			self.modern_lighting_checked = true;
			self.modern_lighting = ModernLightingState::new(
				&self.gpu,
				&self.shared.morph_layout,
				&self.shared.material_layout,
				false,
			);
		}

		if want_hdr_post && !self.hdr_post_checked {
			self.hdr_post_checked = true;
			self.hdr_post = HdrPostProcessor::new(&self.gpu);
		}

		(
			want_forward_plus && self.modern_lighting.is_some(),
			want_hdr_post && self.hdr_post.is_some(),
		)
	}

	/// Whether shadow maps can be drawn, compiling what they need.
	///
	/// The first time an app does that it can take a second. A scene's first
	/// frame waits for it, and so does a still. A scene that is on screen
	/// already goes on as it was, and asks for frames until a thread is done.
	fn can_draw_shadow_maps(
		&mut self,
		format: wgpu::TextureFormat,
		samples: u32,
		contact: bool,
	) -> bool {
		if self
			.modern_lighting
			.as_ref()
			.is_some_and(ModernLightingState::draws_shadow_maps)
		{
			return true;
		}

		let gpu = self.gpu.clone();
		let stencil = uses_stencil(&self.world);
		let waits = cfg!(target_arch = "wasm32") || self.frames == 0 || self.still != Still::No;
		// A frame that waits knows best which ones it draws with.
		let meshes = if waits {
			Vec::new()
		} else {
			self.expected_meshes()
		};
		let compile = move || shadow_map_lighting(&gpu, format, samples, stencil, contact, &meshes);

		#[cfg(target_arch = "wasm32")]
		let lighting = compile();
		#[cfg(not(target_arch = "wasm32"))]
		let lighting = {
			let pending = self
				.pending_lighting
				.take()
				.unwrap_or_else(|| std::thread::spawn(compile));

			if !waits && !pending.is_finished() {
				self.pending_lighting = Some(pending);
				self.world.ask_for_frame();

				return false;
			}

			pending
				.join()
				.unwrap_or_else(|panic| std::panic::resume_unwind(panic))
		};

		self.modern_lighting = lighting;
		self.modern_lighting_checked = true;
		self.modern_lighting.is_some()
	}

	fn plan_modern_render_graph(
		&mut self,
		use_forward_plus: bool,
		use_hdr_post: bool,
		smooths: bool,
		size: [u32; 2],
	) -> Option<Arc<CachedHdrGraph>> {
		if !(use_forward_plus || use_hdr_post) {
			self.cached_graph = None;

			return None;
		}

		let post = &self.world.settings.post_process;
		let mut flags = 0_u16;

		for (enabled, bit) in [
			(use_forward_plus, GraphKey::FORWARD_PLUS),
			(
				!self.world.settings.punctual_lights.is_empty(),
				GraphKey::PUNCTUAL,
			),
			(self.shadow_config.enabled, GraphKey::SHADOWS),
			(use_hdr_post, GraphKey::HDR_POST),
			(self.contact_shade.is_some(), GraphKey::CONTACT),
			(smooths, GraphKey::SMOOTHS),
			(post.bloom.enabled, GraphKey::BLOOM),
			(post.auto_exposure.enabled, GraphKey::AUTO_EXPOSURE),
			(post.local_exposure.is_some(), GraphKey::LOCAL_EXPOSURE),
			(self.active_surface_marks() > 0, GraphKey::MARKS),
		] {
			if enabled {
				flags |= bit;
			}
		}

		let key = GraphKey {
			flags,
			size,
			bloom_mips: post.bloom.mip_count,
		};

		if let Some(cached) = &mut self.cached_graph
			&& cached.key == key
		{
			if let Some(hdr) = cached.hdr.as_mut() {
				self.rdg_pool
					.tick_cached(&mut Arc::make_mut(hdr).slot_to_pool);
			}

			self.last_profile.gpu_timings.clear();

			return cached.hdr.clone();
		}

		let hdr = self.compile_modern_render_graph(key);
		self.cached_graph = Some(CachedGraph {
			key,
			hdr: hdr.clone(),
		});
		hdr
	}

	/// Compiles and realizes the modern render graph for `key`, updating `last_profile`.
	fn compile_modern_render_graph(&mut self, key: GraphKey) -> Option<Arc<CachedHdrGraph>> {
		let mut graph = RenderGraph::new();

		if key.has(GraphKey::FORWARD_PLUS) && key.has(GraphKey::PUNCTUAL) {
			graph.add_pass("clustered_light_cull", PassKind::Compute, &[], &[], true);
		}

		if key.has(GraphKey::SHADOWS) {
			graph.add_pass("csm_shadows", PassKind::Render, &[], &[], true);
		}

		if !key.has(GraphKey::HDR_POST) {
			graph.add_pass("scene_forward_plus", PassKind::Render, &[], &[], true);

			if key.has(GraphKey::MARKS) {
				graph.add_pass("surface_marks", PassKind::Render, &[], &[], true);
			}

			let compiled = graph.compile().expect("internal render graph is acyclic");
			let logical_textures = compiled.logical_resource_count();
			let physical_textures = compiled.physical_texture_count();
			self.last_profile = FrameProfile {
				pass_names: compiled.pass_names,
				culled_passes: compiled.culled_passes,
				logical_textures,
				physical_textures,
				gpu_timings: Vec::new(),
			};

			return None;
		}

		let hdr_res = graph.declare_texture(
			"hdr_scene",
			TransientTextureDesc::render_target(
				key.size[0],
				key.size[1],
				wgpu::TextureFormat::Rgba16Float,
			),
		);

		if key.has(GraphKey::CONTACT) {
			graph.add_pass("depth_first", PassKind::Render, &[], &[], true);

			for name in contact_shadows::pass_names() {
				graph.add_pass(name, PassKind::Render, &[], &[], true);
			}
		}

		graph.add_pass("scene_hdr", PassKind::Render, &[], &[hdr_res], false);

		if key.has(GraphKey::MARKS) {
			graph.add_pass(
				"surface_marks",
				PassKind::Render,
				&[hdr_res],
				&[hdr_res],
				true,
			);
		}

		if key.has(GraphKey::SMOOTHS) {
			graph.add_pass("motion", PassKind::Render, &[], &[], true);
			graph.add_pass("over_time", PassKind::Render, &[hdr_res], &[hdr_res], true);
		}

		let post = &self.world.settings.post_process;
		let bloom_res = HdrPostProcessor::declare_graph_passes(&mut graph, hdr_res, key.size, post);
		let compiled = graph.compile().expect("internal render graph is acyclic");
		let slot_to_pool = self.rdg_pool.realize(self.gpu.device(), &compiled);

		self.last_profile = FrameProfile {
			pass_names: compiled.pass_names.clone(),
			culled_passes: compiled.culled_passes,
			logical_textures: compiled.logical_resource_count(),
			physical_textures: compiled.physical_texture_count(),
			gpu_timings: Vec::new(),
		};
		Some(Arc::new(CachedHdrGraph {
			compiled,
			slot_to_pool,
			hdr_res,
			bloom_res,
		}))
	}

	/// Captures a live structured diagnostic snapshot of this 3D renderer
	/// (render tier, frame draw/triangle stats, compiled render-graph passes,
	/// active lights/shadows/HDR state, camera position, and GPU capabilities)
	/// for `devtools` and MCP tooling.
	#[must_use]
	pub fn inspect_snapshot(&self) -> crate::world_systems::SceneInspectorSnapshot {
		let caps = self.gpu.capabilities();

		let tier = match caps.tier {
			leptoskit_gpu::RenderTier::Modern => "modern",
			leptoskit_gpu::RenderTier::Compat => "compat",
		};

		let (view_mat, _) = self.world.camera.matrices(1.0);
		let camera_position = view_mat.inverse().w_axis.truncate().to_array();
		crate::world_systems::SceneInspectorSnapshot {
			render_tier: tier,
			draws: self.stats.draws,
			instances: self.stats.instances,
			triangles: self.stats.triangles,
			node_count: self.world.nodes.len(),
			punctual_light_count: self.world.settings.punctual_lights.len(),
			shadows_enabled: self.world.settings.shadows.enabled,
			hdr_post_active: self.world.settings.post_process.is_active(),
			camera_position,
			render_graph_passes: self.last_profile.pass_names.clone(),
			supports_compute: caps.supports_compute,
			supports_multi_draw_indirect: caps.supports_multi_draw_indirect,
			supports_texture_binding_array: caps.supports_texture_binding_array,
			supports_timestamps: caps.supports_timestamps,
		}
	}
}

/// Whether one view fills the target.
fn is_whole(target: &RenderTarget<'_>) -> bool {
	let [width, height] = target.size;

	match target.views {
		[] => true,
		[view] => view.viewport == [0.0, 0.0, width as f32, height as f32],
		_ => false,
	}
}

/// Whether the scene's style draws with a stencil.
fn uses_stencil(world: &World) -> bool {
	matches!(
		world.settings.style.shading,
		Shading::Print(print) if print.knockout_width > 0.0
	)
}

/// The lighting of a scene with shadow maps. Its pipelines for `format`, and
/// those of them that draw `meshes`, are left where [`Shared`] keeps them.
fn shadow_map_lighting(
	gpu: &Gpu,
	format: wgpu::TextureFormat,
	samples: u32,
	stencil: bool,
	contact: bool,
	meshes: &[Variant],
) -> Option<ModernLightingState> {
	let shared = gpu.shared();
	let lighting =
		ModernLightingState::new(gpu, &shared.morph_layout, &shared.material_layout, true)?;
	let pipelines = shared.forward_plus_pipelines(
		gpu.device(),
		ForwardPlus {
			group3: lighting.group3_layout.clone(),
			shadows: true,
			contact,
			reflection: false,
		},
		format,
		samples,
		stencil,
	);

	for variant in meshes {
		shared.compile_mesh(gpu.device(), &pipelines, *variant);
	}

	Some(lighting)
}

fn active_globals_bg<'a>(
	cached_globals_bg: Option<&'a (u64, wgpu::BindGroup)>,
	cached_mv_globals_bg: Option<&'a (u64, wgpu::BindGroup)>,
	cached_occ_bg: Option<&'a (u64, bool, wgpu::TextureView, wgpu::BindGroup)>,
	occluded: bool,
	multiview: bool,
) -> &'a wgpu::BindGroup {
	if occluded {
		&cached_occ_bg
			.expect("occlusion globals bind group was prepared")
			.3
	} else if multiview {
		&cached_mv_globals_bg
			.expect("multiview globals bind group was prepared")
			.1
	} else {
		&cached_globals_bg
			.expect("globals bind group was prepared")
			.1
	}
}

#[allow(clippy::too_many_arguments)]
fn record_pass_inner(
	attachments: &Attachments,
	instances: &Growable,
	shadows: &Growable,
	morph_sums: &wgpu::BindGroup,
	encoder: &mut wgpu::CommandEncoder,
	view: &wgpu::TextureView,
	range: std::ops::Range<usize>,
	frame: &FramePass<'_>,
	pass_name: &str,
	mut profiler: Option<&mut GpuTimestampProfiler>,
) {
	let (color_view, resolve) = match &attachments.color {
		Some(msaa) => (msaa, Some(view)),
		None => (view, None),
	};
	// Marks read the scene's depth, so they end its pass: what blends over them
	// follows in a pass of its own.
	let marks = frame
		.marks
		.filter(|marks| marks.mode == crate::marks::MarksMode::Modern);
	// Marks on the resolved picture let the samples stay in tile memory. Only
	// blended meshes, which come after the marks, still need the samples.
	let marks_on_samples = marks.is_some_and(|marks| marks.color_samples > 1);
	let scene_resolve = resolve.filter(|_| !marks_on_samples);
	let timestamp_writes = profiler
		.as_deref_mut()
		.and_then(|profiler| profiler.render_pass_timestamps(pass_name));

	let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
		label: Some("leptoskit_3d"),
		color_attachments: &[Some(wgpu::RenderPassColorAttachment {
			view: color_view,
			depth_slice: None,
			resolve_target: scene_resolve,
			ops: wgpu::Operations {
				load: wgpu::LoadOp::Clear(frame.clear),
				store: store_if(scene_resolve.is_none()),
			},
		})],
		depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
			view: &attachments.depth,
			depth_ops: Some(wgpu::Operations {
				load: if frame.depth_first.is_some() {
					wgpu::LoadOp::Load
				} else {
					wgpu::LoadOp::Clear(FAR_DEPTH)
				},
				store: store_if(attachments.store_depth),
			}),
			stencil_ops: frame.use_stencil.then_some(wgpu::Operations {
				load: wgpu::LoadOp::Clear(0),
				store: wgpu::StoreOp::Discard,
			}),
		}),
		timestamp_writes,
		occlusion_query_set: None,
		multiview_mask: None,
	});

	for index in range.clone() {
		let [x, y, w, h] = frame.views[index].viewport;
		pass.set_viewport(x, y, w, h, 0.0, 1.0);

		if let Some(background) = frame.background {
			pass.set_pipeline(&frame.pipelines.background);
			pass.set_bind_group(0, background, &[]);
			pass.draw(0..3, 0..1);
		}

		let offset = (index as u64 * GLOBALS_STRIDE) as u32;
		pass.set_bind_group(0, frame.globals, &[offset]);
		record_view_draws_inner(
			instances,
			shadows,
			morph_sums,
			&mut pass,
			frame,
			frame.views[index].viewport,
			1 << index,
			marks.is_none(),
		);
	}

	drop(pass);

	let Some(marks) = marks else {
		return;
	};
	crate::marks::record_modern_marks_pass(
		encoder,
		if marks_on_samples { color_view } else { view },
		frame.globals,
		frame.views,
		range.clone(),
		&marks,
		profiler.and_then(|profiler| profiler.render_pass_timestamps("surface_marks")),
	);

	let has_blended = frame.draws.iter().any(|draw| {
		draw.variant.blend && range.clone().any(|view| draw.view_mask & 1 << view != 0)
	});

	// Samples that nothing blends over still have to be resolved.
	if has_blended || marks_on_samples {
		record_blended_pass(
			attachments,
			instances,
			morph_sums,
			encoder,
			color_view,
			resolve,
			range,
			frame,
		);
	}
}

fn store_if(is_kept: bool) -> wgpu::StoreOp {
	if is_kept {
		wgpu::StoreOp::Store
	} else {
		wgpu::StoreOp::Discard
	}
}

/// Draws the blended meshes over a scene that already has its surface marks.
#[allow(clippy::too_many_arguments)]
fn record_blended_pass(
	attachments: &Attachments,
	instances: &Growable,
	morph_sums: &wgpu::BindGroup,
	encoder: &mut wgpu::CommandEncoder,
	color: &wgpu::TextureView,
	resolve_target: Option<&wgpu::TextureView>,
	range: std::ops::Range<usize>,
	frame: &FramePass<'_>,
) {
	let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
		label: Some("leptoskit_3d blended"),
		color_attachments: &[Some(wgpu::RenderPassColorAttachment {
			view: color,
			depth_slice: None,
			resolve_target,
			ops: wgpu::Operations {
				load: wgpu::LoadOp::Load,
				store: store_if(resolve_target.is_none()),
			},
		})],
		depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
			view: &attachments.depth,
			depth_ops: Some(wgpu::Operations {
				load: wgpu::LoadOp::Load,
				store: store_if(attachments.store_depth),
			}),
			// Only knockouts read the stencil, and they are drawn already.
			stencil_ops: frame.use_stencil.then_some(wgpu::Operations {
				load: wgpu::LoadOp::Clear(0),
				store: wgpu::StoreOp::Discard,
			}),
		}),
		timestamp_writes: None,
		occlusion_query_set: None,
		multiview_mask: None,
	});

	for index in range {
		let [x, y, w, h] = frame.views[index].viewport;
		pass.set_viewport(x, y, w, h, 0.0, 1.0);
		let offset = (index as u64 * GLOBALS_STRIDE) as u32;
		pass.set_bind_group(0, frame.globals, &[offset]);
		let view_mask = 1_u8 << index;
		draw_meshes_inner(
			instances,
			morph_sums,
			&mut pass,
			frame.pipelines,
			frame.forward_plus,
			frame.assets,
			frame.draws,
			frame.deformed,
			false,
			|draw| draw.variant.blend && draw.view_mask & view_mask != 0,
		);
	}
}

#[allow(clippy::too_many_arguments)]
fn record_multiview_pass_inner(
	attachments: Option<&Attachments>,
	instances: &Growable,
	shadows: &Growable,
	morph_sums: &wgpu::BindGroup,
	encoder: &mut wgpu::CommandEncoder,
	color: &wgpu::TextureView,
	external_depth: Option<&wgpu::TextureView>,
	multiview_mask: Option<std::num::NonZeroU32>,
	frame: &FramePass<'_>,
	timestamp_writes: Option<wgpu::RenderPassTimestampWrites<'_>>,
) {
	let (color_view, resolve, depth_view, store_depth) = if let Some(ext_depth) = external_depth {
		(color, None, ext_depth, true)
	} else {
		let attachments = attachments.expect("multiview attachments were prepared");

		let (cv, res) = match &attachments.color {
			Some(msaa) => (msaa, Some(color)),
			None => (color, None),
		};

		(cv, res, &attachments.depth, false)
	};

	let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
		label: Some("leptoskit_3d multiview"),
		color_attachments: &[Some(wgpu::RenderPassColorAttachment {
			view: color_view,
			depth_slice: None,
			resolve_target: resolve,
			ops: wgpu::Operations {
				load: wgpu::LoadOp::Clear(frame.clear),
				store: if resolve.is_some() {
					wgpu::StoreOp::Discard
				} else {
					wgpu::StoreOp::Store
				},
			},
		})],
		depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
			view: depth_view,
			depth_ops: Some(wgpu::Operations {
				load: wgpu::LoadOp::Clear(FAR_DEPTH),
				store: if store_depth {
					wgpu::StoreOp::Store
				} else {
					wgpu::StoreOp::Discard
				},
			}),
			stencil_ops: frame.use_stencil.then_some(wgpu::Operations {
				load: wgpu::LoadOp::Clear(0),
				store: wgpu::StoreOp::Discard,
			}),
		}),
		timestamp_writes,
		occlusion_query_set: None,
		multiview_mask,
	});

	let [x, y, w, h] = frame.views[0].viewport;
	pass.set_viewport(x, y, w, h, 0.0, 1.0);

	if let Some(background) = frame.background {
		pass.set_pipeline(&frame.pipelines.background);
		pass.set_bind_group(0, background, &[]);
		pass.draw(0..3, 0..1);
	}

	pass.set_bind_group(0, frame.globals, &[]);
	record_view_draws_inner(
		instances,
		shadows,
		morph_sums,
		&mut pass,
		frame,
		frame.views[0].viewport,
		u8::MAX,
		true,
	);
}

#[allow(clippy::too_many_arguments)]
fn record_view_draws_inner<'a>(
	instances: &'a Growable,
	shadows: &'a Growable,
	morph_sums: &'a wgpu::BindGroup,
	pass: &mut wgpu::RenderPass<'a>,
	frame: &FramePass<'a>,
	[x, y, width, height]: [f32; 4],
	view_mask: u8,
	include_blended: bool,
) {
	draw_meshes_inner(
		instances,
		morph_sums,
		pass,
		frame.pipelines,
		frame.forward_plus,
		frame.assets,
		frame.draws,
		frame.deformed,
		frame.use_stencil,
		|draw| !draw.variant.blend && draw.view_mask & view_mask != 0,
	);

	// Behind the opaque meshes, so it is only shaded where they leave it.
	if let Some((pipeline, clouds)) = frame.sky {
		pass.set_viewport(x, y, width, height, FAR_DEPTH, FAR_DEPTH);
		pass.set_pipeline(pipeline);
		pass.set_bind_group(1, clouds, &[]);
		pass.draw(0..3, 0..1);
		pass.set_viewport(x, y, width, height, 0.0, 1.0);
	}

	// After the opaque meshes, so most of the hull fails the depth
	// test early, and before anything blended.
	if let Some(outlines) = frame.outlines {
		draw_outlines_inner(
			instances,
			morph_sums,
			pass,
			outlines,
			frame.assets,
			frame.draws,
			frame.use_stencil,
		);
	}

	if frame.shadow_count > 0
		&& let Some(buffer) = &shadows.buffer
	{
		pass.set_pipeline(&frame.pipelines.shadow);
		pass.set_vertex_buffer(0, buffer.slice(..));
		pass.draw(0..4, 0..frame.shadow_count);
	}

	// After the shadows, which it covers: the knockout writes no
	// depth, so a shadow drawn later would darken the paper.
	if frame.use_stencil {
		draw_knockout_inner(
			instances,
			morph_sums,
			pass,
			frame.knockout_solid,
			frame.knockout_discard,
			frame.occluded,
			frame.assets,
			frame.draws,
		);
	}

	if let Some(marks) = &frame.marks
		&& marks.mode == crate::marks::MarksMode::Compat
	{
		crate::marks::record_compat_marks(pass, marks);
	}

	if include_blended {
		draw_meshes_inner(
			instances,
			morph_sums,
			pass,
			frame.pipelines,
			frame.forward_plus,
			frame.assets,
			frame.draws,
			frame.deformed,
			false,
			|draw| draw.variant.blend && draw.view_mask & view_mask != 0,
		);
	}
}

#[allow(clippy::too_many_arguments)]
fn draw_meshes_inner<'a>(
	instances: &'a Growable,
	morph_sums: &'a wgpu::BindGroup,
	pass: &mut wgpu::RenderPass<'a>,
	pipelines: &'a Pipelines,
	forward_plus: Option<&'a wgpu::BindGroup>,
	assets: &'a [Arc<GpuAsset>],
	draws: &[Draw],
	deformed: Option<&'a DeformedFrame<'a>>,
	write_stencil: bool,
	include: impl Fn(&Draw) -> bool,
) {
	let Some(instances) = &instances.buffer else {
		return;
	};
	let mut current: Option<Variant> = None;
	let mut current_ref: Option<u8> = None;
	let mut current_mat: Option<(usize, usize)> = None;
	let mut current_asset: Option<usize> = None;
	let mut current_morphs: Option<(usize, MorphSource)> = None;
	let mut current_vb0: Option<(usize, u64)> = None;
	let mut current_vb1_deformed: Option<bool> = None;
	let mut current_skin: Option<(usize, u64)> = None;
	let mut group3_bound = false;

	for (draw_idx, draw) in draws.iter().enumerate() {
		if !include(draw) {
			continue;
		}

		let deformed_items = deformed.and_then(|frame| frame.draw_items(draw_idx));
		let mut variant = if deformed_items.is_some() {
			Variant {
				skinned: false,
				..draw.variant
			}
		} else {
			draw.variant
		};
		if pipelines.is_reflection()
			&& variant.varyings == crate::gpu::Varyings::CompactNormal
			&& !assets[draw.asset].materials[draw.material].needs_aniso
		{
			variant.varyings = crate::gpu::Varyings::Compact;
		}

		if current != Some(variant) {
			let Some(pipeline) = pipelines.mesh(variant) else {
				continue;
			};
			pass.set_pipeline(pipeline);
			current = Some(variant);
		}

		if !group3_bound && let Some(fp_bg) = forward_plus {
			pass.set_bind_group(3, fp_bg, &[]);
			group3_bound = true;
		}

		if write_stencil && current_ref != Some(draw.stencil_ref) {
			pass.set_stencil_reference(u32::from(draw.stencil_ref));
			current_ref = Some(draw.stencil_ref);
		}

		let asset = &assets[draw.asset];

		if current_mat != Some((draw.asset, draw.material)) {
			let material = &asset.materials[draw.material];
			let bind_group = material
				.ground
				.as_ref()
				.filter(|_| draw.variant.class.is_ground())
				.unwrap_or(&material.bind_group);
			pass.set_bind_group(1, bind_group, &[]);
			current_mat = Some((draw.asset, draw.material));
		}

		if current_morphs != Some((draw.asset, draw.morphs)) {
			pass.set_bind_group(2, asset.morphs(draw.morphs, morph_sums), &[]);
			current_morphs = Some((draw.asset, draw.morphs));
		}

		if current_asset != Some(draw.asset) {
			pass.set_index_buffer(asset.indices.slice(..), wgpu::IndexFormat::Uint32);
			current_asset = Some(draw.asset);
		}

		if let (Some(frame), Some(items)) = (deformed, deformed_items) {
			if current_vb1_deformed != Some(true) {
				pass.set_vertex_buffer(1, frame.instances_buf.slice(..));
				current_vb1_deformed = Some(true);
			}

			if current_vb0 != Some((usize::MAX, 0)) {
				pass.set_vertex_buffer(0, frame.cur_buf.slice(..));
				current_vb0 = Some((usize::MAX, 0));
			}

			let indices = draw.first_index..draw.first_index + draw.index_count;

			for &(base_vertex, deformed_inst) in items {
				pass.draw_indexed(
					indices.clone(),
					base_vertex as i32,
					deformed_inst..deformed_inst + 1,
				);
			}

			continue;
		}

		if current_vb1_deformed != Some(false) {
			pass.set_vertex_buffer(1, instances.slice(..));
			current_vb1_deformed = Some(false);
		}

		if current_vb0 != Some((draw.asset, draw.vertex_offset)) {
			pass.set_vertex_buffer(0, asset.vertices.slice(draw.vertex_offset..));
			current_vb0 = Some((draw.asset, draw.vertex_offset));
		}

		if let (Some(offset), Some(skin)) = (draw.skin_offset, &asset.skin)
			&& current_skin != Some((draw.asset, offset))
		{
			pass.set_vertex_buffer(2, skin.slice(offset..));
			current_skin = Some((draw.asset, offset));
		}

		pass.draw_indexed(
			draw.first_index..draw.first_index + draw.index_count,
			0,
			draw.instances.clone(),
		);
	}
}

fn draw_outlines_inner<'a>(
	instances: &'a Growable,
	morph_sums: &'a wgpu::BindGroup,
	pass: &mut wgpu::RenderPass<'a>,
	pipelines: &'a [wgpu::RenderPipeline; 4],
	assets: &'a [Arc<GpuAsset>],
	draws: &[Draw],
	write_stencil: bool,
) {
	let Some(instances) = &instances.buffer else {
		return;
	};
	let mut current: Option<(bool, bool)> = None;
	let mut current_ref: Option<u8> = None;
	let mut current_mat: Option<(usize, usize)> = None;
	let mut current_asset: Option<usize> = None;
	let mut current_morphs: Option<(usize, MorphSource)> = None;
	let mut current_vb0: Option<(usize, u64)> = None;
	let mut current_ink: Option<(usize, u64)> = None;

	let mut current_skin: Option<(usize, u64)> = None;
	let mut instances_bound = false;

	for draw in draws
		.iter()
		.filter(|draw| draw.outlined && !draw.variant.blend)
	{
		let key = (draw.variant.skinned, draw.variant.mirrored);

		if current != Some(key) {
			let slot = usize::from(key.0) + usize::from(key.1) * 2;
			pass.set_pipeline(&pipelines[slot]);
			current = Some(key);
		}

		if !instances_bound {
			pass.set_vertex_buffer(1, instances.slice(..));
			instances_bound = true;
		}

		if write_stencil && current_ref != Some(draw.stencil_ref) {
			pass.set_stencil_reference(u32::from(draw.stencil_ref));
			current_ref = Some(draw.stencil_ref);
		}

		let asset = &assets[draw.asset];

		if current_mat != Some((draw.asset, draw.material)) {
			pass.set_bind_group(1, &asset.materials[draw.material].bind_group, &[]);
			current_mat = Some((draw.asset, draw.material));
		}

		if current_morphs != Some((draw.asset, draw.morphs)) {
			pass.set_bind_group(2, asset.morphs(draw.morphs, morph_sums), &[]);
			current_morphs = Some((draw.asset, draw.morphs));
		}

		if current_asset != Some(draw.asset) {
			pass.set_index_buffer(asset.indices.slice(..), wgpu::IndexFormat::Uint32);
			current_asset = Some(draw.asset);
		}

		if current_vb0 != Some((draw.asset, draw.vertex_offset)) {
			pass.set_vertex_buffer(0, asset.vertices.slice(draw.vertex_offset..));
			current_vb0 = Some((draw.asset, draw.vertex_offset));
		}

		if current_ink != Some((draw.asset, draw.ink_offset)) {
			pass.set_vertex_buffer(2, asset.ink.slice(draw.ink_offset..));
			current_ink = Some((draw.asset, draw.ink_offset));
		}

		if let (Some(offset), Some(skin)) = (draw.skin_offset, &asset.skin)
			&& current_skin != Some((draw.asset, offset))
		{
			pass.set_vertex_buffer(3, skin.slice(offset..));
			current_skin = Some((draw.asset, offset));
		}

		pass.draw_indexed(
			draw.first_index..draw.first_index + draw.index_count,
			0,
			draw.instances.clone(),
		);
	}
}

#[allow(clippy::too_many_arguments)]
fn draw_knockout_inner<'a>(
	instances: &'a Growable,
	morph_sums: &'a wgpu::BindGroup,
	pass: &mut wgpu::RenderPass<'a>,
	solid: Option<&'a [wgpu::RenderPipeline; 6]>,
	discard: Option<&'a [wgpu::RenderPipeline; 6]>,
	occluded: bool,
	assets: &'a [Arc<GpuAsset>],
	draws: &[Draw],
) {
	let Some(instances) = &instances.buffer else {
		return;
	};
	let mut current_pipeline: Option<(bool, usize)> = None;
	let mut current_ref: Option<u8> = None;
	let mut current_mat: Option<(usize, usize)> = None;
	let mut current_asset: Option<usize> = None;
	let mut current_morphs: Option<(usize, MorphSource)> = None;
	let mut current_vb0: Option<(usize, u64)> = None;
	let mut current_normals: Option<(usize, bool, u64)> = None;

	let mut current_skin: Option<(usize, u64)> = None;
	let mut instances_bound = false;

	for draw in draws.iter().filter(|draw| !draw.variant.blend) {
		let Some(ko) = draw.knockout else {
			continue;
		};
		let use_discard = occluded || ko.masked;
		let cull_slot = if ko.open_edges {
			2
		} else {
			usize::from(draw.variant.mirrored)
		};

		let slot = cull_slot * 2 + usize::from(draw.variant.skinned);

		if current_pipeline != Some((use_discard, slot)) {
			let set = if use_discard { discard } else { solid };
			let Some(pipelines) = set else {
				continue;
			};
			pass.set_pipeline(&pipelines[slot]);
			current_pipeline = Some((use_discard, slot));
		}

		if !instances_bound {
			pass.set_vertex_buffer(1, instances.slice(..));

			instances_bound = true;
		}

		if current_ref != Some(draw.stencil_ref) {
			pass.set_stencil_reference(u32::from(draw.stencil_ref));
			current_ref = Some(draw.stencil_ref);
		}

		let asset = &assets[draw.asset];
		let normals = if ko.open_edges {
			asset.knockout.as_ref().unwrap_or(&asset.ink)
		} else {
			&asset.ink
		};

		if current_mat != Some((draw.asset, draw.material)) {
			pass.set_bind_group(1, &asset.materials[draw.material].bind_group, &[]);
			current_mat = Some((draw.asset, draw.material));
		}

		if current_morphs != Some((draw.asset, draw.morphs)) {
			pass.set_bind_group(2, asset.morphs(draw.morphs, morph_sums), &[]);
			current_morphs = Some((draw.asset, draw.morphs));
		}

		if current_asset != Some(draw.asset) {
			pass.set_index_buffer(asset.indices.slice(..), wgpu::IndexFormat::Uint32);
			current_asset = Some(draw.asset);
		}

		if current_vb0 != Some((draw.asset, draw.vertex_offset)) {
			pass.set_vertex_buffer(0, asset.vertices.slice(draw.vertex_offset..));
			current_vb0 = Some((draw.asset, draw.vertex_offset));
		}

		if current_normals != Some((draw.asset, ko.open_edges, draw.ink_offset)) {
			pass.set_vertex_buffer(2, normals.slice(draw.ink_offset..));
			current_normals = Some((draw.asset, ko.open_edges, draw.ink_offset));
		}

		if let (Some(offset), Some(skin)) = (draw.skin_offset, &asset.skin)
			&& current_skin != Some((draw.asset, offset))
		{
			pass.set_vertex_buffer(3, skin.slice(offset..));
			current_skin = Some((draw.asset, offset));
		}

		pass.draw_indexed(
			draw.first_index..draw.first_index + draw.index_count,
			0,
			draw.instances.clone(),
		);
	}
}

/// The glTF builders the integration tests use, for the tests below that
/// draw.
#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "../tests/support/fixture.rs"]
pub(crate) mod fixture;

#[cfg(all(test, not(target_arch = "wasm32")))]
mod spared_tests;

#[cfg(test)]
mod tests {
	use super::*;
	use crate::asset::Material;
	use crate::protocol::PartInk;
	use crate::protocol::Toon;
	use crate::world::Overrides;

	fn view(height: f32) -> ViewParams {
		ViewParams {
			view: Mat4::IDENTITY,
			projection: glam::camera::rh::proj::directx::perspective(0.8, 0.75, 0.1, 50.0),
			viewport: [0.0, 0.0, height * 0.75, height],
		}
	}

	#[test]
	fn the_default_style_packs_to_nothing_the_shader_reads() {
		let packed = style_uniform(&Style::default(), 12.5, &view(960.0));
		// Toon shading, hatching, the outline, and the inner line are all off.
		assert_eq!(packed.style, [0.0; 4]);
		assert_eq!(packed.shade[3], 0.0);
		assert_eq!(packed.ink, [0.0; 4]);
		assert_eq!(packed.ink_noise, [0.0; 4]);
		assert_eq!(packed.print_bands, [0.0; 4]);
		assert_eq!(packed.print_paper, [0.0; 4]);
	}

	#[test]
	fn print_style_packs_into_globals() {
		let style = Style {
			shading: Shading::Print(Print::default()),
			ink: None,
		};
		let packed = style_uniform(&style, 0.0, &view(1000.0));
		assert_eq!(packed.style[0], 2.0);
		assert_eq!(packed.ink[0], 0.0);
		assert_eq!(packed.ink[1], Print::default().fade_px[0]);
		assert_eq!(packed.ink[2], Print::default().fade_px[1]);
		assert!(
			packed.ink_noise[3] > 0.0,
			"pixel_size stays set without ink"
		);

		assert_eq!(
			packed.print_bands,
			[
				Print::default().t_lit,
				Print::default().t_deep,
				Print::default().t_cross,
				Print::default().rim,
			]
		);
		assert!((packed.print_paper[3] - Print::default().knockout_width).abs() < 1.0e-5);
	}

	#[test]
	fn styles_pack_into_each_views_globals() {
		let style = Style {
			shading: Shading::Toon(Toon {
				bands: 3,
				softness: 0.2,
				shade: [0.4, 0.3, 0.6],
				specular: 1.5,
				hatch: 0.5,
			}),
			ink: Some(Ink {
				width: 2.5,
				facing: 0.7,
				shade_weight: 1.0,
				wobble: 0.3,
				..Ink::default()
			}),
		};
		let tall = style_uniform(&style, 0.0, &view(1000.0));
		assert_eq!(tall.style, [1.0, 3.0, 0.2, 1.5]);
		assert_eq!(tall.shade, [0.4, 0.3, 0.6, 0.5]);
		// 2.5 thousandths of a 1000-pixel view.
		assert_eq!(tall.ink, [2.5, 0.7, 1.0, 0.3]);
		// Half the height, half the pixels: the line keeps its share of the
		// view on every density, and each eye of a stereo pair gets its own.
		let short = style_uniform(&style, 0.0, &view(500.0));
		assert_eq!(short.ink[0], 1.25);
		assert!((short.ink_noise[3] - 2.0 * tall.ink_noise[3]).abs() < 1.0e-9);

		// A pixel of a 1000-pixel view with a 0.8 rad field of view, at a
		// depth of 1, is 2 tan(0.4) / 1000 wide.
		let expected = 2.0 * 0.4_f32.tan() / 1000.0;
		assert!((tall.ink_noise[3] - expected).abs() < 1.0e-8, "{tall:?}");
	}

	#[test]
	fn the_boil_steps_at_its_rate_and_holds_between_steps() {
		assert_eq!(boil_step(10.0, 0.0), 0, "no boil holds still");
		assert_eq!(boil_step(0.99 / 8.0, 8.0), 0);
		assert_eq!(boil_step(1.0 / 8.0, 8.0), 1);
		assert_eq!(boil_step(3.06, 8.0), 24);
		assert_eq!(noise_offset(7, 24), noise_offset(7, 24));
		assert_ne!(noise_offset(7, 24), noise_offset(7, 25));
		assert_ne!(noise_offset(7, 24), noise_offset(8, 24));
		assert!(
			noise_offset(7, 24)
				.into_iter()
				.all(|value| (0.0..256.0).contains(&value))
		);

		let style = Style {
			shading: Shading::Pbr,
			ink: Some(Ink {
				boil: 8.0,
				..Ink::default()
			}),
		};
		let at = |time| style_uniform(&style, time, &view(800.0)).ink_noise;
		assert_eq!(at(1.0), at(1.1), "the same step draws the same line");
		assert_ne!(at(1.0), at(1.0 + 1.0 / 8.0), "the next step draws afresh");
	}

	#[test]
	fn parts_take_the_scenes_ink_unless_unlit_or_blended() {
		let ink = Ink {
			color: [0.1, 0.2, 0.3],
			..Ink::default()
		};
		let lit = Material::default();
		let unlit = Material {
			unlit: true,
			..Material::default()
		};
		let part = Overrides::default();
		assert_eq!(
			part_ink(&part, &lit, false, None),
			[0.0; 4],
			"no ink, no line"
		);
		assert_eq!(
			part_ink(&part, &lit, false, Some(&ink)),
			[0.1, 0.2, 0.3, 1.0]
		);
		assert_eq!(part_ink(&part, &unlit, false, Some(&ink))[3], 0.0);
		assert_eq!(part_ink(&part, &lit, true, Some(&ink))[3], 0.0);

		// A line the guest sets wins, on any part.
		let asked = Overrides {
			ink: PartInk {
				weight: Some(2.0),
				color: Some([0.9, 0.8, 0.7]),
			},
			..Overrides::default()
		};
		assert_eq!(
			part_ink(&asked, &unlit, true, Some(&ink)),
			[0.9, 0.8, 0.7, 2.0]
		);
		let none = Overrides {
			ink: PartInk {
				weight: Some(0.0),
				color: None,
			},
			..Overrides::default()
		};
		assert_eq!(part_ink(&none, &lit, false, Some(&ink))[3], 0.0);
	}

	#[test]
	fn small_parts_are_not_outlined() {
		assert!(outline_worthy(40.0, 3.0));
		assert!(outline_worthy(6.0, 3.0));
		assert!(!outline_worthy(5.9, 3.0), "the line would swallow it");
		assert!(!outline_worthy(3.9, 0.5), "too small to see");
		assert!(outline_worthy(4.0, 0.5));
	}

	#[test]
	fn the_additive_flag_wetness_and_units_share_a_word() {
		assert_eq!(part_word(false, 0.0, 0.0), 0);
		assert_eq!(part_word(true, 0.0, 0.0), 1);
		assert_eq!(part_word(false, 0.0, 1.0), 0);
		assert_eq!(part_word(false, 1.0, 1.0), 255 << 1);
		let packed = part_word(true, 0.4, 7.845_902e-5);
		assert_eq!(packed & 1, 1);
		assert_eq!(packed >> 1 & 255, 102);
		let units = half::f16::from_bits((packed >> 16) as u16).to_f32().exp2();
		assert!(
			(units - 7.845_902e-5).abs() / 7.845_902e-5 < 0.01,
			"{units}"
		);
	}

	#[test]
	fn units_packing_handles_large_scales_without_overflow() {
		let large = part_word(false, 0.0, 100_000.0);
		let large_f16 = half::f16::from_bits((large >> 16) as u16);
		assert!(
			large_f16.is_finite(),
			"100_000.0 overflowed f16 to {large_f16} (bits=0x{:04x})",
			large_f16.to_bits()
		);
		let decoded = large_f16.to_f32().exp2();
		assert!(
			(decoded - 100_000.0).abs() / 100_000.0 < 0.01,
			"100_000.0 decoded to {decoded}"
		);
	}

	#[test]
	fn units_packing_avoids_subnormal_f16_for_small_quantized_models() {
		for scale in [3.792e-5_f32, 4.772e-5, 4.969e-5] {
			let packed = part_word(false, 0.0, scale);
			let bits = (packed >> 16) as u16;
			let exponent = (bits >> 10) & 0x1f;
			assert!(
				exponent > 0,
				"scale {scale:.3e} packed as subnormal f16 (bits=0x{bits:04x}), which flushes to \
				 0 on FTZ mobile GPUs"
			);
			let decoded = half::f16::from_bits(bits).to_f32().exp2();
			assert!(
				(decoded - scale).abs() / scale < 0.01,
				"scale {scale:.3e} decoded to {decoded:.3e}"
			);
		}
	}

	#[test]
	fn worth_outlining_rejects_tiny_part_behind_view() {
		let v = view(1000.0);
		let mut scales = [ViewScale::default(); MAX_VIEWS];
		scales[0] = ViewScale {
			view: v.view,
			focal: v.projection.y_axis.y.abs() * v.viewport[3] * 0.5,
			line: 2.0,
		};
		let sight = Sight {
			frustums: [Frustum::default(); MAX_VIEWS],
			eye: v.view,
			ink: Some(Ink::default()),
			print: None,
			scales,
			views: 1,
			reflection_min_px: 0.0,
			casts: &CasterVolumes::default(),
		};
		// A tiny 2 mm cube 5 m behind the camera (z = +5.0 -> depth = -5.0).
		let behind = Aabb {
			min: Vec3::new(-0.001, -0.001, 4.999),
			max: Vec3::new(0.001, 0.001, 5.001),
		};
		assert!(
			!sight.worth_outlining(&behind, 1.0),
			"tiny part behind camera (depth=-5.0) passed depth <= radius"
		);
		// A large box enclosing the camera (depth = 0.0, radius > 1) still
		// counts.
		let enclosing = Aabb {
			min: Vec3::splat(-1.0),
			max: Vec3::splat(1.0),
		};
		assert!(sight.worth_outlining(&enclosing, 1.0));
	}

	#[test]
	fn camera_space_light_rotates_with_the_view() {
		let world_light = crate::protocol::Light {
			direction: [0.0, 0.0, -1.0],
			camera_space: false,
			..crate::protocol::Light::default()
		};
		let camera_light = crate::protocol::Light {
			camera_space: true,
			..world_light
		};
		// Camera rotated +90 deg around Y (looking along -X, so camera +Z is
		// world +X).
		let view_inverse = Mat4::from_rotation_y(std::f32::consts::FRAC_PI_2);
		let world = light_toward(&world_light, &view_inverse);
		assert!((world - Vec3::Z).length() < 1.0e-6, "{world:?}");

		let camera = light_toward(&camera_light, &view_inverse);
		assert!((camera - Vec3::X).length() < 1.0e-6, "{camera:?}");
	}

	/// A print target's `ink_weight` multiplies the part's own line weight
	/// from [`Op::SetInk`](crate::protocol::Op::SetInk), so a part set to no
	/// line keeps none.
	#[test]
	fn a_print_ink_weight_scales_the_parts_own_line() {
		let ink = Ink::default();
		let material = Material::default();
		let resolved = PrintOverride {
			ink_weight: Some(2.0),
			..PrintOverride::default()
		};
		let weighted = |weight: Option<f32>| {
			let part = Overrides {
				ink: PartInk {
					weight,
					color: None,
				},
				..Overrides::default()
			};
			part_ink_print(&part, &material, &resolved, false, Some(&ink))[3]
		};
		assert_eq!(weighted(None), 2.0);
		assert_eq!(weighted(Some(0.5)), 1.0);
		assert_eq!(weighted(Some(0.0)), 0.0, "a part without a line keeps none");
	}

	/// Paper knockout keeps one depth-stencil attachment and one pipeline
	/// set while figures walk in and out of view: what a frame draws with
	/// follows the style, not what the frame happens to see.
	#[cfg(not(target_arch = "wasm32"))]
	#[test]
	fn knockout_attachments_hold_while_figures_leave_the_view() {
		use crate::protocol::AssetId;
		use crate::protocol::NodeId;
		use crate::protocol::Op;
		use crate::protocol::Transform;

		let gpu = match Gpu::headless() {
			Ok(gpu) => gpu,

			Err(error) if error.is_unavailable() => return,
			Err(error) => panic!("{error}"),
		};

		let asset = crate::Asset::from_slice(&fixture::lit_sphere(16, None)).unwrap();
		let mut renderer = Renderer::new(&gpu);
		let world = renderer.world_mut();
		world.apply([
			Op::LoadAsset {
				asset: AssetId(1),
				path: "models/sphere.glb".into(),
			},
			Op::Spawn {
				node: NodeId(1),
				asset: Some(AssetId(1)),
				parent: None,
			},
			Op::SetCamera {
				transform: Transform::from_translation(0.0, 0.0, 3.0),
				fov_y: 0.8,
				near: 0.1,
				far: 50.0,
			},
			Op::SetStyle(Style {
				shading: Shading::Print(Print::default()),
				ink: None,
			}),
		]);
		world.take_loads();
		world.asset_loaded(AssetId(1), Ok(Arc::new(asset)));
		world.take_events();

		// In view, behind the camera, and back.
		let keys: Vec<_> = [0.0, 40.0, 0.0]
			.into_iter()
			.map(|z| {
				renderer.world_mut().apply([Op::SetTransform {
					node: NodeId(1),
					transform: Transform::from_translation(0.0, 0.0, z),
				}]);
				renderer.advance(0.0);
				renderer.render_to_rgba(32, 32).unwrap();
				renderer
					.attachments
					.as_ref()
					.map(|attachments| attachments.key)
			})
			.collect();
		assert!(
			keys[0].is_some_and(|key| key.4),
			"a knockout style draws with a stencil"
		);
		assert_eq!(keys[1], keys[0], "the figure leaving keeps the attachments");
		assert_eq!(keys[2], keys[0], "the figure returning keeps them too");
	}
}

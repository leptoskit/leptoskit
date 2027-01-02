//! The device every view shares: one per process, with the environment,
//! shaders, pipelines, and uploaded assets that all of its renderers reuse.
// The browser has one thread, where wgpu's types are neither `Send` nor
// `Sync`; the `Arc`s share them between renderers, not threads.
#![cfg_attr(target_arch = "wasm32", allow(clippy::arc_with_non_send_sync))]

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::MutexGuard;
use std::sync::OnceLock;
use std::sync::PoisonError;
use std::sync::Weak;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;

use crate::asset::Asset;
use crate::asset::Material;
use crate::environment;
use crate::probes::gpu::NoProbes;
use crate::shader::MeshShader;
use crate::shader::SurfaceKind;
use crate::sky::SkyShared;
use crate::textures::TextureStore;
use crate::upload::GpuAsset;
use crate::upload::GpuMaterial;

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

	/// How many textures the device holds for those assets. Assets whose
	/// files show the same picture share one, and the first frame after the
	/// last of them has gone frees it.
	pub fn uploaded_textures(&self) -> usize {
		self.0
			.shared
			.get()
			.map_or(0, |shared| shared.texture_count())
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

/// What a mesh's shader has in it.
///
/// Code that is compiled in slows a frame down even where it never runs. So a
/// draw gets the smallest class that has all it needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum MeshClass {
	/// As [`Plain`](Self::Plain), and light spreads under the surface, as in
	/// [`Scatter`](crate::asset::Scatter). Classes are drawn in this order, and skin
	/// hides teeth, gums, and most of the eyes.
	Skin,
	/// As [`Full`](Self::Full), and light spreads under the surface.
	FullSkin,
	/// Physically based shading of an ordinary surface, with any index of
	/// refraction and strength of reflection.
	Plain,
	/// Also the layers of [`Material::has_layers`].
	Layered,
	/// All there is: also the toon and print styles, and lines inside a shape.
	Full,
	/// As [`Plain`](Self::Plain), and wet where the tide reached.
	Tidal,
	/// As [`Full`](Self::Full), and wet where the tide reached.
	FullTidal,
	/// As [`Plain`](Self::Plain), and light from behind comes
	/// [through](crate::asset::Thin).
	Thin,
	/// As [`Full`](Self::Full), and light from behind comes through.
	FullThin,
	/// As [`Plain`](Self::Plain), for [`Ground`](crate::asset::Ground).
	Ground,
	/// As [`Full`](Self::Full), for [`Ground`](crate::asset::Ground).
	FullGround,
}

impl MeshClass {
	pub const ALL: [Self; 11] = [
		Self::Skin,
		Self::FullSkin,
		Self::Plain,
		Self::Layered,
		Self::Full,
		Self::Tidal,
		Self::FullTidal,
		Self::Thin,
		Self::FullThin,
		Self::Ground,
		Self::FullGround,
	];

	/// The class for `material`, once it is `uploaded`, in a scene without a
	/// style.
	pub fn of(material: &Material, uploaded: &GpuMaterial) -> Self {
		let layers = material.has_layers();

		if uploaded.ground.is_some() {
			if layers {
				Self::FullGround
			} else {
				Self::Ground
			}
		} else if material.tidal {
			if layers { Self::FullTidal } else { Self::Tidal }
		} else if material.scatter.is_some() {
			if layers { Self::FullSkin } else { Self::Skin }
		} else if material.thin.is_some() {
			if layers { Self::FullThin } else { Self::Thin }
		} else if layers {
			Self::Layered
		} else {
			Self::Plain
		}
	}

	/// The class for the same material in a scene with a style.
	fn full(self) -> Self {
		match self {
			Self::Plain | Self::Layered | Self::Full => Self::Full,
			Self::Tidal | Self::FullTidal => Self::FullTidal,
			Self::Thin | Self::FullThin => Self::FullThin,
			Self::Skin | Self::FullSkin => Self::FullSkin,
			Self::Ground | Self::FullGround => Self::FullGround,
		}
	}

	/// The classes that can draw the same mesh while this one is compiled, the
	/// most alike first. Only ground can stand in for ground, which would be bare
	/// without its layers.
	fn stand_ins(self) -> &'static [Self] {
		match self {
			Self::Plain | Self::Layered | Self::Full => &[Self::Full, Self::Layered, Self::Plain],
			Self::Tidal | Self::FullTidal => &[
				Self::FullTidal,
				Self::Tidal,
				Self::Full,
				Self::Layered,
				Self::Plain,
			],
			Self::Thin | Self::FullThin => &[
				Self::FullThin,
				Self::Thin,
				Self::Full,
				Self::Layered,
				Self::Plain,
			],
			Self::Skin | Self::FullSkin => &[
				Self::FullSkin,
				Self::Skin,
				Self::Full,
				Self::Layered,
				Self::Plain,
			],
			Self::Ground | Self::FullGround => &[Self::FullGround, Self::Ground],
		}
	}

	/// Whether it reads the textures of [`Ground`](crate::asset::Ground), and
	/// not the material's own.
	pub fn is_ground(self) -> bool {
		matches!(self, Self::Ground | Self::FullGround)
	}

	/// The parts of the shader it has, as bits of `PARTS` in `material.wgsl`.
	fn parts(self) -> u32 {
		const LAYERS: u32 = 1;
		const STYLES: u32 = 2;
		const TIDAL: u32 = 4;
		const THIN: u32 = 16;
		const SKIN: u32 = 32;

		match self {
			Self::Plain | Self::Ground => 0,
			Self::Layered => LAYERS,
			Self::Full | Self::FullGround => LAYERS | STYLES,
			Self::Tidal => TIDAL,
			Self::FullTidal => LAYERS | STYLES | TIDAL,
			Self::Thin => THIN,
			Self::FullThin => LAYERS | STYLES | THIN,
			Self::Skin => SKIN,
			Self::FullSkin => LAYERS | STYLES | SKIN,
		}
	}
}

/// Whether a pipeline's fragment shader can `discard` or write per-sample coverage.
///
/// Solid opaque and blended draws omit `discard` statically (`fs_mesh_solid`) so
/// Apple Silicon TBDR hardware Hidden Surface Removal (HSR) and Early-Z stay active.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum Coverage {
	/// No alpha-mask or AR occlusion `discard`: keeps hardware HSR & Early-Z active.
	Solid = 0,
	/// Alpha-masked cutout or AR depth occlusion (`fs_mesh`, contains `discard`).
	Masked = 1,
	/// Alpha-masked cutout writing per-sample coverage (`fs_mesh_covered` / A2C).
	Covered = 2,
}

impl Coverage {
	pub const ALL: [Self; 3] = [Self::Solid, Self::Masked, Self::Covered];
}

/// Vertex/varying packing tier for non-styled PBR pipelines (`!STYLES && !GROUND`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum Varyings {
	/// Full (`188 B`) for styled/ground passes, or Slim (`124 B`) for non-styled
	/// PBR meshes with vertex colours, `TEXCOORD_1`, or per-instance overrides.
	Full,
	/// 64-byte varyings (`clip + world + normal + uv0 + tangent`) for plain
	/// normal-mapped or anisotropic glTF primitives.
	CompactNormal,
	/// 48-byte varyings (`clip + world + normal + uv0`) for plain primitives
	/// without normal maps/anisotropy — and automatically promoted for plain
	/// normal-mapped meshes inside quarter-height planar water reflections.
	Compact,
}

impl Varyings {
	pub const ALL: [Self; 3] = [Self::Full, Self::CompactNormal, Self::Compact];
}

/// A render pipeline's variant: what the shader has in it, how the mesh is
/// skinned and blended, whether back faces are culled, whether its transform
/// mirrors triangle winding (negative determinant), and what it covers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[allow(
	clippy::struct_excessive_bools,
	reason = "five orthogonal pipeline flags"
)]
pub(crate) struct Variant {
	/// Ordered first so solid opaque geometry fills depth before masked cutouts.
	pub coverage: Coverage,
	pub class: MeshClass,
	pub skinned: bool,
	pub blend: bool,
	pub double_sided: bool,
	pub mirrored: bool,
	/// Whether the scene has probes that say how much of the sky a place sees.
	pub probes: bool,
	/// Varying layout packing tier for non-styled PBR draws.
	pub varyings: Varyings,
}

impl Variant {
	/// How many variants a set has. Each class has sets for solid, masked, and
	/// per-sample covered draws, each with and without probes and across the
	/// three varying packing tiers.
	const IN_SET: usize = 16;
	const SETS: usize = MeshClass::ALL.len() * Coverage::ALL.len() * 2 * Varyings::ALL.len();

	/// The one of `class` for a mesh with nothing special about it.
	pub fn simplest(class: MeshClass) -> Self {
		let compact = !class.is_ground() && (class.parts() & 2) == 0;
		Self {
			coverage: Coverage::Solid,
			class,
			skinned: false,
			blend: false,
			double_sided: false,
			mirrored: false,
			probes: false,
			varyings: if compact {
				Varyings::Compact
			} else {
				Varyings::Full
			},
		}
	}

	/// The variants of `class` that are solid, the simplest first.
	pub fn all(class: MeshClass) -> impl Iterator<Item = Self> {
		(0..Self::IN_SET).map(move |flags| Self {
			coverage: Coverage::Solid,
			class,
			skinned: flags & 8 != 0,
			blend: flags & 4 != 0,
			double_sided: flags & 2 != 0,
			mirrored: flags & 1 != 0,
			probes: false,
			varyings: Varyings::Full,
		})
	}

	/// The one that draws the same in another scene: one that has a style, or
	/// none, and probes, or none. A style's light is flat, and has no use for
	/// probes.
	pub fn in_scene(self, styled: bool, probes: bool) -> Self {
		let class = if styled {
			self.class.full()
		} else {
			self.class
		};
		let allow_compact = !styled && !class.is_ground() && (class.parts() & 2) == 0;
		Self {
			class,
			probes: probes && !styled,
			varyings: if allow_compact {
				self.varyings
			} else {
				Varyings::Full
			},
			..self
		}
	}

	/// The constant that tells the shader what it has in it.
	///
	/// There is one for everything. wgpu keeps constants in a map that has another
	/// order each time, and with several of them WebGL2 often takes a program that
	/// it has for a new one, and compiles it again.
	pub fn parts(self) -> (&'static str, f64) {
		const COVERS_SAMPLES: u32 = 8;
		const PROBES: u32 = 64;
		let covers = u32::from(self.coverage == Coverage::Covered) * COVERS_SAMPLES;
		let probes = u32::from(self.probes) * PROBES;
		("PARTS", f64::from(self.class.parts() | covers | probes))
	}

	/// The place of its set among all sets.
	fn set(self) -> usize {
		((self.class as usize * 2 + usize::from(self.probes)) * Varyings::ALL.len()
			+ self.varyings as usize)
			* Coverage::ALL.len()
			+ self.coverage as usize
	}

	/// Its place among all variants.
	fn index(self) -> usize {
		let flags = [self.skinned, self.blend, self.double_sided, self.mirrored];
		flags.into_iter().fold(self.set(), with_flag)
	}
}

/// `index` with one more digit, in twos.
fn with_flag(index: usize, flag: bool) -> usize {
	index * 2 + usize::from(flag)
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
	/// By [`Variant::index`], compiled by [`Shared::compile_mesh`].
	meshes: Box<[OnceLock<wgpu::RenderPipeline>]>,
	/// The sets that a thread is on, or was, by [`Variant::set`].
	started: [AtomicBool; Variant::SETS],
	pub shadow: wgpu::RenderPipeline,
	pub background: wgpu::RenderPipeline,
	format: wgpu::TextureFormat,
	multisample: wgpu::MultisampleState,
	stencil: bool,
	multiview_mask: Option<std::num::NonZeroU32>,
	forward_plus: Option<ForwardPlus>,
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
	/// The sky, compiled when a scene first draws one.
	sky: OnceLock<wgpu::RenderPipeline>,
	/// Lazily compiled non-contact, `REFLECTION = true` companion pipelines for
	/// quarter-height planar water reflections.
	reflection: OnceLock<Arc<Self>>,
}

impl Pipelines {
	/// Whether no mesh was ever drawn with them.
	pub fn is_new(&self) -> bool {
		self.meshes.iter().all(|pipeline| pipeline.get().is_none())
	}

	/// Whether the pipeline that draws `variant` is compiled.
	pub fn has(&self, variant: Variant) -> bool {
		self.meshes[variant.index()].get().is_some()
	}

	/// Whether a compact varying sibling of `variant` (same class, coverage,
	/// probes, and raster flags) is already compiled. When an existing plain mesh
	/// gains a runtime override (e.g. emissive/tint), its `Full` (`SlimVaryings`)
	/// pipeline must compile immediately so it does not vanish for a frame.
	pub fn has_compact_sibling(&self, variant: Variant) -> bool {
		variant.varyings == Varyings::Full
			&& [Varyings::Compact, Varyings::CompactNormal]
				.into_iter()
				.any(|varyings| {
					self.has(Variant {
						varyings,
						..variant
					})
				})
	}

	/// Whether this pipeline set renders a quarter-height planar water reflection.
	pub fn is_reflection(&self) -> bool {
		self.forward_plus.as_ref().is_some_and(|fp| fp.reflection)
	}

	/// The pipeline that draws `variant`, or one that stands in while that is
	/// compiled, if there is any. One that covers whole pixels has rougher edges,
	/// but draws the same surface. One without probes has too much of the sky's
	/// light, and comes last.
	pub fn mesh(&self, variant: Variant) -> Option<&wgpu::RenderPipeline> {
		let classes = std::iter::once(&variant.class).chain(variant.class.stand_ins());
		let coverages: &[Coverage] = match variant.coverage {
			Coverage::Solid => &[Coverage::Solid, Coverage::Masked],
			Coverage::Masked => &[Coverage::Masked, Coverage::Solid],
			Coverage::Covered => &[Coverage::Covered, Coverage::Masked, Coverage::Solid],
		};
		let layouts: &[Varyings] = match variant.varyings {
			Varyings::Compact => &[Varyings::Compact, Varyings::Full],
			Varyings::CompactNormal => &[Varyings::CompactNormal, Varyings::Full],
			Varyings::Full => &[Varyings::Full],
		};
		[variant.probes, false]
			.into_iter()
			.flat_map(|probes| {
				classes.clone().flat_map(move |class| {
					layouts.iter().flat_map(move |&varyings| {
						let allow_compact = !class.is_ground() && (class.parts() & 2) == 0;
						let varyings = if allow_compact {
							varyings
						} else {
							Varyings::Full
						};
						coverages.iter().map(move |&coverage| Variant {
							class: *class,
							coverage,
							probes,
							varyings,
							..variant
						})
					})
				})
			})
			.find_map(|variant| self.meshes[variant.index()].get())
	}

	/// Compiles the set of `first` in a thread, and that one first, unless a
	/// thread is on it. The web has no threads, so there it waits for them.
	pub fn start(self: &Arc<Self>, gpu: &Gpu, first: Variant) {
		if self.started[first.set()].swap(true, Ordering::Relaxed) {
			return;
		}

		let (gpu, pipelines) = (gpu.clone(), Arc::clone(self));
		let compile = move || {
			let shared = gpu.shared();
			shared.compile_mesh(gpu.device(), &pipelines, first);

			for variant in Variant::all(first.class) {
				let variant = Variant {
					coverage: first.coverage,
					probes: first.probes,
					varyings: first.varyings,
					..variant
				};

				// What is seen through is never cut out.
				if !(variant.coverage == Coverage::Covered && variant.blend) {
					shared.compile_mesh(gpu.device(), &pipelines, variant);
				}
			}
		};

		#[cfg(target_arch = "wasm32")]
		compile();
		#[cfg(not(target_arch = "wasm32"))]
		std::thread::spawn(compile);
	}

	/// As if a thread were on the set of `variant`.
	#[cfg(all(test, not(target_arch = "wasm32")))]
	pub fn pretend_started(&self, variant: Variant) {
		self.started[variant.set()].store(true, Ordering::Relaxed);
	}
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

/// Instance attributes for paper knockout, and for the depth before the scene:
/// adds `tint` (for cutout alpha) to `OUTLINE_INSTANCE`.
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

/// What a solid caster needs of a vertex.
const CASTER_VERTEX: [wgpu::VertexAttribute; 1] = wgpu::vertex_attr_array![0 => Float32x3];
/// What a cut-out caster needs too: its texture coordinates, and the alpha of
/// its colour.
const CUTOUT_VERTEX: [wgpu::VertexAttribute; 3] = [
	CASTER_VERTEX[0],
	wgpu::VertexAttribute {
		format: wgpu::VertexFormat::Float32x4,
		offset: 24,
		shader_location: 2,
	},
	wgpu::VertexAttribute {
		format: wgpu::VertexFormat::Unorm8x4,
		offset: 40,
		shader_location: 3,
	},
];
const CASTER_SKIN: [wgpu::VertexAttribute; 2] =
	wgpu::vertex_attr_array![12 => Uint16x4, 13 => Unorm16x4];
const CASTER_INSTANCE: [wgpu::VertexAttribute; 4] = wgpu::vertex_attr_array![
	4 => Float32x4, 5 => Float32x4, 6 => Float32x4, 11 => Uint32x4,
];
/// Two matrices, where the joints and morphs are, and marks.
const MOVED_INSTANCE: [wgpu::VertexAttribute; 9] = wgpu::vertex_attr_array![
	4 => Float32x4, 5 => Float32x4, 6 => Float32x4, 7 => Float32x4,
	8 => Float32x4, 9 => Float32x4, 10 => Float32x4, 11 => Uint32x4,
	14 => Uint32,
];

/// Vertex, skin, and instance buffer layouts for the shadow maps, for solid
/// casters or for those their material cuts out.
pub(crate) fn shadow_vertex_layouts(
	cutout: bool,
) -> (
	wgpu::VertexBufferLayout<'static>,
	wgpu::VertexBufferLayout<'static>,
	wgpu::VertexBufferLayout<'static>,
) {
	let vertex: &'static [wgpu::VertexAttribute] = if cutout {
		&CUTOUT_VERTEX
	} else {
		&CASTER_VERTEX
	};

	(
		buffer_layout::<crate::asset::Vertex>(wgpu::VertexStepMode::Vertex, vertex),
		buffer_layout::<crate::asset::SkinVertex>(wgpu::VertexStepMode::Vertex, &CASTER_SKIN),
		buffer_layout::<crate::casters::CasterRecord>(
			wgpu::VertexStepMode::Instance,
			&CASTER_INSTANCE,
		),
	)
}

/// Vertex, instance, and skin buffer layouts for parts that moved, whose
/// instances are `Record`s.
pub(crate) fn moved_vertex_layouts<Record>() -> [wgpu::VertexBufferLayout<'static>; 3] {
	[
		buffer_layout::<crate::asset::Vertex>(wgpu::VertexStepMode::Vertex, &CASTER_VERTEX),
		buffer_layout::<Record>(wgpu::VertexStepMode::Instance, &MOVED_INSTANCE),
		buffer_layout::<crate::asset::SkinVertex>(wgpu::VertexStepMode::Vertex, &CASTER_SKIN),
	]
}

/// Vertex buffer layouts for motion vectors of GPU compute-skinned meshes:
/// current deformed position (`@location(0)`), instance marks, and previous
/// frame deformed position (`@location(1)`).
pub(crate) fn moved_deformed_vertex_layouts<Record>() -> [wgpu::VertexBufferLayout<'static>; 3] {
	const LAST_POS: [wgpu::VertexAttribute; 1] = wgpu::vertex_attr_array![1 => Float32x3];
	[
		buffer_layout::<crate::asset::Vertex>(wgpu::VertexStepMode::Vertex, &CASTER_VERTEX),
		buffer_layout::<Record>(wgpu::VertexStepMode::Instance, &MOVED_INSTANCE),
		buffer_layout::<crate::asset::Vertex>(wgpu::VertexStepMode::Vertex, &LAST_POS),
	]
}

/// Vertex, skin, and instance buffer layouts for solid shadow casters reading
/// the packed 12-byte position-only vertex stream (`GpuAsset::positions`).
pub(crate) fn shadow_vertex_layouts_packed() -> (
	wgpu::VertexBufferLayout<'static>,
	wgpu::VertexBufferLayout<'static>,
	wgpu::VertexBufferLayout<'static>,
) {
	(
		buffer_layout::<[f32; 3]>(wgpu::VertexStepMode::Vertex, &CASTER_VERTEX),
		buffer_layout::<crate::asset::SkinVertex>(wgpu::VertexStepMode::Vertex, &CASTER_SKIN),
		buffer_layout::<crate::casters::CasterRecord>(
			wgpu::VertexStepMode::Instance,
			&CASTER_INSTANCE,
		),
	)
}

/// Vertex, instance, and skin buffer layouts for whole depth-first parts reading
/// the packed 12-byte position-only vertex stream (`GpuAsset::positions`).
pub(crate) fn depth_vertex_layouts_packed() -> [wgpu::VertexBufferLayout<'static>; 3] {
	let (vertex, skin, _) = shadow_vertex_layouts_packed();
	let instance = buffer_layout::<crate::upload::InstanceRecord>(
		wgpu::VertexStepMode::Instance,
		&KNOCKOUT_INSTANCE,
	);
	[vertex, instance, skin]
}

/// Vertex, instance, and skin buffer layouts for the depth that is drawn before
/// the scene, for whole parts or for those their material cuts parts out of.
pub(crate) fn depth_vertex_layouts(is_cut: bool) -> [wgpu::VertexBufferLayout<'static>; 3] {
	let (vertex, skin, _) = shadow_vertex_layouts(is_cut);
	let instance = buffer_layout::<crate::upload::InstanceRecord>(
		wgpu::VertexStepMode::Instance,
		&KNOCKOUT_INSTANCE,
	);
	[vertex, instance, skin]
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
	/// The shader without contact shadows, then the one with them.
	mesh_shaders: [OnceLock<wgpu::ShaderModule>; 2],
}

/// What only ground needs, made when an asset first has some.
struct GroundShared {
	/// `@group(1)` of `ground.wgsl`.
	layout: wgpu::BindGroupLayout,
	/// The shader for each way that meshes are lit, in the order of
	/// [`MeshShader`].
	shaders: [OnceLock<GroundShader>; 4],
}

struct GroundShader {
	layout: wgpu::PipelineLayout,
	module: wgpu::ShaderModule,
}

/// The mesh shader for hardware `MULTIVIEW` stereo: every entry point reads
/// `@builtin(view_index)`, so both eyes share one render pass and one draw
/// stream.
#[must_use]
pub fn multiview_shader_source() -> String {
	MeshShader::Stereo.source(SurfaceKind::Material)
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
	ground: OnceLock<GroundShared>,
	pub sky: OnceLock<SkyShared>,
	pub environment: wgpu::TextureView,
	pub irradiance: [[f32; 4]; 9],
	pub linear_sampler: wgpu::Sampler,
	pub white: wgpu::TextureView,
	pub no_occlusion: wgpu::TextureView,
	pub no_probes: NoProbes,
	pub no_morphs: wgpu::BindGroup,
	pub no_morphs_view: wgpu::TextureView,
	pipelines: Mutex<HashMap<PipelineKey, Arc<Pipelines>>>,
	uploads: Mutex<Uploads>,
}

/// Cache key for compiled render pipelines: `(target_format, samples, stencil, multiview_mask,
/// forward_plus)`. The last says whether Forward+ pipelines read shadow maps, and whether they
/// have contact shadows.
type PipelineKey = (
	wgpu::TextureFormat,
	u32,
	bool,
	Option<std::num::NonZeroU32>,
	Option<[bool; 2]>,
);

/// What sets one set of Forward+ pipelines apart.
#[derive(Clone)]
pub(crate) struct ForwardPlus {
	/// The layout of `@group(3)`.
	pub group3: wgpu::BindGroupLayout,
	/// Whether they read shadow maps: `SHADOW_MAPS` in the shader.
	pub shadows: bool,
	/// Whether they have contact shadows. The scene's depth is then drawn before
	/// them in every view, and they draw only what is exactly as near.
	pub contact: bool,
	/// Whether this pipeline renders a blurred planar water reflection (`REFLECTION`
	/// skips expensive far-blocker PCSS search while keeping close shadow filtering).
	pub reflection: bool,
}

impl ForwardPlus {
	fn shader(&self) -> MeshShader {
		if self.contact {
			MeshShader::Contact
		} else {
			MeshShader::Clustered
		}
	}
}

/// What a device holds of the assets its renderers draw.
#[derive(Default)]
struct Uploads {
	/// Copies by the address of the asset they copy, with a weak reference
	/// that tells when no scene holds it any more.
	assets: HashMap<usize, (Weak<Asset>, Arc<GpuAsset>)>,
	textures: TextureStore,
	/// Recount only when the set of uploaded models changes.
	image_bytes: Option<u64>,
}

impl Uploads {
	/// Drops the copies of assets that no scene holds any more, and the
	/// textures that only they read.
	fn sweep(&mut self) -> crate::TextureStats {
		let before = self.assets.len();
		self.assets.retain(|_, (asset, _)| asset.strong_count() > 0);

		if before != self.assets.len() {
			self.image_bytes = None;
		}

		let images = self.image_bytes.get_or_insert_with(|| {
			crate::image::resident_bytes(
				self.assets
					.values()
					.filter_map(|(asset, _)| asset.upgrade()),
			)
		});
		crate::TextureStats {
			image_bytes: *images,
			texture_bytes: self.textures.sweep(),
		}
	}
}

pub(crate) fn texture_entry(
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

pub(crate) fn uniform_entry(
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

pub(crate) fn sampler_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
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

/// A half-float cubemap, which shaders sample and `usage` fills.
pub(crate) fn cubemap_texture(
	device: &wgpu::Device,
	label: &str,
	size: u32,
	mips: u32,
	usage: wgpu::TextureUsages,
) -> wgpu::Texture {
	device.create_texture(&wgpu::TextureDescriptor {
		label: Some(label),
		size: wgpu::Extent3d {
			width: size,
			height: size,
			depth_or_array_layers: 6,
		},
		mip_level_count: mips,
		sample_count: 1,
		dimension: wgpu::TextureDimension::D2,
		format: wgpu::TextureFormat::Rgba16Float,
		usage: wgpu::TextureUsages::TEXTURE_BINDING | usage,
		view_formats: &[],
	})
}

pub(crate) fn cubemap_view(texture: &wgpu::Texture) -> wgpu::TextureView {
	texture.create_view(&wgpu::TextureViewDescriptor {
		dimension: Some(wgpu::TextureViewDimension::Cube),
		..wgpu::TextureViewDescriptor::default()
	})
}

/// Uploads what [`environment::bake_cubemap`] made to `texture`.
pub(crate) fn write_cubemap(queue: &wgpu::Queue, texture: &wgpu::Texture, mips: &[Vec<[f32; 4]>]) {
	for (mip, texels) in mips.iter().enumerate() {
		let size = (texture.width() >> mip).max(1);
		let bytes: Vec<u8> = texels
			.iter()
			.flat_map(|texel| texel.map(|value| half::f16::from_f32(value).to_bits()))
			.flat_map(u16::to_le_bytes)
			.collect();
		queue.write_texture(
			wgpu::TexelCopyTextureInfo {
				texture,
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
}

fn bake_environment(device: &wgpu::Device, queue: &wgpu::Queue) -> wgpu::TextureView {
	let texture = cubemap_texture(
		device,
		"leptoskit_3d environment",
		environment::SIZE,
		environment::MIPS,
		wgpu::TextureUsages::COPY_DST,
	);
	write_cubemap(
		queue,
		&texture,
		&environment::bake_cubemap(environment::radiance),
	);
	cubemap_view(&texture)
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
				texture_entry(5, S::FRAGMENT, filtered, D::D3),
				texture_entry(6, S::FRAGMENT, filtered, D::D3),
				texture_entry(7, S::FRAGMENT, filtered, D::D3),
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
				texture_entry(7, S::FRAGMENT, filtered, D::D2),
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
			source: wgpu::ShaderSource::Wgsl(
				MeshShader::Forward.source(SurfaceKind::Material).into(),
			),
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
			no_occlusion: pixel(
				device,
				queue,
				"leptoskit_3d no occlusion",
				wgpu::TextureFormat::R32Float,
				&0.0_f32.to_le_bytes(),
			),
			no_probes: NoProbes::new(device),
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
			ground: OnceLock::new(),
			sky: OnceLock::new(),
			linear_sampler,
			pipelines: Mutex::new(HashMap::new()),
			uploads: Mutex::default(),
		}
	}

	/// Lazily creates the Modern Forward+ shader and 4-group pipeline layout.
	fn forward_plus(
		&self,
		device: &wgpu::Device,
		forward_plus: &ForwardPlus,
	) -> (&wgpu::PipelineLayout, &wgpu::ShaderModule) {
		let shared = self.forward_plus_shared(device, &forward_plus.group3);
		let shader = shared.mesh_shaders[usize::from(forward_plus.contact)].get_or_init(|| {
			let source = forward_plus.shader().source(SurfaceKind::Material);
			device.create_shader_module(wgpu::ShaderModuleDescriptor {
				label: Some("leptoskit_3d forward+ meshes"),
				source: wgpu::ShaderSource::Wgsl(source.into()),
			})
		});
		(&shared.mesh_layout, shader)
	}

	fn forward_plus_shared(
		&self,
		device: &wgpu::Device,
		group3: &wgpu::BindGroupLayout,
	) -> &ForwardPlusShared {
		self.forward_plus.get_or_init(|| ForwardPlusShared {
			mesh_layout: device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
				label: Some("leptoskit_3d forward+ meshes"),
				bind_group_layouts: &[
					Some(&self.globals_layout),
					Some(&self.material_layout),
					Some(&self.morph_layout),
					Some(group3),
				],
				immediate_size: 0,
			}),
			mesh_shaders: Default::default(),
		})
	}

	/// Has `source` draw the meshes with contact shadows, on a device that has drawn
	/// none.
	#[cfg(all(test, not(target_arch = "wasm32")))]
	pub fn set_contact_shader(
		&self,
		device: &wgpu::Device,
		group3: &wgpu::BindGroupLayout,
		source: String,
	) {
		let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
			label: Some("leptoskit_3d test meshes"),
			source: wgpu::ShaderSource::Wgsl(source.into()),
		});
		let shared = self.forward_plus_shared(device, group3);
		assert!(shared.mesh_shaders[1].set(module).is_ok());
	}

	fn ground(&self, device: &wgpu::Device) -> &GroundShared {
		self.ground.get_or_init(|| {
			use wgpu::ShaderStages as S;
			use wgpu::TextureViewDimension as D;
			let filtered = wgpu::TextureSampleType::Float { filterable: true };
			let texture =
				|binding, dimension| texture_entry(binding, S::FRAGMENT, filtered, dimension);

			GroundShared {
				layout: device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
					label: Some("leptoskit_3d ground"),
					entries: &[
						uniform_entry(0, S::FRAGMENT, false),
						texture(1, D::D2),
						texture(2, D::D2Array),
						texture(3, D::D2Array),
						texture(4, D::D2Array),
						texture(5, D::D2),
						texture(6, D::D2),
						sampler_entry(7),
						sampler_entry(8),
						uniform_entry(9, S::FRAGMENT, false),
					],
				}),
				shaders: std::array::from_fn(|_| OnceLock::new()),
			}
		})
	}

	/// The layout of what a material binds to draw as ground.
	pub fn ground_layout(&self, device: &wgpu::Device) -> &wgpu::BindGroupLayout {
		&self.ground(device).layout
	}

	/// The mesh shader that reads ground, for one way of lighting it.
	fn ground_shader(
		&self,
		device: &wgpu::Device,
		stereo: bool,
		forward_plus: Option<&ForwardPlus>,
	) -> &GroundShader {
		let ground = self.ground(device);
		let (shader, globals) = match forward_plus {
			_ if stereo => (MeshShader::Stereo, &self.multiview(device).globals_layout),
			Some(forward_plus) => (forward_plus.shader(), &self.globals_layout),
			None => (MeshShader::Forward, &self.globals_layout),
		};

		ground.shaders[shader as usize].get_or_init(|| {
			let mut groups = vec![
				Some(globals),
				Some(&ground.layout),
				Some(&self.morph_layout),
			];

			if let Some(forward_plus) = forward_plus.filter(|_| !stereo) {
				groups.push(Some(&forward_plus.group3));
			}

			GroundShader {
				layout: device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
					label: Some("leptoskit_3d ground"),
					bind_group_layouts: &groups,
					immediate_size: 0,
				}),
				module: device.create_shader_module(wgpu::ShaderModuleDescriptor {
					label: Some("leptoskit_3d ground"),
					source: wgpu::ShaderSource::Wgsl(shader.source(SurfaceKind::Ground).into()),
				}),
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
						texture_entry(5, S::FRAGMENT, filtered, D::D3),
						texture_entry(6, S::FRAGMENT, filtered, D::D3),
						texture_entry(7, S::FRAGMENT, filtered, D::D3),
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

	/// What every scene with a sky shares, made when the first one appears.
	pub fn sky(&self, gpu: &Gpu) -> &SkyShared {
		self.sky.get_or_init(|| {
			SkyShared::new(
				gpu.device(),
				gpu.queue(),
				gpu.capabilities().supports_compute,
			)
		})
	}

	/// The pipeline that draws `sky` with `pipelines`' format, compiled on first
	/// use. It tests depth and leaves it alone.
	pub fn sky_pipeline<'p>(
		&self,
		device: &wgpu::Device,
		pipelines: &'p Pipelines,
		sky: &SkyShared,
	) -> &'p wgpu::RenderPipeline {
		pipelines.sky.get_or_init(|| {
			let (globals_layout, shader) = if pipelines.multiview_mask.is_some() {
				let multiview = self.multiview(device);
				(&multiview.globals_layout, &multiview.mesh_shader)
			} else {
				(&self.globals_layout, &self.mesh_shader)
			};
			let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
				label: Some("leptoskit_3d sky"),
				bind_group_layouts: &[Some(globals_layout), Some(&sky.background_layout)],
				immediate_size: 0,
			});

			device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
				label: Some("leptoskit_3d sky"),
				layout: Some(&layout),
				vertex: wgpu::VertexState {
					module: shader,
					entry_point: Some("vs_sky"),
					compilation_options: wgpu::PipelineCompilationOptions::default(),
					buffers: &[],
				},
				primitive: wgpu::PrimitiveState::default(),
				depth_stencil: Some(depth_state(
					false,
					wgpu::CompareFunction::LessEqual,
					pipelines.stencil,
					false,
				)),
				multisample: pipelines.multisample,
				fragment: Some(wgpu::FragmentState {
					module: shader,
					entry_point: Some("fs_sky"),
					compilation_options: wgpu::PipelineCompilationOptions::default(),
					targets: &color_target(pipelines.format, false),
				}),
				multiview_mask: pipelines.multiview_mask,
				cache: None,
			})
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
		self.compiled((format, samples, stencil, multiview_mask, None), || {
			self.compile(device, format, samples, stencil, multiview_mask, None)
		})
	}

	/// Forward+ pipelines (`@group(3)` CSM shadows + 3D Clustered Forward+ punctual lights), with
	/// or without shadow maps, compiled on first use.
	pub fn forward_plus_pipelines(
		&self,
		device: &wgpu::Device,
		forward_plus: ForwardPlus,
		format: wgpu::TextureFormat,
		samples: u32,
		stencil: bool,
	) -> Arc<Pipelines> {
		self.compiled(
			(
				format,
				samples,
				stencil,
				None,
				Some([forward_plus.shadows, forward_plus.contact]),
			),
			|| self.compile(device, format, samples, stencil, None, Some(forward_plus)),
		)
	}

	/// Companion non-contact, `REFLECTION = true` pipelines attached lazily to a
	/// Forward+ `main` pipeline set for quarter-height planar water reflections.
	pub fn reflection_pipelines(
		&self,
		device: &wgpu::Device,
		main: &Pipelines,
	) -> Option<Arc<Pipelines>> {
		let fp = main.forward_plus.as_ref()?;
		Some(
			main.reflection
				.get_or_init(|| {
					Arc::new(self.compile(
						device,
						main.format,
						main.multisample.count,
						main.stencil,
						None,
						Some(ForwardPlus {
							group3: fp.group3.clone(),
							shadows: fp.shadows,
							contact: false,
							reflection: true,
						}),
					))
				})
				.clone(),
		)
	}

	/// Compiles the pipeline that draws `variant`, or waits for a thread that is
	/// on it, unless `pipelines` has it.
	pub fn compile_mesh(&self, device: &wgpu::Device, pipelines: &Pipelines, variant: Variant) {
		pipelines.meshes[variant.index()]
			.get_or_init(|| self.mesh_pipeline(device, pipelines, variant));
	}

	/// The pipelines kept for `key`, or the ones `compile` makes. Nothing is
	/// locked while it does, so another thread can go on drawing.
	fn compiled(&self, key: PipelineKey, compile: impl FnOnce() -> Pipelines) -> Arc<Pipelines> {
		let kept = || {
			self.pipelines
				.lock()
				.unwrap_or_else(PoisonError::into_inner)
		};

		if let Some(pipelines) = kept().get(&key) {
			return pipelines.clone();
		}

		let pipelines = Arc::new(compile());
		kept().entry(key).or_insert(pipelines).clone()
	}

	/// The pipelines of a device that one kind of scene has been drawn on.
	#[cfg(all(test, not(target_arch = "wasm32")))]
	pub fn only_pipelines(&self) -> Arc<Pipelines> {
		let pipelines = self.pipelines.lock().unwrap();
		assert_eq!(pipelines.len(), 1);
		pipelines.values().next().unwrap().clone()
	}

	/// What draws bind to read morph targets from the texture of `view`.
	pub fn morph_group(&self, device: &wgpu::Device, view: &wgpu::TextureView) -> wgpu::BindGroup {
		device.create_bind_group(&wgpu::BindGroupDescriptor {
			label: Some("leptoskit_3d morph targets"),
			layout: &self.morph_layout,
			entries: &[wgpu::BindGroupEntry {
				binding: 0,
				resource: wgpu::BindingResource::TextureView(view),
			}],
		})
	}

	fn uploads(&self) -> MutexGuard<'_, Uploads> {
		self.uploads.lock().unwrap_or_else(PoisonError::into_inner)
	}

	/// Frees what no scene holds any more. Renderers do this once a frame,
	/// after they have uploaded what is new: a model that replaces another
	/// then takes over the textures they share.
	pub fn sweep_uploads(&self) -> crate::TextureStats {
		self.uploads().sweep()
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
		let mut uploads = self.uploads();
		let Uploads {
			assets,
			textures,
			image_bytes,
		} = &mut *uploads;

		if let Some((weak, uploaded)) = assets.get(&key)
			&& weak.upgrade().is_some_and(|live| Arc::ptr_eq(&live, asset))
		{
			return uploaded.clone();
		}

		let uploaded = Arc::new(GpuAsset::new(device, queue, caps, self, textures, asset));
		assets.insert(key, (Arc::downgrade(asset), uploaded.clone()));
		*image_bytes = None;
		uploaded
	}

	/// How many assets the device holds uploaded.
	pub fn asset_count(&self) -> usize {
		self.uploads()
			.assets
			.values()
			.filter(|(weak, _)| weak.strong_count() > 0)
			.count()
	}

	/// How many textures the device holds for them.
	pub fn texture_count(&self) -> usize {
		self.uploads().textures.len()
	}

	/// Compiles the pipelines for one target format, sample count, and optional
	/// hardware stereo `multiview_mask` or Forward+ lighting, but for those that
	/// wait for a scene that needs them.
	fn compile(
		&self,
		device: &wgpu::Device,
		format: wgpu::TextureFormat,
		samples: u32,
		stencil: bool,
		multiview_mask: Option<std::num::NonZeroU32>,
		forward_plus: Option<ForwardPlus>,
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
			sky: OnceLock::new(),
			reflection: OnceLock::new(),
			meshes: (0..Variant::SETS * Variant::IN_SET)
				.map(|_| OnceLock::new())
				.collect(),
			started: [const { AtomicBool::new(false) }; Variant::SETS],
			shadow: self.shadow_pipeline(device, format, multisample, stencil, multiview_mask),
			background: self.background_pipeline(
				device,
				format,
				multisample,
				stencil,
				multiview_mask,
			),
			forward_plus,
		}
	}

	fn mesh_pipeline(
		&self,
		device: &wgpu::Device,
		pipelines: &Pipelines,
		variant: Variant,
	) -> wgpu::RenderPipeline {
		let forward_plus = pipelines.forward_plus.as_ref();
		let has_depth =
			!variant.blend && forward_plus.is_some_and(|forward_plus| forward_plus.contact);
		let stereo = pipelines.multiview_mask.is_some();
		let slim = !variant.class.is_ground() && (variant.class.parts() & 2) == 0;
		let varyings = if slim {
			variant.varyings
		} else {
			Varyings::Full
		};
		let (vertex_attrs, instance_attrs) = mesh_buffer_attrs(varyings, slim);
		let skin = wgpu::vertex_attr_array![12 => Uint16x4, 13 => Unorm16x4];
		let mut buffers = vec![
			Some(buffer_layout::<crate::asset::Vertex>(
				wgpu::VertexStepMode::Vertex,
				vertex_attrs,
			)),
			Some(buffer_layout::<crate::upload::InstanceRecord>(
				wgpu::VertexStepMode::Instance,
				instance_attrs,
			)),
		];

		if variant.skinned {
			buffers.push(Some(buffer_layout::<crate::asset::SkinVertex>(
				wgpu::VertexStepMode::Vertex,
				&skin,
			)));
		}

		let mut targets = color_target(pipelines.format, variant.blend);
		// OpenGL ES 3.0 has no other way for a shader to choose samples.
		let is_gl = device.adapter_info().backend == wgpu::Backend::Gl;
		let alpha_covers = variant.coverage == Coverage::Covered && is_gl;
		let (vertex_entry, fragment_entry) = mesh_entry_points(varyings, slim, variant, is_gl);

		// Its alpha says which samples it covers, and is not the picture's.
		if alpha_covers {
			targets[0].as_mut().expect("one target").write_mask = wgpu::ColorWrites::COLOR;
		}

		let (layout, shader) = if variant.class.is_ground() {
			let ground = self.ground_shader(device, stereo, forward_plus);
			(&ground.layout, &ground.module)
		} else if stereo {
			let mv = self.multiview(device);
			(&mv.mesh_layout, &mv.mesh_shader)
		} else if let Some(forward_plus) = forward_plus {
			self.forward_plus(device, forward_plus)
		} else {
			(&self.mesh_layout, &self.mesh_shader)
		};

		let mut constants = vec![variant.parts()];

		// Only the Forward+ shader has these, and WebGL2 never has that shader.
		if let Some(forward_plus) = forward_plus {
			let shadows = f64::from(u8::from(forward_plus.shadows));
			let reflection = f64::from(u8::from(forward_plus.reflection));
			constants.push(("SHADOW_MAPS", shadows));
			constants.push(("REFLECTION", reflection));
		}

		device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
			label: Some("leptoskit_3d mesh"),
			layout: Some(layout),
			vertex: wgpu::VertexState {
				module: shader,
				entry_point: Some(vertex_entry),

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
			// stencil mask. The others find their own depth already there where it
			// was drawn first, so the holes in a leaf aren't lit to be thrown away.
			depth_stencil: Some(depth_state(
				!variant.blend && !has_depth,
				if has_depth {
					wgpu::CompareFunction::Equal
				} else {
					wgpu::CompareFunction::LessEqual
				},
				pipelines.stencil,
				!variant.blend,
			)),
			multisample: wgpu::MultisampleState {
				alpha_to_coverage_enabled: alpha_covers,
				..pipelines.multisample
			},
			fragment: Some(wgpu::FragmentState {
				module: shader,
				entry_point: Some(fragment_entry),
				compilation_options: wgpu::PipelineCompilationOptions {
					constants: &constants,
					..wgpu::PipelineCompilationOptions::default()
				},
				targets: &targets,
			}),
			multiview_mask: pipelines.multiview_mask,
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

/// Static vertex and instance attribute slices for each varying packing tier.
fn mesh_buffer_attrs(
	varyings: Varyings,
	slim: bool,
) -> (
	&'static [wgpu::VertexAttribute],
	&'static [wgpu::VertexAttribute],
) {
	const FULL_VERTEX: [wgpu::VertexAttribute; 5] = wgpu::vertex_attr_array![
		0 => Float32x3,
		1 => Float32x3,
		2 => Float32x4,
		3 => Unorm8x4,
		15 => Snorm8x4,
	];
	const COMPACT_VERTEX: [wgpu::VertexAttribute; 3] = [
		wgpu::VertexAttribute {
			format: wgpu::VertexFormat::Float32x3,
			offset: std::mem::offset_of!(crate::asset::Vertex, position) as u64,
			shader_location: 0,
		},
		wgpu::VertexAttribute {
			format: wgpu::VertexFormat::Float32x3,
			offset: std::mem::offset_of!(crate::asset::Vertex, normal) as u64,
			shader_location: 1,
		},
		wgpu::VertexAttribute {
			format: wgpu::VertexFormat::Float32x2,
			offset: std::mem::offset_of!(crate::asset::Vertex, uv) as u64,
			shader_location: 2,
		},
	];
	const COMPACT_NORMAL_VERTEX: [wgpu::VertexAttribute; 4] = [
		COMPACT_VERTEX[0],
		COMPACT_VERTEX[1],
		COMPACT_VERTEX[2],
		wgpu::VertexAttribute {
			format: wgpu::VertexFormat::Snorm8x4,
			offset: std::mem::offset_of!(crate::asset::Vertex, tangent) as u64,
			shader_location: 15,
		},
	];
	const FULL_INSTANCE: [wgpu::VertexAttribute; 9] = wgpu::vertex_attr_array![
		4 => Float32x4, 5 => Float32x4, 6 => Float32x4, 7 => Float32x4,
		8 => Float32x4, 9 => Float32x4, 10 => Float32x4, 11 => Uint32x4,
		14 => Float32x4,
	];
	const COMPACT_INSTANCE: [wgpu::VertexAttribute; 5] = [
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
			offset: std::mem::offset_of!(crate::upload::InstanceRecord, params) as u64,
			shader_location: 11,
		},
	];

	let vertex = match varyings {
		Varyings::Compact => &COMPACT_VERTEX[..],
		Varyings::CompactNormal => &COMPACT_NORMAL_VERTEX[..],
		Varyings::Full => &FULL_VERTEX[..],
	};
	let instance = match (varyings, slim) {
		(Varyings::Compact | Varyings::CompactNormal, _) => &COMPACT_INSTANCE[..],
		(Varyings::Full, true) => &FULL_INSTANCE[..8],
		(Varyings::Full, false) => &FULL_INSTANCE[..],
	};
	(vertex, instance)
}

/// Vertex and fragment entry-point names for a mesh pipeline variant.
fn mesh_entry_points(
	varyings: Varyings,
	slim: bool,
	variant: Variant,
	is_gl: bool,
) -> (&'static str, &'static str) {
	let vertex = match (varyings, slim, variant.skinned) {
		(Varyings::Compact, _, true) => "vs_skinned_compact",
		(Varyings::Compact, _, false) => "vs_static_compact",
		(Varyings::CompactNormal, _, true) => "vs_skinned_compact_normal",
		(Varyings::CompactNormal, _, false) => "vs_static_compact_normal",
		(Varyings::Full, true, true) => "vs_skinned_slim",
		(Varyings::Full, true, false) => "vs_static_slim",
		(Varyings::Full, false, true) => "vs_skinned",
		(Varyings::Full, false, false) => "vs_static",
	};
	let fragment = match (varyings, slim, variant.coverage) {
		(Varyings::Compact, _, Coverage::Solid) => "fs_mesh_solid_compact",
		(Varyings::Compact, _, Coverage::Masked) => "fs_mesh_compact",
		(Varyings::Compact, _, Coverage::Covered) if is_gl => "fs_mesh_compact",
		(Varyings::Compact, _, Coverage::Covered) => "fs_mesh_covered_compact",
		(Varyings::CompactNormal, _, Coverage::Solid) => "fs_mesh_solid_compact_normal",
		(Varyings::CompactNormal, _, Coverage::Masked) => "fs_mesh_compact_normal",
		(Varyings::CompactNormal, _, Coverage::Covered) if is_gl => "fs_mesh_compact_normal",
		(Varyings::CompactNormal, _, Coverage::Covered) => "fs_mesh_covered_compact_normal",
		(Varyings::Full, true, Coverage::Solid) => "fs_mesh_solid_slim",
		(Varyings::Full, true, Coverage::Masked) => "fs_mesh_slim",
		(Varyings::Full, true, Coverage::Covered) if is_gl => "fs_mesh_slim",
		(Varyings::Full, true, Coverage::Covered) => "fs_mesh_covered_slim",
		(Varyings::Full, false, Coverage::Solid) => "fs_mesh_solid",
		(Varyings::Full, false, Coverage::Masked) => "fs_mesh",
		(Varyings::Full, false, Coverage::Covered) if is_gl => "fs_mesh",
		(Varyings::Full, false, Coverage::Covered) => "fs_mesh_covered",
	};
	(vertex, fragment)
}

#[cfg(test)]
mod tests {
	#[test]
	fn each_variant_has_a_place_of_its_own() {
		use super::Coverage;
		use super::MeshClass;
		use super::Variant;
		use super::Varyings;

		let variants = MeshClass::ALL.into_iter().flat_map(|class| {
			[false, true].into_iter().flat_map(move |probes| {
				Varyings::ALL.into_iter().flat_map(move |varyings| {
					Coverage::ALL.into_iter().flat_map(move |coverage| {
						Variant::all(class).map(move |variant| Variant {
							coverage,
							probes,
							varyings,
							..variant
						})
					})
				})
			})
		});
		assert!(
			variants
				.map(Variant::index)
				.eq(0..Variant::SETS * Variant::IN_SET)
		);
	}

	/// Swapping a model for its near or far version uploads no texture again.
	#[cfg(not(target_arch = "wasm32"))]
	#[test]
	fn a_model_takes_over_the_textures_of_the_one_it_replaces() {
		use std::sync::Arc;

		use crate::Asset;
		use crate::Gpu;

		let gpu = match Gpu::headless() {
			Ok(gpu) => gpu,
			Err(error) if error.is_unavailable() => return eprintln!("skipping: {error}"),
			Err(error) => panic!("{error}"),
		};
		let shared = gpu.shared();
		let upload =
			|asset: &Arc<Asset>| shared.asset(gpu.device(), gpu.queue(), gpu.capabilities(), asset);

		let near = Arc::new(Asset::textured_quad(1.0, 1.0, 1, 1, vec![9; 4], true));
		let far = Arc::new(Asset::clone(&near));
		let texture = Arc::downgrade(&upload(&near).textures[0]);

		// All in one frame.
		drop(near);
		let far = upload(&far);
		shared.sweep_uploads();

		assert_eq!(shared.asset_count(), 1);
		assert!(std::ptr::eq(texture.as_ptr(), &raw const *far.textures[0]));
	}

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

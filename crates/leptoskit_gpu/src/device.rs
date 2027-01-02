//! Process-wide GPU device creation, capability probing, render-tier
//! classification, and device-lost recovery.

use std::sync::Arc;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::Mutex;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::OnceLock;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;

/// Monotonic generation counter assigned to every newly created [`GpuDevice`].
/// Renderers compare `gpu.generation()` to detect device-lost recreation and
/// rebuild pipelines cleanly.
static NEXT_GENERATION: AtomicU64 = AtomicU64::new(1);

/// The graphics API to draw with.
///
/// [`Backend::Auto`] picks Metal on Apple platforms, Direct3D 12 on Windows,
/// Vulkan on Linux, OpenGL ES on Android, and WebGPU in the browser, falling
/// back to WebGL2 where the browser has no WebGPU. Android defaults to OpenGL
/// ES because some Vulkan drivers (the Solana Seeker's among them) reset the
/// GPU when the camera closes; apps that have tested their devices can choose
/// [`Backend::Vulkan`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Backend {
	/// The platform's default, as above.
	#[default]
	Auto,
	/// Metal (Apple platforms).
	Metal,
	/// Vulkan (Android, Linux, Windows).
	Vulkan,
	/// OpenGL ES (Android) or WebGL2 (the browser).
	Gl,
	/// Direct3D 12 (Windows).
	Dx12,
	/// WebGPU (the browser).
	WebGpu,
}

impl Backend {
	/// Parses a backend's name as an app's configuration writes it:
	/// `auto`, `metal`, `vulkan`, `gl` (or `gles`, `webgl`), `dx12`, or
	/// `webgpu`.
	#[must_use]
	pub fn from_name(name: &str) -> Option<Self> {
		Some(match name.to_ascii_lowercase().as_str() {
			"auto" | "" => Self::Auto,
			"metal" => Self::Metal,
			"vulkan" => Self::Vulkan,
			"gl" | "gles" | "opengl" | "webgl" | "webgl2" => Self::Gl,
			"dx12" | "d3d12" => Self::Dx12,
			"webgpu" => Self::WebGpu,
			_ => return None,
		})
	}

	/// The wgpu backends this choice allows on the current platform.
	#[must_use]
	pub const fn backends(self) -> wgpu::Backends {
		match self {
			Self::Auto => AUTO_BACKENDS,
			Self::Metal => wgpu::Backends::METAL,
			Self::Vulkan => wgpu::Backends::VULKAN,
			Self::Gl => wgpu::Backends::GL,
			Self::Dx12 => wgpu::Backends::DX12,
			Self::WebGpu => wgpu::Backends::BROWSER_WEBGPU,
		}
	}
}

/// What `Backend::Auto` allows on each platform.
const AUTO_BACKENDS: wgpu::Backends = if cfg!(target_arch = "wasm32") {
	wgpu::Backends::BROWSER_WEBGPU.union(wgpu::Backends::GL)
} else if cfg!(target_vendor = "apple") {
	wgpu::Backends::METAL
} else if cfg!(windows) {
	wgpu::Backends::DX12
} else if cfg!(target_os = "android") {
	wgpu::Backends::GL
} else {
	wgpu::Backends::VULKAN
};

/// Architectural capability tier of the active GPU device.
///
/// Renderers switch cleanly between modern compute/storage pipelines and
/// universal compatibility pipelines based on this tier.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RenderTier {
	/// Metal, Vulkan, Direct3D 12, or WebGPU: compute shaders, fragment storage
	/// buffers, clustered lighting, GPU skinning, HDR render targets, and
	/// analytic compute vector rasterization are available.
	Modern,
	/// WebGL2 or OpenGL ES 3.0 downlevel devices: no compute shaders or
	/// fragment storage buffers; renderers fall back to `Rgba32Float` data
	/// textures, CPU tessellation, and forward rendering.
	Compat,
}

/// Probed capabilities and limits of a [`GpuDevice`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[allow(
	clippy::struct_excessive_bools,
	reason = "flat GPU capability flags queried on hot render paths"
)]
pub struct Capabilities {
	/// High-level render tier (`Modern` vs `Compat`).
	pub tier: RenderTier,
	/// Active graphics backend.
	pub backend: wgpu::Backend,
	/// Adapter display name reported by the driver.
	pub adapter_name: String,
	/// Maximum 2D texture width/height supported by the device.
	pub max_texture_dimension_2d: u32,
	/// Maximum storage buffers usable per shader stage.
	pub max_storage_buffers_per_shader_stage: u32,
	/// Whether compute shaders are supported (`max_compute_workgroups_per_dimension > 0`).
	pub supports_compute: bool,
	/// Whether fragment shaders may read storage buffers.
	pub supports_storage_in_fragment: bool,
	/// Whether GPU timestamp queries are enabled on the device.
	pub supports_timestamps: bool,
	/// Whether `Rgba16Float` textures can be rendered to directly (HDR).
	pub supports_hdr_rgba16f_render: bool,
	/// Whether single-pass stereo `MULTIVIEW` is enabled (XR headsets).
	pub supports_multiview: bool,
	/// Whether bindless texture arrays are enabled.
	pub supports_texture_binding_array: bool,
	/// Whether `BCn` block-compressed textures (desktop) are enabled.
	pub supports_bc_compression: bool,
	/// Whether ASTC compressed textures (mobile/Apple) are enabled.
	pub supports_astc_compression: bool,
	/// Whether ETC2 compressed textures (mobile) are enabled.
	pub supports_etc2_compression: bool,
	/// Whether `multi_draw_indirect` is enabled.
	pub supports_multi_draw_indirect: bool,
	/// Whether `first_instance` works in indirect draws.
	pub supports_indirect_first_instance: bool,
}

impl Capabilities {
	/// Probes an adapter and its created device into a [`Capabilities`] snapshot.
	#[must_use]
	pub fn probe(adapter: &wgpu::Adapter, device: &wgpu::Device) -> Self {
		let info = adapter.get_info();
		let features = device.features();
		let limits = device.limits();
		let downlevel = adapter.get_downlevel_capabilities();

		let supports_compute = downlevel
			.flags
			.contains(wgpu::DownlevelFlags::COMPUTE_SHADERS)
			&& limits.max_compute_workgroups_per_dimension > 0;
		let supports_storage_in_fragment = downlevel
			.flags
			.contains(wgpu::DownlevelFlags::FRAGMENT_WRITABLE_STORAGE)
			|| (info.backend != wgpu::Backend::Gl
				&& limits.max_storage_buffers_per_shader_stage >= 4);

		let tier = classify_tier(
			info.backend,
			supports_compute,
			limits.max_storage_buffers_per_shader_stage,
		);

		let rgba16f = adapter.get_texture_format_features(wgpu::TextureFormat::Rgba16Float);
		let supports_hdr_rgba16f_render = rgba16f
			.allowed_usages
			.contains(wgpu::TextureUsages::RENDER_ATTACHMENT);

		Self {
			tier,
			backend: info.backend,
			adapter_name: info.name,
			max_texture_dimension_2d: limits.max_texture_dimension_2d,
			max_storage_buffers_per_shader_stage: limits.max_storage_buffers_per_shader_stage,
			supports_compute,
			supports_storage_in_fragment,
			supports_timestamps: features.contains(wgpu::Features::TIMESTAMP_QUERY),
			supports_hdr_rgba16f_render,
			supports_multiview: features.contains(wgpu::Features::MULTIVIEW),
			supports_texture_binding_array: features
				.contains(wgpu::Features::TEXTURE_BINDING_ARRAY),
			supports_bc_compression: features.contains(wgpu::Features::TEXTURE_COMPRESSION_BC),
			supports_astc_compression: features.contains(wgpu::Features::TEXTURE_COMPRESSION_ASTC),
			supports_etc2_compression: features.contains(wgpu::Features::TEXTURE_COMPRESSION_ETC2),
			supports_multi_draw_indirect: features
				.contains(wgpu::Features::MULTI_DRAW_INDIRECT_COUNT),
			supports_indirect_first_instance: features
				.contains(wgpu::Features::INDIRECT_FIRST_INSTANCE),
		}
	}

	/// Returns whether `self.tier == RenderTier::Modern`.
	#[must_use]
	pub const fn is_modern(&self) -> bool {
		matches!(self.tier, RenderTier::Modern)
	}
}

/// Pure tier classification helper (unit-testable without a live GPU).
#[must_use]
pub const fn classify_tier(
	backend: wgpu::Backend,
	supports_compute: bool,
	max_storage_buffers: u32,
) -> RenderTier {
	if matches!(backend, wgpu::Backend::Gl) || !supports_compute || max_storage_buffers < 4 {
		RenderTier::Compat
	} else {
		RenderTier::Modern
	}
}

/// Optional features requested opportunistically when the adapter supports them.
///
/// Intersecting this mask with `adapter.features()` guarantees device creation
/// never fails on lower-end or downlevel GPUs while unlocking HDR, timestamps,
/// stereo multiview, texture compression, and indirect rendering wherever
/// hardware supports them.
fn optional_features(adapter: &wgpu::Adapter) -> wgpu::Features {
	let desired = wgpu::Features::TIMESTAMP_QUERY
		| wgpu::Features::MULTIVIEW
		| wgpu::Features::TEXTURE_COMPRESSION_BC
		| wgpu::Features::TEXTURE_COMPRESSION_ASTC
		| wgpu::Features::TEXTURE_COMPRESSION_ETC2
		| wgpu::Features::MULTI_DRAW_INDIRECT_COUNT
		| wgpu::Features::INDIRECT_FIRST_INSTANCE
		| wgpu::Features::FLOAT32_FILTERABLE
		| wgpu::Features::BGRA8UNORM_STORAGE
		| wgpu::Features::DEPTH_CLIP_CONTROL
		| wgpu::Features::TEXTURE_BINDING_ARRAY
		| wgpu::Features::SAMPLED_TEXTURE_AND_STORAGE_BUFFER_ARRAY_NON_UNIFORM_INDEXING
		| wgpu::Features::PARTIALLY_BOUND_BINDING_ARRAY;
	adapter.features() & desired
}

/// Limits requested for `adapter`: WebGL2 defaults on GL backends, downlevel
/// defaults elsewhere, raised to the adapter's supported resolution and storage
/// buffer limits (for Modern tier).
fn negotiated_limits(adapter: &wgpu::Adapter) -> wgpu::Limits {
	let adapter_limits = adapter.limits();

	if adapter.get_info().backend == wgpu::Backend::Gl {
		wgpu::Limits::downlevel_webgl2_defaults().using_resolution(adapter_limits)
	} else {
		let mut limits =
			wgpu::Limits::downlevel_defaults().using_resolution(adapter_limits.clone());
		limits.max_storage_buffers_per_shader_stage =
			adapter_limits.max_storage_buffers_per_shader_stage.min(16);

		limits.max_storage_buffer_binding_size = adapter_limits
			.max_storage_buffer_binding_size
			.min(256 * 1024 * 1024);
		limits.max_compute_workgroup_storage_size = adapter_limits
			.max_compute_workgroup_storage_size
			.min(32 * 1024);
		limits.max_compute_invocations_per_workgroup = adapter_limits
			.max_compute_invocations_per_workgroup
			.min(256);
		limits.max_compute_workgroup_size_x = adapter_limits.max_compute_workgroup_size_x.min(256);
		limits.max_compute_workgroup_size_y = adapter_limits.max_compute_workgroup_size_y.min(256);
		limits.max_compute_workgroup_size_z = adapter_limits.max_compute_workgroup_size_z.min(64);
		limits.max_compute_workgroups_per_dimension = adapter_limits
			.max_compute_workgroups_per_dimension
			.min(65_535);
		limits.max_multiview_view_count = adapter_limits.max_multiview_view_count.min(4);

		limits
	}
}

/// Why a GPU operation or device initialization failed.
#[derive(Debug, thiserror::Error)]
pub enum GpuError {
	/// The system has no GPU adapter wgpu can use with the chosen backend.
	#[error("no GPU adapter is available: {0}")]
	NoAdapter(String),
	/// The adapter refused to create a device.
	#[error("the GPU device could not be created: {0}")]
	Device(String),
	/// The target is bigger than the GPU's largest texture.
	#[error("the target is {width}×{height} pixels, larger than the GPU limit of {limit}")]
	TooLarge {
		/// Requested width in pixels.
		width: u32,
		/// Requested height in pixels.
		height: u32,
		/// Maximum dimension the device allows.
		limit: u32,
	},
	/// Pixels can only be read back from 8-bit RGBA or BGRA formats.
	#[error("pixels cannot be read back from the {0:?} format")]
	UnsupportedFormat(wgpu::TextureFormat),
	/// Reading pixels back from the GPU failed.
	#[error("reading the pixels back failed: {0}")]
	Readback(String),
	/// A target's views or surface capabilities are malformed.
	#[error("the target is malformed: {0}")]
	Target(&'static str),
	/// The GPU device was lost and must be recreated.
	#[error("the GPU device was lost: {0}")]
	DeviceLost(String),
}

impl GpuError {
	/// Whether the error means there is no usable GPU, rather than a problem
	/// with the scene or target.
	#[must_use]
	pub const fn is_unavailable(&self) -> bool {
		matches!(self, Self::NoAdapter(_) | Self::Device(_))
	}
}

/// A shared GPU device, its queue, probed [`Capabilities`], and device-lost
/// status. Cloning is an `Arc` increment.
#[derive(Clone)]
pub struct GpuDevice(Arc<GpuDeviceInner>);

struct GpuDeviceInner {
	instance: wgpu::Instance,
	adapter: wgpu::Adapter,
	device: wgpu::Device,
	queue: wgpu::Queue,
	capabilities: Capabilities,
	generation: u64,
	lost: Arc<AtomicBool>,
}

impl std::fmt::Debug for GpuDevice {
	fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		formatter
			.debug_struct("GpuDevice")
			.field("adapter", &self.0.capabilities.adapter_name)
			.field("backend", &self.0.capabilities.backend)
			.field("tier", &self.0.capabilities.tier)
			.field("generation", &self.0.generation)
			.field("lost", &self.is_lost())
			.finish_non_exhaustive()
	}
}

impl GpuDevice {
	/// Finds an adapter for `backend` (compatible with `surface`, when given)
	/// and creates a device on it.
	pub async fn request(
		backend: Backend,
		surface: Option<&wgpu::Surface<'_>>,
	) -> Result<Self, GpuError> {
		let instance = Self::instance(backend).await;
		Self::request_on(instance, surface).await
	}

	/// Creates a `wgpu::Instance` for `backend`. In the browser it detects
	/// WebGPU and falls back to WebGL2.
	#[allow(clippy::unused_async, clippy::unused_async_trait_impl)]
	pub async fn instance(backend: Backend) -> wgpu::Instance {
		let descriptor = wgpu::InstanceDescriptor {
			backends: backend.backends(),
			..wgpu::InstanceDescriptor::new_without_display_handle_from_env()
		};
		#[cfg(target_arch = "wasm32")]
		{
			wgpu::util::new_instance_with_webgpu_detection(descriptor).await
		}
		#[cfg(not(target_arch = "wasm32"))]
		{
			wgpu::Instance::new(descriptor)
		}
	}

	/// Creates a device on an instance the caller already made.
	pub async fn request_on(
		instance: wgpu::Instance,
		surface: Option<&wgpu::Surface<'_>>,
	) -> Result<Self, GpuError> {
		let adapter = instance
			.request_adapter(&wgpu::RequestAdapterOptions {
				power_preference: wgpu::PowerPreference::HighPerformance,
				compatible_surface: surface,
				..wgpu::RequestAdapterOptions::default()
			})
			.await
			.map_err(|error| GpuError::NoAdapter(error.to_string()))?;

		let required_features = optional_features(&adapter);
		let required_limits = negotiated_limits(&adapter);

		let (device, queue) = adapter
			.request_device(&wgpu::DeviceDescriptor {
				label: Some("leptoskit_gpu"),
				required_features,
				required_limits,
				..wgpu::DeviceDescriptor::default()
			})
			.await
			.map_err(|error| GpuError::Device(error.to_string()))?;

		let gpu = Self::from_parts(instance, adapter, device, queue);
		let caps = gpu.capabilities();
		log::info!(
			target: leptoskit_log::target::GPU,
			"created shared GPU device on {} ({:?}, tier={:?}, gen={})",
			caps.adapter_name,
			caps.backend,
			caps.tier,
			gpu.generation()
		);
		Ok(gpu)
	}

	/// Wraps a device the host already owns (for example, one an OpenXR runtime
	/// created).
	#[must_use]
	pub fn from_parts(
		instance: wgpu::Instance,
		adapter: wgpu::Adapter,
		device: wgpu::Device,
		queue: wgpu::Queue,
	) -> Self {
		let capabilities = Capabilities::probe(&adapter, &device);
		let generation = NEXT_GENERATION.fetch_add(1, Ordering::Relaxed);
		let lost = Arc::new(AtomicBool::new(false));
		let lost_flag = Arc::clone(&lost);
		device.set_device_lost_callback(move |reason, message| {
			lost_flag.store(true, Ordering::Release);
			log::error!(
				target: leptoskit_log::target::GPU,
				"the GPU device (gen={generation}) was lost ({reason:?}): {message}"
			);
		});
		Self(Arc::new(GpuDeviceInner {
			instance,
			adapter,
			device,
			queue,
			capabilities,
			generation,
			lost,
		}))
	}

	/// Creates a headless device with no window, for offscreen rendering and tests.
	#[cfg(not(target_arch = "wasm32"))]
	pub fn headless() -> Result<Self, GpuError> {
		pollster::block_on(async {
			let instance = wgpu::Instance::new(
				wgpu::InstanceDescriptor::new_without_display_handle_from_env(),
			);
			Self::request_on(instance, None).await
		})
	}

	/// The `wgpu::Instance` surfaces are created from.
	#[must_use]
	pub fn wgpu_instance(&self) -> &wgpu::Instance {
		&self.0.instance
	}

	/// The adapter backing this device.
	#[must_use]
	pub fn adapter(&self) -> &wgpu::Adapter {
		&self.0.adapter
	}

	/// The `wgpu::Device`.
	#[must_use]
	pub fn device(&self) -> &wgpu::Device {
		&self.0.device
	}

	/// The `wgpu::Queue`.
	#[must_use]
	pub fn queue(&self) -> &wgpu::Queue {
		&self.0.queue
	}

	/// Probed [`Capabilities`] of this device.
	#[must_use]
	pub fn capabilities(&self) -> &Capabilities {
		&self.0.capabilities
	}

	/// Render tier (`Modern` vs `Compat`).
	#[must_use]
	pub fn tier(&self) -> RenderTier {
		self.0.capabilities.tier
	}

	/// Active graphics backend.
	#[must_use]
	pub fn backend(&self) -> wgpu::Backend {
		self.0.capabilities.backend
	}

	/// Monotonic generation id of this device; increments on device recreation
	/// after device loss.
	#[must_use]
	pub fn generation(&self) -> u64 {
		self.0.generation
	}

	/// Whether the driver has reported this device lost.
	#[must_use]
	pub fn is_lost(&self) -> bool {
		self.0.lost.load(Ordering::Acquire)
	}

	/// Marks this device as lost (for recovery tests or when a surface reports
	/// unrecoverable device loss).
	pub fn mark_lost(&self) {
		self.0.lost.store(true, Ordering::Release);
	}

	/// Whether `other` points to the exact same underlying device.
	#[must_use]
	pub fn same_device(&self, other: &Self) -> bool {
		Arc::ptr_eq(&self.0, &other.0)
	}

	/// Returns the highest supported MSAA sample count (4 or 1) for
	/// `color_format` paired with an optional `depth_format`.
	///
	/// Prevents panics on WebGL2 / mobile GPUs where 4× MSAA is unsupported for
	/// a given format combination.
	#[must_use]
	pub fn samples(
		&self,
		color_format: wgpu::TextureFormat,
		depth_format: Option<wgpu::TextureFormat>,
	) -> u32 {
		let color_flags = self
			.0
			.adapter
			.get_texture_format_features(color_format)
			.flags;

		if !color_flags.sample_count_supported(4) {
			return 1;
		}

		if let Some(depth) = depth_format {
			let depth_flags = self.0.adapter.get_texture_format_features(depth).flags;

			if !depth_flags.sample_count_supported(4) {
				return 1;
			}
		}

		4
	}
}

/// Process-wide GPU hub sharing one `wgpu::Instance` and [`GpuDevice`] across
/// every renderer (`leptoskit_canvas`, `leptoskit_3d`, `leptoskit_rive`,
/// `leptoskit_game`) with automatic device-lost recovery.
#[cfg(not(target_arch = "wasm32"))]
pub struct GpuHub {
	backend: Mutex<Backend>,
	instance: OnceLock<wgpu::Instance>,
	device: Mutex<Option<GpuDevice>>,
}

#[cfg(not(target_arch = "wasm32"))]
impl Default for GpuHub {
	fn default() -> Self {
		Self::new()
	}
}

#[cfg(not(target_arch = "wasm32"))]
impl GpuHub {
	/// Creates an uninitialized hub (tests construct their own; apps use
	/// [`GpuHub::global`]).
	#[must_use]
	pub fn new() -> Self {
		Self {
			backend: Mutex::new(Backend::Auto),
			instance: OnceLock::new(),
			device: Mutex::new(None),
		}
	}

	/// The process-wide shared GPU hub.
	#[must_use]
	pub fn global() -> &'static Self {
		static HUB: OnceLock<GpuHub> = OnceLock::new();
		HUB.get_or_init(Self::new)
	}

	/// Selects the graphics backend. Takes effect only before the instance is
	/// initialized; returns whether the selection was applied.
	pub fn set_backend(&self, backend: Backend) -> bool {
		if self.instance.get().is_some() {
			return false;
		}
		*lock(&self.backend) = backend;
		true
	}

	/// Returns the currently configured backend.
	#[must_use]
	pub fn backend(&self) -> Backend {
		*lock(&self.backend)
	}

	/// The shared `wgpu::Instance`, created lazily on first call.
	#[must_use]
	pub fn instance(&self) -> &wgpu::Instance {
		self.instance
			.get_or_init(|| pollster::block_on(GpuDevice::instance(*lock(&self.backend))))
	}

	/// Returns the shared [`GpuDevice`], creating it on first use or recreating
	/// it automatically if the previous device was lost.
	pub fn device(&self, surface: Option<&wgpu::Surface<'_>>) -> Result<GpuDevice, GpuError> {
		let mut guard = lock(&self.device);

		if let Some(existing) = &*guard {
			if !existing.is_lost() {
				return Ok(existing.clone());
			}

			log::warn!(
				target: leptoskit_log::target::GPU,
				"recreating shared GPU device after device loss (previous gen={})",
				existing.generation()
			);
			*guard = None;
		}

		let created = pollster::block_on(GpuDevice::request_on(self.instance().clone(), surface))?;
		*guard = Some(created.clone());
		Ok(created)
	}

	/// Drops the cached device if it matches `device`, so the next caller
	/// initializes a fresh one.
	pub fn invalidate(&self, device: &GpuDevice) {
		let mut guard = lock(&self.device);

		if guard
			.as_ref()
			.is_some_and(|existing| existing.same_device(device))
		{
			*guard = None;
		}
	}
}

#[cfg(not(target_arch = "wasm32"))]
fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
	mutex
		.lock()
		.unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn backend_from_name_parses_all_aliases() {
		assert_eq!(Backend::from_name(""), Some(Backend::Auto));
		assert_eq!(Backend::from_name("auto"), Some(Backend::Auto));
		assert_eq!(Backend::from_name("METAL"), Some(Backend::Metal));
		assert_eq!(Backend::from_name("vulkan"), Some(Backend::Vulkan));
		assert_eq!(Backend::from_name("gles"), Some(Backend::Gl));
		assert_eq!(Backend::from_name("webgl2"), Some(Backend::Gl));
		assert_eq!(Backend::from_name("d3d12"), Some(Backend::Dx12));
		assert_eq!(Backend::from_name("webgpu"), Some(Backend::WebGpu));

		assert_eq!(Backend::from_name("software"), None);
	}

	#[test]
	fn render_tier_classifies_modern_vs_compat() {
		assert_eq!(
			classify_tier(wgpu::Backend::Metal, true, 8),
			RenderTier::Modern
		);
		assert_eq!(
			classify_tier(wgpu::Backend::Vulkan, true, 8),
			RenderTier::Modern
		);
		assert_eq!(
			classify_tier(wgpu::Backend::Dx12, true, 8),
			RenderTier::Modern
		);
		assert_eq!(
			classify_tier(wgpu::Backend::BrowserWebGpu, true, 8),
			RenderTier::Modern
		);
		assert_eq!(
			classify_tier(wgpu::Backend::Gl, true, 8),
			RenderTier::Compat
		);
		assert_eq!(
			classify_tier(wgpu::Backend::Vulkan, false, 8),
			RenderTier::Compat
		);
		assert_eq!(
			classify_tier(wgpu::Backend::Vulkan, true, 0),
			RenderTier::Compat
		);
	}

	#[test]
	fn gpu_hub_allows_backend_override_only_before_init() {
		let hub = GpuHub::new();
		assert_eq!(hub.backend(), Backend::Auto);
		assert!(hub.set_backend(Backend::Vulkan));
		assert_eq!(hub.backend(), Backend::Vulkan);
		let _ = hub.instance();
		assert!(!hub.set_backend(Backend::Gl));
		assert_eq!(hub.backend(), Backend::Vulkan);
	}

	#[test]
	fn depth_stencil_format_guarantees_4x_msaa_without_optional_features() {
		let format = wgpu::TextureFormat::Depth24PlusStencil8;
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
	}

	#[test]
	fn gpu_error_availability_classification() {
		assert!(GpuError::NoAdapter("none".into()).is_unavailable());
		assert!(GpuError::Device("denied".into()).is_unavailable());
		assert!(!GpuError::DeviceLost("reset".into()).is_unavailable());
		assert!(
			!GpuError::TooLarge {
				width: 10,
				height: 10,
				limit: 8
			}
			.is_unavailable()
		);
	}
}

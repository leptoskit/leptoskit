//! Process-wide retained canvas registry sharing [`leptoskit_gpu::GpuHub`].

use std::collections::HashMap;
use std::sync::Mutex;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::OnceLock;

use crate::model::Scene;
use crate::protocol::CanvasId;
use crate::protocol::CanvasOp;
use crate::protocol::DecodeError;
use crate::protocol::MAX_CANVASES;
use crate::protocol::RetainedCanvas;
use crate::renderer::Error;
#[cfg(not(target_arch = "wasm32"))]
use crate::renderer::Renderer;

/// Why a [`CanvasHub`] operation failed.
#[derive(Debug, thiserror::Error)]
pub enum HubError {
	/// Creating a new canvas would exceed [`MAX_CANVASES`].
	#[error("canvas limit of {MAX_CANVASES} reached")]
	TooManyCanvases,
	/// Decoding a binary `LK2D` batch failed.
	#[error("invalid canvas op batch: {0}")]
	Decode(#[from] DecodeError),
	/// The requested canvas id does not exist.
	#[error("canvas {0} does not exist")]
	NotFound(CanvasId),
	/// Rendering failed on the GPU.
	#[error(transparent)]
	Render(#[from] Error),
}

#[cfg(not(target_arch = "wasm32"))]
enum DeviceSource {
	Global,
	Local(leptoskit_gpu::GpuHub),
}

#[cfg(not(target_arch = "wasm32"))]
impl DeviceSource {
	fn hub(&self) -> &leptoskit_gpu::GpuHub {
		match self {
			Self::Global => leptoskit_gpu::GpuHub::global(),
			Self::Local(hub) => hub,
		}
	}
}

/// Host registry mapping [`CanvasId`] to its retained 2D display list and
/// sharing the process's [`leptoskit_gpu::GpuHub`].
pub struct CanvasHub {
	canvases: Mutex<HashMap<CanvasId, RetainedCanvas>>,
	#[cfg(not(target_arch = "wasm32"))]
	device_source: DeviceSource,
}

impl Default for CanvasHub {
	fn default() -> Self {
		Self::new()
	}
}

impl CanvasHub {
	/// The process-wide hub, sharing [`leptoskit_gpu::GpuHub::global`] with
	/// 3D scenes and all native canvas views.
	#[cfg(not(target_arch = "wasm32"))]
	pub fn global() -> &'static Self {
		static HUB: OnceLock<CanvasHub> = OnceLock::new();
		HUB.get_or_init(|| Self {
			canvases: Mutex::new(HashMap::new()),
			device_source: DeviceSource::Global,
		})
	}

	/// An isolated hub for tests or standalone embeds.
	#[must_use]
	pub fn new() -> Self {
		Self {
			canvases: Mutex::new(HashMap::new()),
			#[cfg(not(target_arch = "wasm32"))]
			device_source: DeviceSource::Local(leptoskit_gpu::GpuHub::new()),
		}
	}

	/// Applies `ops` to `id`, creating the canvas entry if it does not yet
	/// exist (up to [`MAX_CANVASES`]), and returns the new generation.
	pub fn apply_ops(&self, id: CanvasId, ops: &[CanvasOp]) -> Result<u64, HubError> {
		let mut guard = self
			.canvases
			.lock()
			.unwrap_or_else(std::sync::PoisonError::into_inner);

		if !guard.contains_key(&id) && guard.len() >= MAX_CANVASES {
			return Err(HubError::TooManyCanvases);
		}

		let canvas = guard.entry(id).or_default();
		canvas.apply(ops);
		Ok(canvas.generation())
	}

	/// Decodes and applies a binary `LK2D` op batch to `id`.
	pub fn apply_binary(&self, id: CanvasId, bytes: &[u8]) -> Result<u64, HubError> {
		let ops = crate::protocol::decode_ops(bytes)?;
		self.apply_ops(id, &ops)
	}

	/// Replaces `id`'s active scene directly and returns the new generation.
	pub fn set_scene(&self, id: CanvasId, scene: Scene) -> Result<u64, HubError> {
		let mut guard = self
			.canvases
			.lock()
			.unwrap_or_else(std::sync::PoisonError::into_inner);

		if !guard.contains_key(&id) && guard.len() >= MAX_CANVASES {
			return Err(HubError::TooManyCanvases);
		}

		let canvas = guard.entry(id).or_default();
		canvas.set_scene(scene);
		Ok(canvas.generation())
	}

	/// Removes a canvas and releases its retained paths and pictures.
	pub fn remove(&self, id: CanvasId) -> bool {
		let mut guard = self
			.canvases
			.lock()
			.unwrap_or_else(std::sync::PoisonError::into_inner);
		guard.remove(&id).is_some()
	}

	/// Current generation of `id`, or `None` if it does not exist.
	#[must_use]
	pub fn generation(&self, id: CanvasId) -> Option<u64> {
		let guard = self
			.canvases
			.lock()
			.unwrap_or_else(std::sync::PoisonError::into_inner);
		guard.get(&id).map(RetainedCanvas::generation)
	}

	/// Resolves and clones `(generation, sanitized_scene)` for `id` so GPU
	/// rendering runs outside the registry lock.
	#[must_use]
	pub fn snapshot(&self, id: CanvasId) -> Option<(u64, Scene)> {
		let mut guard = self
			.canvases
			.lock()
			.unwrap_or_else(std::sync::PoisonError::into_inner);
		let canvas = guard.get_mut(&id)?;
		let generation = canvas.generation();
		let scene = canvas.scene().clone();
		Some((generation, scene))
	}

	/// Renders `id` offscreen on the hub's shared [`leptoskit_gpu::GpuDevice`]
	/// and returns premultiplied RGBA8 pixels.
	#[cfg(not(target_arch = "wasm32"))]
	pub fn render_to_rgba(
		&self,
		id: CanvasId,
		width: u32,
		height: u32,
		scale: f32,
	) -> Result<Vec<u8>, HubError> {
		let (_, scene) = self.snapshot(id).ok_or(HubError::NotFound(id))?;
		let gpu = self
			.device_source
			.hub()
			.device(None)
			.map_err(|error| match error {
				leptoskit_gpu::GpuError::NoAdapter(msg) => HubError::Render(Error::NoAdapter(msg)),
				other => HubError::Render(Error::Device(other.to_string())),
			})?;

		let mut renderer = Renderer::from_gpu(&gpu, wgpu::TextureFormat::Rgba8Unorm);
		Ok(renderer.render_to_rgba(&scene, width, height, scale)?)
	}
}

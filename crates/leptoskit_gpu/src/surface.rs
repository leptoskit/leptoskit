//! Shared surface format selection, composite alpha mode policy, configuration,
//! and frame acquisition across macOS, iOS, Android, Linux, Windows, and Web.

use crate::GpuDevice;
use crate::GpuError;

/// Options controlling how a [`wgpu::Surface`] is configured.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SurfaceOptions {
	/// Prefer an HDR (`Rgba16Float`) swapchain when the surface and adapter
	/// support it.
	pub prefer_hdr: bool,
	/// Present mode (defaults to `PresentMode::Fifo` for tear-free vsync).
	pub present_mode: wgpu::PresentMode,
	/// Maximum frames queued ahead (defaults to `2`).
	pub desired_maximum_frame_latency: u32,
	/// Additional texture usages beyond `RENDER_ATTACHMENT`.
	pub extra_usage: wgpu::TextureUsages,
}

impl Default for SurfaceOptions {
	fn default() -> Self {
		Self {
			prefer_hdr: false,
			present_mode: wgpu::PresentMode::Fifo,
			desired_maximum_frame_latency: 2,
			extra_usage: wgpu::TextureUsages::empty(),
		}
	}
}

/// How a surface on `backend` composites over what is behind its view, chosen
/// from the modes it lists: premultiplied wherever supported, so transparent
/// canvases and 3D scenes composite cleanly over native UI and web pages.
///
/// - Browser WebGPU always accepts `PreMultiplied` even though wgpu reports
///   only `Opaque` in `capabilities.alpha_modes`.
/// - `CAMetalLayer` lists only `Opaque` and `PostMultiplied`; selecting
///   `PostMultiplied` keeps `isOpaque = false` so premultiplied colours blend
///   over views behind the layer.
#[must_use]
pub fn surface_alpha_mode(
	backend: wgpu::Backend,
	listed: &[wgpu::CompositeAlphaMode],
) -> wgpu::CompositeAlphaMode {
	if backend == wgpu::Backend::BrowserWebGpu {
		return wgpu::CompositeAlphaMode::PreMultiplied;
	}

	if backend == wgpu::Backend::Metal
		&& !listed.contains(&wgpu::CompositeAlphaMode::PreMultiplied)
		&& listed.contains(&wgpu::CompositeAlphaMode::PostMultiplied)
	{
		return wgpu::CompositeAlphaMode::PostMultiplied;
	}

	[
		wgpu::CompositeAlphaMode::PreMultiplied,
		wgpu::CompositeAlphaMode::Inherit,
	]
	.into_iter()
	.find(|mode| listed.contains(mode))
	.unwrap_or(wgpu::CompositeAlphaMode::Auto)
}

/// Picks the best surface texture format from `listed`:
/// - `Rgba16Float` when `prefer_hdr` is set and supported;
/// - otherwise `Bgra8Unorm` or `Rgba8Unorm` (so sRGB/browser-style blending
///   matches across platforms);
/// - otherwise the first advertised format.
#[must_use]
pub fn preferred_surface_format(
	listed: &[wgpu::TextureFormat],
	prefer_hdr: bool,
) -> Option<wgpu::TextureFormat> {
	if prefer_hdr && listed.contains(&wgpu::TextureFormat::Rgba16Float) {
		return Some(wgpu::TextureFormat::Rgba16Float);
	}

	listed
		.iter()
		.copied()
		.find(|format| {
			matches!(
				format,
				wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Rgba8Unorm
			)
		})
		.or_else(|| listed.first().copied())
}

/// Builds a [`wgpu::SurfaceConfiguration`] and configures `surface` on `gpu`.
pub fn configure_surface(
	gpu: &GpuDevice,
	surface: &wgpu::Surface<'_>,
	width: u32,
	height: u32,
	options: SurfaceOptions,
) -> Result<wgpu::SurfaceConfiguration, GpuError> {
	let capabilities = surface.get_capabilities(gpu.adapter());
	let format = preferred_surface_format(&capabilities.formats, options.prefer_hdr)
		.ok_or(GpuError::Target("the surface supports no format"))?;
	let alpha_mode = surface_alpha_mode(gpu.backend(), &capabilities.alpha_modes);
	let present_mode = if capabilities.present_modes.contains(&options.present_mode) {
		options.present_mode
	} else {
		wgpu::PresentMode::Fifo
	};

	let limit = gpu.capabilities().max_texture_dimension_2d.max(1);
	let config = wgpu::SurfaceConfiguration {
		usage: wgpu::TextureUsages::RENDER_ATTACHMENT | options.extra_usage,
		format,
		width: width.clamp(1, limit),
		height: height.clamp(1, limit),
		present_mode,
		desired_maximum_frame_latency: options.desired_maximum_frame_latency,
		alpha_mode,
		view_formats: Vec::new(),
		color_space: wgpu::SurfaceColorSpace::Auto,
	};
	surface.configure(gpu.device(), &config);
	Ok(config)
}

/// Result of acquiring the next frame texture from a [`wgpu::Surface`].
pub enum FrameAcquire {
	/// A frame texture is ready to render into and present.
	Ready(wgpu::SurfaceTexture),
	/// The surface was outdated or lost and has been reconfigured; retry on the
	/// next display link tick.
	Reconfigured,
	/// Acquisition timed out or was occluded; skip this tick cleanly.
	Skip,
}

/// Acquires the next frame texture from `surface`, automatically reconfiguring
/// on `Outdated` or `Lost`.
pub fn acquire_frame(
	gpu: &GpuDevice,
	surface: &wgpu::Surface<'_>,
	config: &wgpu::SurfaceConfiguration,
) -> FrameAcquire {
	match surface.get_current_texture() {
		wgpu::CurrentSurfaceTexture::Success(texture)
		| wgpu::CurrentSurfaceTexture::Suboptimal(texture) => FrameAcquire::Ready(texture),
		wgpu::CurrentSurfaceTexture::Outdated => {
			log::debug!(
				target: leptoskit_log::target::GPU,
				"the surface is outdated; configuring it again"
			);
			surface.configure(gpu.device(), config);
			FrameAcquire::Reconfigured
		}
		wgpu::CurrentSurfaceTexture::Lost => {
			log::warn!(
				target: leptoskit_log::target::GPU,
				"the surface was lost; restoring it at {}×{}",
				config.width,
				config.height
			);
			surface.configure(gpu.device(), config);
			FrameAcquire::Reconfigured
		}
		_ => FrameAcquire::Skip,
	}
}

#[cfg(test)]
mod tests {
	use wgpu::Backend;
	use wgpu::CompositeAlphaMode;
	use wgpu::TextureFormat;

	use super::preferred_surface_format;
	use super::surface_alpha_mode;

	#[test]
	fn browser_canvases_composite_premultiplied_though_wgpu_lists_opaque() {
		assert_eq!(
			surface_alpha_mode(Backend::BrowserWebGpu, &[CompositeAlphaMode::Opaque]),
			CompositeAlphaMode::PreMultiplied
		);
	}

	#[test]
	fn other_surfaces_take_the_best_mode_they_list() {
		assert_eq!(
			surface_alpha_mode(
				Backend::Metal,
				&[
					CompositeAlphaMode::Opaque,
					CompositeAlphaMode::PostMultiplied
				]
			),
			CompositeAlphaMode::PostMultiplied
		);
		assert_eq!(
			surface_alpha_mode(
				Backend::Vulkan,
				&[CompositeAlphaMode::Opaque, CompositeAlphaMode::Inherit]
			),
			CompositeAlphaMode::Inherit
		);
		assert_eq!(
			surface_alpha_mode(
				Backend::Vulkan,
				&[
					CompositeAlphaMode::Opaque,
					CompositeAlphaMode::PostMultiplied
				]
			),
			CompositeAlphaMode::Auto
		);
		assert_eq!(
			surface_alpha_mode(Backend::Gl, &[CompositeAlphaMode::Opaque]),
			CompositeAlphaMode::Auto
		);
	}

	#[test]
	fn preferred_surface_format_handles_sdr_and_hdr() {
		let formats = [
			TextureFormat::Bgra8UnormSrgb,
			TextureFormat::Bgra8Unorm,
			TextureFormat::Rgba16Float,
		];
		assert_eq!(
			preferred_surface_format(&formats, false),
			Some(TextureFormat::Bgra8Unorm)
		);
		assert_eq!(
			preferred_surface_format(&formats, true),
			Some(TextureFormat::Rgba16Float)
		);
		assert_eq!(
			preferred_surface_format(&[TextureFormat::Bgra8UnormSrgb], true),
			Some(TextureFormat::Bgra8UnormSrgb)
		);
		assert_eq!(preferred_surface_format(&[], false), None);
	}
}

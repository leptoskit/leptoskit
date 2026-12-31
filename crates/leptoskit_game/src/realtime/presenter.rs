//! Draws a scene into the next picture of a wgpu surface.
//!
//! A surface goes away more often than a device: a window moves to another
//! GPU, a laptop sleeps, a driver restarts. [`Presenter`] fixes what it can by
//! itself and reports the rest as an [`Outcome`], because only the platform
//! can make another surface or device. The scene is not on the GPU, so
//! [`Presenter::into_scene`] carries it, animations and all, to the next one.

use std::time::Duration;

use leptoskit_3d::FrameStats;
use leptoskit_3d::Gpu;
use leptoskit_3d::GpuDevice;
use leptoskit_3d::RenderTarget;
use leptoskit_3d::RenderTier;
use leptoskit_3d::Renderer;
use leptoskit_3d::water::Water;
use leptoskit_3d::wgpu;
use leptoskit_canvas::leptoskit_gpu::SurfaceOptions;
use leptoskit_canvas::leptoskit_gpu::configure_surface;

use super::Clock;
#[cfg(not(target_arch = "wasm32"))]
use super::upscale::Upscaler;
use crate::Error;
use crate::render3d::Render3dSettings;
use crate::water;
use crate::world::World;

/// The least of a surface's resolution to draw at, each way. Less is a smear.
const LOWEST_RESOLUTION: f32 = 0.1;

/// How a frame ended.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Outcome {
	/// It is on its way to the display.
	Presented(FrameStats),
	/// The surface had no picture to draw into this time: it has no area, or is
	/// changing size, or took too long. The next frame may have one.
	Skipped,
	/// Nothing of the surface can be seen, so it gives no pictures out.
	Covered,
	/// The surface is gone and needs [`Presenter::replace_surface`].
	SurfaceLost,
	/// The GPU device is gone, and everything on it. The scene needs another
	/// presenter.
	DeviceLost,
}

/// A frame's picture, for drawing over the scene in it. In a page nothing
/// does: the browser lays the DOM over the canvas.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub(crate) struct Picture<'a> {
	pub gpu: &'a GpuDevice,
	pub view: &'a wgpu::TextureView,
	pub config: &'a wgpu::SurfaceConfiguration,
}

/// A surface, the device that draws into it, and the renderer on that device.
pub(crate) struct Presenter {
	/// `None` only while it is being replaced.
	surface: Option<wgpu::Surface<'static>>,
	config: wgpu::SurfaceConfiguration,
	/// Whether `config` changed since the surface was given it.
	stale: bool,
	/// The size asked for. A surface cannot be configured with no area.
	size: (u32, u32),
	/// How much of that the 3D picture is drawn at, each way.
	resolution: f32,
	renderer: Renderer,
	/// Kept once the picture has been smaller than the surface.
	#[cfg(not(target_arch = "wasm32"))]
	upscaler: Option<Upscaler>,
	warned_shadows: bool,
	warned_lights: bool,
}

impl Presenter {
	/// Draws `scene` into `surface`, `size` pixels large, with `device`.
	pub(crate) fn new(
		surface: wgpu::Surface<'static>,
		device: GpuDevice,
		size: (u32, u32),
		present_mode: wgpu::PresentMode,
		scene: leptoskit_3d::World,
	) -> Result<Self, Error> {
		let config = configure(&surface, &device, size, present_mode)?;
		let mut renderer = Renderer::with_world(&Gpu::from_device(device), scene);
		renderer.set_gpu_timing(true);

		Ok(Self {
			surface: Some(surface),
			config,
			stale: false,
			size,
			resolution: 1.0,
			renderer,
			#[cfg(not(target_arch = "wasm32"))]
			upscaler: None,
			warned_shadows: false,
			warned_lights: false,
		})
	}

	/// Lets the surface and the device go, keeping the scene for the presenter
	/// that takes over.
	pub(crate) fn into_scene(self) -> leptoskit_3d::World {
		self.renderer.into_world()
	}

	/// Draws into the surface `make` returns from now on. The old one is
	/// dropped first: some platforms allow a window only one.
	#[cfg(not(target_arch = "wasm32"))]
	pub(crate) fn replace_surface(
		&mut self,
		make: impl FnOnce(&wgpu::Instance) -> Result<wgpu::Surface<'static>, Error>,
	) -> Result<(), Error> {
		self.surface = None;
		let device = self.renderer.gpu().gpu_device();
		let surface = make(device.wgpu_instance())?;
		self.config = configure(&surface, device, self.size, self.config.present_mode)?;
		self.stale = false;
		self.surface = Some(surface);
		Ok(())
	}

	/// The scene, to bring up to date.
	pub(crate) fn scene_mut(&mut self) -> &mut leptoskit_3d::World {
		self.renderer.world_mut()
	}

	/// Moves the scene's animations on.
	pub(crate) fn catch_up(&mut self, seconds: f64) {
		self.renderer.catch_up(seconds);
	}

	/// How long the GPU spent on a recent frame, where it says, and how many
	/// frames ago that was.
	pub(crate) fn gpu_time(&self) -> Option<(u64, Duration)> {
		let time = self.renderer.gpu_time()?;
		Some((self.renderer.frames() - time.frame, time.duration))
	}

	/// The device in use.
	pub(crate) fn device(&self) -> &GpuDevice {
		self.renderer.gpu().gpu_device()
	}

	/// Sets the size of the surface from the next frame on.
	pub(crate) fn resize(&mut self, size: (u32, u32)) {
		self.size = size;
		self.fit();
	}

	/// Sets how much of the surface's resolution the 3D picture is drawn at,
	/// each way, from the next frame on.
	pub(crate) fn set_resolution(&mut self, resolution: f32) {
		let resolution = if resolution.is_finite() {
			resolution.clamp(LOWEST_RESOLUTION, 1.0)
		} else {
			1.0
		};

		if resolution.to_bits() != self.resolution.to_bits() {
			self.resolution = resolution;
			self.fit();
		}
	}

	fn fit(&mut self) {
		// The browser stretches a canvas that has fewer pixels than its box, and
		// nothing else is drawn on it. A window's interface needs every pixel.
		let size = if cfg!(target_arch = "wasm32") {
			scaled(self.size, self.resolution)
		} else {
			self.size
		};
		let (width, height) = bounded(size, self.device());

		if (width, height) != (self.config.width, self.config.height) {
			self.config.width = width;
			self.config.height = height;
			self.stale = true;
		}
	}

	/// How many pixels the surface covers.
	pub(crate) const fn surface_size(&self) -> (u32, u32) {
		self.size
	}

	/// How many the 3D picture is drawn with.
	pub(crate) fn picture_size(&self) -> (u32, u32) {
		let size = (self.config.width, self.config.height);

		if cfg!(target_arch = "wasm32") {
			size
		} else {
			scaled(size, self.resolution)
		}
	}

	/// Says once when the world asks for lighting this GPU's tier leaves out.
	pub(crate) fn check_tier(&mut self, world: &World) {
		if self.device().tier() != RenderTier::Compat {
			return;
		}

		let backend = self.device().backend();
		let shadows = world
			.get::<Render3dSettings>()
			.is_some_and(|settings| settings.shadows.enabled);

		if shadows && !self.warned_shadows {
			self.warned_shadows = true;
			log::warn!(
				target: leptoskit_log::target::GPU,
				"{backend:?} draws no sun or spot shadows; the scene asks for them"
			);
		}

		let lit = self.renderer.world().has_punctual_lights();

		if lit && !self.warned_lights {
			self.warned_lights = true;
			log::warn!(
				target: leptoskit_log::target::GPU,
				"{backend:?} draws no point or spot lights; the scene has some"
			);
		}
	}

	/// Draws the scene with `world`'s water, then `over` it, into the surface's
	/// next picture. Returns how it went and how long the display took to free a
	/// picture.
	pub(crate) fn present(
		&mut self,
		clock: Clock,
		world: &mut World,
		over: impl FnOnce(&World, &Picture<'_>) -> Result<(), Error>,
	) -> Result<(Outcome, Duration), Error> {
		let asked = clock();
		let acquired = self.acquire()?;
		let waited = clock().saturating_sub(asked);
		let picture = match acquired {
			Ok(picture) => picture,
			Err(outcome) => return Ok((outcome, waited)),
		};

		let view = picture
			.texture
			.create_view(&wgpu::TextureViewDescriptor::default());
		let water = water::in_view(world, &self.renderer);
		let drawn = self.draw(&view, water)?;
		over(
			world,
			&Picture {
				gpu: self.device(),
				view: &view,
				config: &self.config,
			},
		)?;
		self.renderer.gpu().queue().present(picture);
		crate::render_stats::record_textures(world, &self.renderer);

		Ok((Outcome::Presented(drawn), waited))
	}

	/// Draws the 3D picture over all of `view`.
	#[cfg(target_arch = "wasm32")]
	fn draw(
		&mut self,
		view: &wgpu::TextureView,
		water: Option<&mut Water>,
	) -> Result<FrameStats, Error> {
		self.draw_at(view, self.picture_size(), water)
	}

	/// Draws the 3D picture over all of `view`, stretched if it is smaller.
	#[cfg(not(target_arch = "wasm32"))]
	fn draw(
		&mut self,
		view: &wgpu::TextureView,
		water: Option<&mut Water>,
	) -> Result<FrameStats, Error> {
		let size = self.picture_size();
		let format = self.config.format;

		if size == (self.config.width, self.config.height) {
			if let Some(upscaler) = &mut self.upscaler {
				upscaler.drop_picture();
			}

			return self.draw_at(view, size, water);
		}

		let mut upscaler = match self.upscaler.take() {
			Some(upscaler) if upscaler.suits(format) => upscaler,
			_ => Upscaler::new(self.device().device(), format),
		};
		let picture = upscaler.fit(self.device().device(), size);
		let drawn = self.draw_at(picture, size, water)?;
		upscaler.draw(self.device().device(), self.renderer.gpu().queue(), view);
		self.upscaler = Some(upscaler);
		Ok(drawn)
	}

	fn draw_at(
		&mut self,
		view: &wgpu::TextureView,
		(width, height): (u32, u32),
		water: Option<&mut Water>,
	) -> Result<FrameStats, Error> {
		let target = RenderTarget::new(view, self.config.format, width, height);

		let drawn = match water {
			Some(water) => self.renderer.render_with_water(&target, water),
			None => self.renderer.render(&target),
		};

		drawn.map_err(|error| Error::Gpu(error.to_string()))
	}

	/// Takes the surface's next picture, or says why there is none.
	fn acquire(&mut self) -> Result<Result<wgpu::SurfaceTexture, Outcome>, Error> {
		if self.device().is_lost() {
			return Ok(Err(Outcome::DeviceLost));
		}

		if self.size.0 == 0 || self.size.1 == 0 {
			return Ok(Err(Outcome::Skipped));
		}

		let device = self.renderer.gpu().device();
		let Some(surface) = &self.surface else {
			return Ok(Err(Outcome::SurfaceLost));
		};

		if self.stale {
			surface.configure(device, &self.config);
			self.stale = false;
		}

		let picture = match surface.get_current_texture() {
			// The window changed under the surface. Configuring it again fits
			// it, and the frame need not be dropped.
			wgpu::CurrentSurfaceTexture::Outdated => {
				surface.configure(device, &self.config);
				surface.get_current_texture()
			}
			picture => picture,
		};

		Ok(match picture {
			wgpu::CurrentSurfaceTexture::Success(picture)
			| wgpu::CurrentSurfaceTexture::Suboptimal(picture) => Ok(picture),
			wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Timeout => {
				Err(Outcome::Skipped)
			}
			wgpu::CurrentSurfaceTexture::Occluded => Err(Outcome::Covered),
			wgpu::CurrentSurfaceTexture::Lost | wgpu::CurrentSurfaceTexture::Validation
				if self.lost_its_device() =>
			{
				Err(Outcome::DeviceLost)
			}
			wgpu::CurrentSurfaceTexture::Lost => Err(Outcome::SurfaceLost),
			wgpu::CurrentSurfaceTexture::Validation => {
				return Err(Error::Gpu("the surface refused to give a frame".to_owned()));
			}
		})
	}

	/// Whether the device is gone, which explains a surface that fails. A
	/// surface can fail before the device says so: it does when asked, once the
	/// work it was given has ended.
	fn lost_its_device(&self) -> bool {
		let _ = self.device().device().poll(wgpu::PollType::Wait {
			submission_index: None,
			timeout: Some(Duration::from_secs(1)),
		});
		self.device().is_lost()
	}
}

/// Configures `surface` for a picture that fills its window or canvas.
fn configure(
	surface: &wgpu::Surface<'_>,
	device: &GpuDevice,
	size: (u32, u32),
	present_mode: wgpu::PresentMode,
) -> Result<wgpu::SurfaceConfiguration, Error> {
	let mut config = configure_surface(
		device,
		surface,
		size.0,
		size.1,
		SurfaceOptions {
			present_mode,
			..SurfaceOptions::default()
		},
	)
	.map_err(|error| Error::Gpu(error.to_string()))?;

	// A canvas shows the page behind a transparent backdrop. A window has
	// nothing behind it worth blending with, and an opaque one lets the
	// compositor skip the work.
	if cfg!(not(target_arch = "wasm32")) {
		config.alpha_mode = wgpu::CompositeAlphaMode::Auto;
		surface.configure(device.device(), &config);
	}

	Ok(config)
}

/// `size` at a share of its resolution each way. A side with any pixels keeps
/// one.
fn scaled((width, height): (u32, u32), resolution: f32) -> (u32, u32) {
	let side = |pixels: u32| {
		let share = (f64::from(pixels) * f64::from(resolution)).round() as u32;
		share.max(pixels.min(1))
	};
	(side(width), side(height))
}

/// `size` within what the device can draw into. At least a pixel each way.
fn bounded((width, height): (u32, u32), device: &GpuDevice) -> (u32, u32) {
	let limit = device.capabilities().max_texture_dimension_2d.max(1);
	(width.clamp(1, limit), height.clamp(1, limit))
}

#[cfg(test)]
mod tests {
	use super::scaled;

	#[test]
	fn a_scaled_picture_keeps_its_shape_and_at_least_a_pixel() {
		assert_eq!(scaled((2560, 1440), 1.0), (2560, 1440));
		assert_eq!(scaled((2560, 1440), 0.5), (1280, 720));
		assert_eq!(scaled((3, 1), 0.1), (1, 1));
		assert_eq!(scaled((0, 600), 0.5), (0, 300));
	}
}

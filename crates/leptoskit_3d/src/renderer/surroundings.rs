//! Static radiance near the horizon, seen from one place.
#![cfg_attr(target_arch = "wasm32", allow(clippy::arc_with_non_send_sync))]

use std::sync::Mutex;

use super::*;
use crate::NodeId;

const EDGE: u32 = 64;
const SIZE: [u32; 2] = [4 * EDGE, EDGE];
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
pub(super) type Selection<'a> = &'a dyn Fn(NodeId, &str) -> bool;

/// A strip of nearby scenery for reflections outside the camera's view.
/// Copies share one capture. The strip is transparent where the sky shows.
///
/// Set `centre` at the waterline and `radius` to the typical distance in
/// metres from there to the bank. Within that cylinder reflections shift as
/// the eye moves. Objects closer or farther away can appear to slide. Outside
/// it, or before a successful capture on this device, water uses the sky.
#[derive(Clone)]
pub struct Surroundings {
	centre: Vec3,
	radius: f32,
	strip: Arc<Mutex<Option<Arc<Strip>>>>,
}

impl Surroundings {
	/// Makes a handle without allocating any GPU resources.
	#[must_use]
	pub fn new(centre: Vec3, radius: f32) -> Self {
		Self {
			centre,
			radius,
			strip: Arc::default(),
		}
	}

	pub(super) fn ready(&self, gpu: &Gpu) -> Option<Arc<Strip>> {
		self.strip
			.lock()
			.expect("surroundings")
			.as_ref()
			.filter(|s| s.generation == gpu.generation())
			.cloned()
	}
}

pub(super) struct Strip {
	/// The [`Gpu::generation`] it is on.
	generation: u64,
	capture: wgpu::Buffer,
	pub(super) view: wgpu::TextureView,
	pub(super) layout: wgpu::BindGroupLayout,
	pub(super) group: wgpu::BindGroup,
}

impl Strip {
	fn new(gpu: &Gpu) -> Self {
		use crate::gpu::{texture_entry, uniform_entry};
		use wgpu::{
			ShaderStages as S, TextureSampleType as T, TextureUsages as U,
			TextureViewDimension as D,
		};
		let device = gpu.device();
		let view = scene_texture(
			device,
			SIZE,
			FORMAT,
			U::TEXTURE_BINDING | U::RENDER_ATTACHMENT,
		);
		let label = Some("surroundings");
		let capture = device.create_buffer(&wgpu::BufferDescriptor {
			label,
			size: size_of::<[Vec4; 2]>() as u64,
			usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
			mapped_at_creation: false,
		});
		let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
			label,
			entries: &[
				texture_entry(0, S::FRAGMENT, T::Float { filterable: true }, D::D2),
				uniform_entry(1, S::FRAGMENT, false),
			],
		});
		let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
			label,
			layout: &layout,
			entries: &[
				wgpu::BindGroupEntry {
					binding: 0,
					resource: wgpu::BindingResource::TextureView(&view),
				},
				wgpu::BindGroupEntry {
					binding: 1,
					resource: capture.as_entire_binding(),
				},
			],
		});
		Self {
			generation: gpu.generation(),
			capture,
			view,
			layout,
			group,
		}
	}
}

impl Renderer {
	/// Records only the named static parts in four adjoining 64 × 64 views.
	/// Call after loading the place and again when its light changes. The
	/// predicate receives the instance ID and the mesh node's name at capture
	/// time only. An empty selection leaves the live sky everywhere.
	/// Changing only the camera exposure does not require a new capture.
	///
	/// This pass uses direct sun and ambient light without shadow maps or
	/// local lamps. It stores linear HDR before output exposure and skips
	/// water, the sky background and post-processing. A capture does not
	/// count as a frame for statistics or GPU timing.
	///
	/// ```no_run
	/// # use leptoskit_3d::{Renderer, Surroundings, glam::Vec3, water::Water};
	/// # fn example(renderer: &mut Renderer, water: Water) -> Result<(), leptoskit_3d::Error> {
	/// let banks = Surroundings::new(Vec3::ZERO, 12.);
	/// // Leave moving boats out so they don't stay in the old reflection.
	/// renderer.capture_surroundings(&banks, |_, name| name.starts_with("bank_"))?;
	/// let water = water.surroundings(&banks);
	/// # Ok(())
	/// # }
	/// ```
	///
	/// # Errors
	///
	/// Returns an error for an invalid centre or radius, an unsupported HDR
	/// target or a failed render. A failed capture clears the old strip.
	pub fn capture_surroundings(
		&mut self,
		surroundings: &Surroundings,
		include: impl Fn(NodeId, &str) -> bool,
	) -> Result<(), Error> {
		let cache = &surroundings.strip;
		let previous = cache.lock().expect("surroundings").take();
		let centre = surroundings.centre;
		let radius = surroundings.radius;

		if !centre.is_finite() || !radius.is_finite() || radius <= 0. {
			return Err(Error::Target(
				"surroundings need a finite centre and positive radius",
			));
		}

		if !self.gpu.capabilities().supports_hdr_rgba16f_render {
			return Err(Error::Target("surroundings need a linear HDR target"));
		}

		let strip = previous
			.filter(|strip| strip.generation == self.gpu.generation())
			.unwrap_or_else(|| Arc::new(Strip::new(&self.gpu)));
		let exposure = self
			.world
			.settings
			.sky
			.as_ref()
			.map_or(1., crate::Sky::pre_exposure);
		let params = [centre.extend(radius), Vec4::X * exposure];
		self.gpu
			.queue()
			.write_buffer(&strip.capture, 0, bytemuck::bytes_of(&params));
		let views = views(centre);
		let mut target = RenderTarget::new(&strip.view, FORMAT, SIZE[0], SIZE[1]);
		target.views = &views;
		target.background = Background::Color([0.; 4]);
		self.render_frame(&target, Output::Strip(&include))?;
		*cache.lock().expect("surroundings") = Some(strip);
		Ok(())
	}
}

fn views(centre: Vec3) -> [ViewParams; 4] {
	const NEAR: f32 = 0.05;
	const FAR: f32 = 1000.;

	// The bottom is level. At the top corners the horizontal distance
	// is sqrt(2) times the forward depth, so rise/run is tan(30 degrees).
	let mut projection =
		glam::camera::rh::proj::directx::perspective(std::f32::consts::FRAC_PI_2, 1., NEAR, FAR);
	projection.y_axis.y = 6_f32.sqrt();
	projection.z_axis.y = 1.;
	let side = EDGE as f32;
	std::array::from_fn(|i| {
		let forward = [Vec3::X, Vec3::Z, Vec3::NEG_X, Vec3::NEG_Z][i];
		ViewParams {
			view: glam::camera::rh::view::look_at_mat4(centre, centre + forward, Vec3::Y),
			projection,
			viewport: [i as f32 * side, 0., side, side],
		}
	})
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn every_corner_reaches_thirty_degrees_above_the_horizon() {
		let origin = Vec3::new(3., 1., -2.);
		let views = views(origin);

		for (i, view) in views.iter().enumerate() {
			let right = views[(i + 1) % views.len()].view.row(2).truncate();
			let direction = -view.view.row(2).truncate() - right;
			let project =
				|point: Vec3| (view.projection * view.view).project_point3(origin + point);
			let horizon = project(direction);
			let high = project(direction + Vec3::Y * (2_f32 / 3.).sqrt());
			assert!((horizon.y + 1.).abs() < 1e-5);
			assert!((high.x - 1.).abs() < 1e-5 && (high.y - 1.).abs() < 1e-5);
		}
	}
}

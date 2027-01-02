//! Finds how much light what is close to each surface keeps from it, before the
//! meshes are lit.
//!
//! [`ContactShade`] looks around in the depth that [`super::depth_first`] draws
//! (`shader/contact_search.wgsl` says how), and keeps what it found for the next
//! frame to go on from. The meshes read what [`ContactShade::begin`] returns.

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests;

use glam::DMat4;
use glam::DVec3;
use glam::Vec3;

use super::ViewParams;
use super::over_time::Frame;
use super::over_time::GOLDEN;
use super::over_time::begin_pass;
use super::scene_texture;
use crate::ContactShadows;
use crate::gpu::Gpu;
use crate::gpu::texture_entry;
use crate::gpu::uniform_entry;
use crate::graph::GpuTimestampProfiler;
use crate::lighting::CONTACT_FORMAT;
use crate::lighting::ContactMap;

/// How near one pixel in 4 x 4 is: one over its distance.
const FAR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R32Float;

/// The passes in order, by the names of their shaders and of their times.
const PASSES: [(&str, &str, wgpu::TextureFormat); 3] = [
	("fs_far", "contact_far", FAR_FORMAT),
	("fs_near", "contact_near", CONTACT_FORMAT),
	("fs_even", "contact_even", CONTACT_FORMAT),
];

/// What its passes are called where they are timed and listed.
pub(super) fn pass_names() -> impl Iterator<Item = &'static str> {
	PASSES.into_iter().map(|(_, name, _)| name)
}

/// Which pixel in 4 x 4 is read in each frame. Half of that is which one in 2 x 2,
/// and the first four of those are all there are.
const PLACES: [[f32; 2]; 8] = [
	[0.0, 0.0],
	[2.0, 2.0],
	[2.0, 0.0],
	[0.0, 2.0],
	[1.0, 1.0],
	[3.0, 3.0],
	[3.0, 1.0],
	[1.0, 3.0],
];
/// How far the looks move on in each frame. Together with [`GOLDEN`], which turns
/// them, it spreads pairs of numbers evenly.
const PLASTIC: f32 = 0.754_877_7;

/// `Contact` in `shader/contact_map.wgsl`, which says what each part is.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
struct Uniform {
	sun: [f32; 4],
	eye: [f32; 4],
	size: [f32; 4],
	nearness: [f32; 4],
	across: [f32; 4],
	places: [f32; 4],
	pattern: [f32; 4],
	last_rows: [[f32; 4]; 3],
	last: [f32; 4],
}

const _: () = assert!(size_of::<Uniform>() as u64 == ContactMap::UNIFORM_BYTES);

/// How the last frame saw the scene.
#[derive(Clone, Copy, Debug)]
struct Seen {
	/// From the world to its pixels.
	pixels: DMat4,
	/// Which pixel in 2 x 2 it read.
	place: [f32; 2],
}

impl Seen {
	/// The frame that is drawn at the `index`th of the places in a pixel.
	fn new(view: &ViewParams, index: u32) -> Self {
		let [_, _, width, height] = view.viewport.map(f64::from);
		let to_pixels = DMat4::from_translation(DVec3::new(width * 0.5, height * 0.5, 0.0))
			* DMat4::from_scale(DVec3::new(width * 0.5, -height * 0.5, 1.0));

		Self {
			pixels: to_pixels * view.projection.as_dmat4() * view.view.as_dmat4(),
			place: PLACES[index as usize % 4].map(|at| at * 0.5),
		}
	}
}

impl Uniform {
	/// For the frame at `index` that sees the scene from `view`, with the sun `toward`
	/// there, after one that saw it as `last`.
	fn new(
		view: &ViewParams,
		index: u32,
		settings: ContactShadows,
		toward: Vec3,
		last: Option<Seen>,
	) -> Self {
		let [_, _, width, height] = view.viewport;
		let to_world = view.view.as_dmat4().inverse();
		let projection = &view.projection;
		let [x, y, z, w] = [
			projection.x_axis,
			projection.y_axis,
			projection.z_axis,
			projection.w_axis,
		];
		let sun = view.view.transform_vector3(toward);
		let now = Seen::new(view, index);
		let then = last.unwrap_or(now);
		// The passes have y down and z ahead.
		let flip = DMat4::from_scale(DVec3::new(1.0, -1.0, -1.0));
		let past = (then.pixels * to_world * flip).as_mat4();
		let [far_x, far_y] = PLACES[index as usize % PLACES.len()];

		Self {
			sun: [sun.x, -sun.y, -sun.z, settings.sun],
			eye: view.view.inverse().w_axis.to_array(),
			size: [width, height, settings.sky, 0.0],
			nearness: [-z.w / w.z, z.z / w.z, 0.0, 0.0],
			across: [
				2.0 / (width * x.x),
				2.0 / (height * y.y),
				(z.x - 1.0) / x.x,
				-(1.0 + z.y) / y.y,
			],
			places: [now.place[0], now.place[1], far_x, far_y],
			pattern: [
				(index as f32 * GOLDEN).fract(),
				(index as f32 * PLASTIC).fract(),
				0.0,
				0.0,
			],
			last_rows: [0, 1, 3].map(|row| past.row(row).to_array()),
			last: [
				then.place[0],
				then.place[1],
				f32::from(u8::from(last.is_some())),
				0.0,
			],
		}
	}
}

/// The textures of one size.
struct Textures {
	size: [u32; 2],
	far: wgpu::TextureView,
	/// What this frame's looks found.
	looks: wgpu::TextureView,
	/// The mean of that and of the frames before, for this frame and the last.
	found: [wgpu::TextureView; 2],
}

impl Textures {
	fn new(gpu: &Gpu, size: [u32; 2]) -> Self {
		let texture = |part, format| {
			let usage =
				wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
			scene_texture(
				gpu.device(),
				size.map(|side| side.div_ceil(part)),
				format,
				usage,
			)
		};

		Self {
			size,
			far: texture(4, FAR_FORMAT),
			looks: texture(2, CONTACT_FORMAT),
			found: [texture(2, CONTACT_FORMAT), texture(2, CONTACT_FORMAT)],
		}
	}
}

pub(super) struct ContactShade {
	layout: wgpu::BindGroupLayout,
	/// One for each of [`PASSES`].
	pipelines: [wgpu::RenderPipeline; 3],
	nearest: wgpu::Sampler,
	uniform: wgpu::Buffer,
	/// What a pass that reads no distances binds for them, and one that reads no
	/// looks for those.
	nothing: [wgpu::TextureView; 2],
	textures: Textures,
	/// Cached contact-shadow pass bind groups for both ping-pong slots, keyed by depth view.
	cached_bgs: Option<(wgpu::TextureView, [[wgpu::BindGroup; 3]; 2])>,
	/// Which of the two that are `found` is this frame's.
	latest: usize,
	last: Option<Seen>,
}

impl ContactShade {
	pub fn new(gpu: &Gpu, size: [u32; 2]) -> Self {
		let device = gpu.device();
		let label = Some("leptoskit_3d contact shadows");
		let layout = layout(device);
		let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
			label,
			source: wgpu::ShaderSource::Wgsl(crate::shader::contact_search_source().into()),
		});
		let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
			label,
			bind_group_layouts: &[Some(&layout)],
			immediate_size: 0,
		});
		let nothing =
			|format| scene_texture(device, [1, 1], format, wgpu::TextureUsages::TEXTURE_BINDING);

		Self {
			pipelines: PASSES.map(|(entry, _, format)| {
				device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
					label,
					layout: Some(&pipeline_layout),
					vertex: wgpu::VertexState {
						module: &shader,
						entry_point: Some("vs_whole"),
						compilation_options: wgpu::PipelineCompilationOptions::default(),
						buffers: &[],
					},
					primitive: wgpu::PrimitiveState::default(),
					depth_stencil: None,
					multisample: wgpu::MultisampleState::default(),
					fragment: Some(wgpu::FragmentState {
						module: &shader,
						entry_point: Some(entry),
						compilation_options: wgpu::PipelineCompilationOptions::default(),
						targets: &[Some(format.into())],
					}),
					multiview_mask: None,
					cache: None,
				})
			}),
			nearest: device.create_sampler(&wgpu::SamplerDescriptor::default()),
			uniform: device.create_buffer(&wgpu::BufferDescriptor {
				label,
				size: ContactMap::UNIFORM_BYTES,
				usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
				mapped_at_creation: false,
			}),
			nothing: [nothing(FAR_FORMAT), nothing(CONTACT_FORMAT)],
			textures: Textures::new(gpu, size),
			cached_bgs: None,
			latest: 0,
			last: None,
			layout,
		}
	}

	/// Starts a frame of this size, and returns what its meshes read.
	pub fn begin(&mut self, gpu: &Gpu, size: [u32; 2]) -> ContactMap {
		if self.textures.size != size {
			self.textures = Textures::new(gpu, size);
			self.cached_bgs = None;
			self.last = None;
		}

		self.latest = 1 - self.latest;

		ContactMap {
			found: self.textures.found[self.latest].clone(),
			uniform: self.uniform.clone(),
		}
	}

	/// Looks around in the `depth` of the scene that `view` sees, with the sun
	/// `toward` there.
	#[allow(clippy::too_many_arguments)]
	pub fn record(
		&mut self,
		gpu: &Gpu,
		encoder: &mut wgpu::CommandEncoder,
		view: &ViewParams,
		frame: &Frame,
		settings: ContactShadows,
		toward: Vec3,
		depth: &wgpu::TextureView,
		mut profiler: Option<&mut GpuTimestampProfiler>,
	) {
		let last = self.last.filter(|_| !frame.is_first);
		let uniform = Uniform::new(view, frame.index, settings, toward, last);
		gpu.queue()
			.write_buffer(&self.uniform, 0, bytemuck::bytes_of(&uniform));
		self.last = Some(Seen::new(view, frame.index));

		let hit = self
			.cached_bgs
			.as_ref()
			.is_some_and(|(cached_depth, _)| cached_depth == depth);

		if !hit {
			let bgs = self.build_bind_groups(gpu.device(), depth);
			self.cached_bgs = Some((depth.clone(), bgs));
		}

		let Textures {
			far, looks, found, ..
		} = &self.textures;
		let targets = [far, looks, &found[self.latest]];
		let bgs = &self.cached_bgs.as_ref().expect("cached above").1[self.latest];

		for (index, (target, inputs)) in targets.into_iter().zip(bgs).enumerate() {
			let (_, name, _) = PASSES[index];
			let timestamps = profiler
				.as_deref_mut()
				.and_then(|profiler| profiler.render_pass_timestamps(name));
			let mut pass = begin_pass(encoder, name, [target], timestamps);
			pass.set_pipeline(&self.pipelines[index]);
			pass.set_bind_group(0, inputs, &[]);
			pass.draw(0..3, 0..1);
		}
	}

	fn build_bind_groups(
		&self,
		device: &wgpu::Device,
		depth: &wgpu::TextureView,
	) -> [[wgpu::BindGroup; 3]; 2] {
		let Textures {
			far, looks, found, ..
		} = &self.textures;
		let [no_far, no_looks] = &self.nothing;
		let view = wgpu::BindingResource::TextureView;

		[0, 1].map(|latest| {
			let prev = &found[1 - latest];
			[(no_far, no_looks), (far, no_looks), (no_far, looks)].map(|(far_v, looks_v)| {
				let entries = [
					wgpu::BindGroupEntry {
						binding: 0,
						resource: self.uniform.as_entire_binding(),
					},
					wgpu::BindGroupEntry {
						binding: 1,
						resource: view(depth),
					},
					wgpu::BindGroupEntry {
						binding: 2,
						resource: view(far_v),
					},
					wgpu::BindGroupEntry {
						binding: 3,
						resource: view(looks_v),
					},
					wgpu::BindGroupEntry {
						binding: 4,
						resource: view(prev),
					},
					wgpu::BindGroupEntry {
						binding: 5,
						resource: wgpu::BindingResource::Sampler(&self.nearest),
					},
				];
				device.create_bind_group(&wgpu::BindGroupDescriptor {
					label: Some("leptoskit_3d contact shadows"),
					layout: &self.layout,
					entries: &entries,
				})
			})
		})
	}
}

/// What all of its passes bind.
fn layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
	use wgpu::TextureSampleType as T;

	let stage = wgpu::ShaderStages::FRAGMENT;
	let texture =
		|binding, kind| texture_entry(binding, stage, kind, wgpu::TextureViewDimension::D2);

	device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
		label: Some("leptoskit_3d contact shadows"),
		entries: &[
			uniform_entry(0, stage, false),
			texture(1, T::Depth),
			texture(2, T::Float { filterable: false }),
			texture(3, T::Float { filterable: false }),
			texture(4, T::Float { filterable: false }),
			wgpu::BindGroupLayoutEntry {
				ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::NonFiltering),
				..crate::gpu::sampler_entry(5)
			},
		],
	})
}

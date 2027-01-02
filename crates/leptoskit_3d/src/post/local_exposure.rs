//! Local exposure on the GPU: how bright the surroundings of every pixel are, and
//! the last pass of a picture that goes by it. See `local_exposure.wgsl`.

use std::collections::HashMap;

use super::draw_fullscreen;
use super::fullscreen_pipeline;
use super::texture_entry;
use super::uniform_entry;
use crate::gpu::Gpu;
use crate::graph::GpuTimestampProfiler;
use crate::local_exposure::LocalExposure;
use crate::local_exposure::MAX_LIFT_POINTS;

/// How many cells of the grid the shader's box reaches at most, from its middle.
const REACH: f32 = 8.5;

/// How many parts of a cell, across and down, are looked at on their own first. It is
/// much faster than looking at all of a cell's pixels at once.
const PARTS: u32 = 4;

/// The shaders that fill the grid, one after another, and the textures that each
/// reads and writes. The first of the three has every cell in [`PARTS`].
const STEPS: [(&str, usize, usize); 6] = [
	("fs_light", 1, 0),
	("fs_gather", 0, 1),
	("fs_mean_across", 1, 2),
	("fs_fit", 2, 1),
	("fs_mean_across", 1, 2),
	("fs_mean_down", 2, 1),
];

const GRID_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rg16Float;

/// WGSL source of the passes for local exposure.
#[must_use]
pub const fn local_exposure_shader_source() -> &'static str {
	concat!(
		include_str!("../post.wgsl"),
		include_str!("local_exposure.wgsl")
	)
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
	grid: [f32; 4],
	amounts: [f32; 4],
	starts: [f32; MAX_LIFT_POINTS],
	lengths: [f32; MAX_LIFT_POINTS],
	slopes: [f32; MAX_LIFT_POINTS],
	ends: [f32; 4],
}

impl Params {
	/// The numbers for a picture of `size`, and the size of its grid.
	fn new(settings: &LocalExposure, size: [u32; 2]) -> (Self, [u32; 2]) {
		let [width, height] = size.map(|side| side.max(1) as f32);
		// The box is as many whole pixels on each side of the middle one.
		let half_box = (settings.radius * width).round() + 0.5;
		let across = (REACH * width / half_box).min(width).floor().max(1.0);
		let down = (across * height / width).floor().max(1.0);

		let mut params = Self {
			grid: [
				1.0 / across,
				1.0 / down,
				half_box * across / width,
				half_box * down / height,
			],
			amounts: [
				settings.edge * settings.edge,
				settings.detail,
				settings.limits[0],
				settings.limits[1],
			],
			ends: [0.0, f32::MAX, 1.0, 0.0],
			..Self::default()
		};

		let points = settings.lift.points();
		params.ends[0] = points.first().map_or(0.0, |point| point[1]);

		for (index, pair) in points.windows(2).enumerate() {
			let [[start, low], [end, high]] = [pair[0], pair[1]];
			let length = (end - start).max(f32::EPSILON);
			params.starts[index] = start;
			params.lengths[index] = length;
			params.slopes[index] = (high - low) / length;
			params.ends[1] = end;
			params.ends[2] = 1.0 / length;
		}

		(params, [across as u32, down as u32])
	}
}

/// The textures that the steps read and write.
struct Grid {
	size: [u32; 2],
	views: [wgpu::TextureView; 3],
	/// What reads each of them.
	reads: [wgpu::BindGroup; 3],
}

/// The passes for local exposure, made when a scene first asks for it.
pub(super) struct LocalExposurePass {
	shader: wgpu::ShaderModule,
	layout: wgpu::BindGroupLayout,
	pipeline_layout: wgpu::PipelineLayout,
	steps: [wgpu::RenderPipeline; STEPS.len()],
	composites: HashMap<wgpu::TextureFormat, wgpu::RenderPipeline>,
	mirrored: wgpu::Sampler,
	params: wgpu::Buffer,
	grid: Option<Grid>,
}

impl LocalExposurePass {
	/// `post_layout` is that of the last pass's own inputs.
	pub fn new(device: &wgpu::Device, post_layout: &wgpu::BindGroupLayout) -> Self {
		let label = Some("leptoskit_3d local exposure");
		let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
			label,
			source: wgpu::ShaderSource::Wgsl(local_exposure_shader_source().into()),
		});
		let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
			label,
			entries: &[
				uniform_entry(0, wgpu::ShaderStages::FRAGMENT),
				texture_entry(1, wgpu::ShaderStages::FRAGMENT),
				crate::gpu::sampler_entry(2),
			],
		});
		let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
			label,
			bind_group_layouts: &[Some(post_layout), Some(&layout)],
			immediate_size: 0,
		});

		Self {
			steps: STEPS.map(|(step, ..)| {
				fullscreen_pipeline(
					device,
					&pipeline_layout,
					&shader,
					step,
					GRID_FORMAT,
					"leptoskit_3d local exposure",
				)
			}),
			composites: HashMap::new(),
			mirrored: device.create_sampler(&wgpu::SamplerDescriptor {
				label,
				address_mode_u: wgpu::AddressMode::MirrorRepeat,
				address_mode_v: wgpu::AddressMode::MirrorRepeat,
				mag_filter: wgpu::FilterMode::Linear,
				min_filter: wgpu::FilterMode::Linear,
				..wgpu::SamplerDescriptor::default()
			}),
			params: device.create_buffer(&wgpu::BufferDescriptor {
				label,
				size: size_of::<Params>() as u64,
				usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
				mapped_at_creation: false,
			}),
			grid: None,
			shader,
			layout,
			pipeline_layout,
		}
	}

	/// Works out how bright the surroundings are in a picture of `size`. `post` holds
	/// the last pass's inputs, the picture among them.
	pub fn record(
		&mut self,
		gpu: &Gpu,
		encoder: &mut wgpu::CommandEncoder,
		post: &wgpu::BindGroup,
		settings: &LocalExposure,
		size: [u32; 2],
		mut profiler: Option<&mut GpuTimestampProfiler>,
	) {
		let (params, cells) = Params::new(settings, size);
		gpu.queue()
			.write_buffer(&self.params, 0, bytemuck::bytes_of(&params));

		if self.grid.as_ref().is_none_or(|grid| grid.size != cells) {
			self.grid = Some(self.new_grid(gpu.device(), cells));
		}

		let grid = self.grid.as_ref().expect("made above");

		for (index, (pipeline, (_, from, to))) in self.steps.iter().zip(STEPS).enumerate() {
			let timestamps = profiler
				.as_deref_mut()
				.and_then(|p| p.render_pass_timestamps(format!("local_exposure_{index}")));
			let groups = [post, &grid.reads[from]];
			draw_fullscreen(encoder, &grid.views[to], pipeline, &groups, timestamps);
		}
	}

	/// What draws the last pass on a target of `format`, and its second bind group.
	pub fn composite(
		&mut self,
		device: &wgpu::Device,
		format: wgpu::TextureFormat,
	) -> (&wgpu::RenderPipeline, &wgpu::BindGroup) {
		let pipeline = self.composites.entry(format).or_insert_with(|| {
			fullscreen_pipeline(
				device,
				&self.pipeline_layout,
				&self.shader,
				"fs_composite_local",
				format,
				"leptoskit_3d hdr composite",
			)
		});
		let grid = self.grid.as_ref().expect("recorded before");
		let (.., filled) = STEPS[STEPS.len() - 1];
		(pipeline, &grid.reads[filled])
	}

	fn new_grid(&self, device: &wgpu::Device, size: [u32; 2]) -> Grid {
		let views = [PARTS, 1, 1].map(|parts| {
			device
				.create_texture(&wgpu::TextureDescriptor {
					label: Some("leptoskit_3d local exposure"),
					size: wgpu::Extent3d {
						width: size[0] * parts,
						height: size[1] * parts,
						depth_or_array_layers: 1,
					},
					mip_level_count: 1,
					sample_count: 1,
					dimension: wgpu::TextureDimension::D2,
					format: GRID_FORMAT,
					usage: wgpu::TextureUsages::RENDER_ATTACHMENT
						| wgpu::TextureUsages::TEXTURE_BINDING,
					view_formats: &[],
				})
				.create_view(&wgpu::TextureViewDescriptor::default())
		});
		let reads = views.each_ref().map(|view| {
			device.create_bind_group(&wgpu::BindGroupDescriptor {
				label: Some("leptoskit_3d local exposure"),
				layout: &self.layout,
				entries: &[
					wgpu::BindGroupEntry {
						binding: 0,
						resource: self.params.as_entire_binding(),
					},
					wgpu::BindGroupEntry {
						binding: 1,
						resource: wgpu::BindingResource::TextureView(view),
					},
					wgpu::BindGroupEntry {
						binding: 2,
						resource: wgpu::BindingResource::Sampler(&self.mirrored),
					},
				],
			})
		});

		Grid { size, views, reads }
	}
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests;

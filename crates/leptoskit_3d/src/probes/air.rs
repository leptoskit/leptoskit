//! The light of the haze in front of each view, where a scene's probes light it.
//!
//! Haze glows with the light that falls into it, and under a roof there is little of
//! that. Every pixel looks through air of its own, but the light in the air changes
//! slowly from one to the next. So a compute pass follows some ways through the
//! picture, and keeps what comes together on each up to some distances. A pixel reads
//! that once, in place of the haze's table of colours, and costs no more than before.

use super::gpu::SceneProbes;
use crate::gpu::texture_entry;
use crate::gpu::uniform_entry;
use crate::renderer::GLOBALS_STRIDE;
use crate::renderer::GlobalsUniform;
use crate::renderer::MAX_VIEWS;
use crate::shader::lit_air_source;

/// Ways across and down the picture, and distances on each, with one layer more for
/// the haze's own table: what is drawn while its pipeline with probes is compiled
/// reads that. `LIT_AIR` in `shader/air.wgsl` has the same numbers.
const SIZE: [u32; 3] = [96, 56, 16 + 1];
/// Distances until there is twice as much haze: `LIT_AIR_LAYERS` there.
const LAYERS: f32 = 2.0;
/// The nearest of the distances from where the haze begins, in metres.
const NEAREST: f32 = 1.0;
/// Ways that one workgroup follows, across and down.
const GROUP: u32 = 8;

pub(crate) struct LitAir {
	/// What the pixels read. The views lie side by side.
	pub view: wgpu::TextureView,
	pipeline: wgpu::ComputePipeline,
	inputs: wgpu::BindGroup,
}

impl LitAir {
	/// `colors` is the haze's table of colours.
	pub fn new(
		device: &wgpu::Device,
		sampler: &wgpu::Sampler,
		globals: &wgpu::Buffer,
		colors: &wgpu::TextureView,
		probes: &SceneProbes,
	) -> Self {
		use wgpu::ShaderStages as S;
		use wgpu::TextureViewDimension as D;

		const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
		const LABEL: Option<&str> = Some("leptoskit_3d lit air");

		let [width, height, depth_or_array_layers] = SIZE;
		let view = device
			.create_texture(&wgpu::TextureDescriptor {
				label: LABEL,
				size: wgpu::Extent3d {
					width: width * MAX_VIEWS as u32,
					height,
					depth_or_array_layers,
				},
				mip_level_count: 1,
				sample_count: 1,
				dimension: wgpu::TextureDimension::D3,
				format: FORMAT,
				usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::STORAGE_BINDING,
				view_formats: &[],
			})
			.create_view(&wgpu::TextureViewDescriptor::default());
		let read = |binding| {
			let kind = wgpu::TextureSampleType::Float { filterable: true };
			texture_entry(binding, S::COMPUTE, kind, D::D3)
		};
		let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
			label: LABEL,
			entries: &[
				uniform_entry(0, S::COMPUTE, true),
				wgpu::BindGroupLayoutEntry {
					binding: 2,
					visibility: S::COMPUTE,
					ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
					count: None,
				},
				read(5),
				read(6),
				read(7),
				wgpu::BindGroupLayoutEntry {
					binding: 8,
					visibility: S::COMPUTE,
					ty: wgpu::BindingType::StorageTexture {
						access: wgpu::StorageTextureAccess::WriteOnly,
						format: FORMAT,
						view_dimension: D::D3,
					},
					count: None,
				},
			],
		});
		let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
			label: LABEL,
			source: wgpu::ShaderSource::Wgsl(lit_air_source().into()),
		});
		let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
			label: LABEL,
			layout: Some(
				&device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
					label: LABEL,
					bind_group_layouts: &[Some(&layout)],
					immediate_size: 0,
				}),
			),
			module: &shader,
			entry_point: Some("cs_lit_air"),
			compilation_options: wgpu::PipelineCompilationOptions::default(),
			cache: None,
		});
		let globals = wgpu::BindingResource::Buffer(wgpu::BufferBinding {
			buffer: globals,
			offset: 0,
			size: wgpu::BufferSize::new(size_of::<GlobalsUniform>() as u64),
		});
		let entries = [
			(0, globals),
			(2, wgpu::BindingResource::Sampler(sampler)),
			(5, wgpu::BindingResource::TextureView(colors)),
			(6, wgpu::BindingResource::TextureView(&probes.index)),
			(7, wgpu::BindingResource::TextureView(&probes.light)),
			(8, wgpu::BindingResource::TextureView(&view)),
		]
		.map(|(binding, resource)| wgpu::BindGroupEntry { binding, resource });
		let inputs = device.create_bind_group(&wgpu::BindGroupDescriptor {
			label: LABEL,
			layout: &layout,
			entries: &entries,
		});

		Self {
			view,
			pipeline,
			inputs,
		}
	}

	/// Where a pixel in `viewport` finds the light of its haze: `Globals::lit_air` in
	/// the shader.
	pub fn place(view: usize, viewport: [f32; 4]) -> [f32; 4] {
		let [x, y, width, height] = viewport;
		let [across, down, _] = SIZE.map(|size| size as f32);
		let all = across * MAX_VIEWS as f32;
		// From the middle of the first texel to that of the last, so that no view gets
		// any of the one next to it.
		let scale = [
			(across - 1.0) / (all * width),
			(down - 1.0) / (down * height),
		];
		let first = [(view as f32 * across + 0.5) / all, 0.5 / down];
		[
			scale[0],
			scale[1],
			first[0] - x * scale[0],
			first[1] - y * scale[1],
		]
	}

	/// `Globals::lit_air_layer` in the shader, for haze of this `density` per metre.
	pub fn layer(density: f32) -> f32 {
		if density <= 0.0 {
			return 0.0;
		}

		(0.5 - (density * NEAREST).log2() * LAYERS) / SIZE[2] as f32
	}

	/// Finds it for the first `views`.
	pub fn record(
		&self,
		encoder: &mut wgpu::CommandEncoder,
		views: usize,
		timestamp_writes: Option<wgpu::ComputePassTimestampWrites<'_>>,
	) {
		let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
			label: Some("leptoskit_3d lit air"),
			timestamp_writes,
		});
		pass.set_pipeline(&self.pipeline);

		for view in 0..views as u32 {
			pass.set_bind_group(0, &self.inputs, &[view * GLOBALS_STRIDE as u32]);
			pass.dispatch_workgroups(SIZE[0] / GROUP, SIZE[1] / GROUP, 1);
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_shader_knows_the_size() {
		let [across, down, deep] = SIZE.map(|size| size as f32);
		let shader = lit_air_source();

		for line in [
			format!("const LIT_AIR: vec3<f32> = vec3<f32>({across:?}, {down:?}, {deep:?});"),
			format!("const LIT_AIR_LAYERS: f32 = {LAYERS:?};"),
			format!("@compute @workgroup_size({GROUP}, {GROUP})"),
		] {
			assert!(shader.contains(&line), "{line}");
		}
	}

	/// The sampler mixes the two texels around a place. Both have to be the view's own.
	#[test]
	fn a_view_reads_nothing_of_the_one_beside_it() {
		let viewport = [320.0, 8.0, 640.0, 360.0];
		let [across, down] = [SIZE[0], SIZE[1]].map(|size| size as f32);

		for view in 0..MAX_VIEWS {
			let [scale_x, scale_y, x, y] = LitAir::place(view, viewport);
			let texel = |right: f32, below: f32| {
				[
					((viewport[0] + right) * scale_x + x) * across * MAX_VIEWS as f32,
					((viewport[1] + below) * scale_y + y) * down,
				]
			};
			let first = view as f32 * across + 0.5;
			let [left, top] = texel(0.0, 0.0);
			let [right, bottom] = texel(viewport[2], viewport[3]);

			for (at, wanted) in [
				(left, first),
				(top, 0.5),
				(right, first + across - 1.0),
				(bottom, down - 0.5),
			] {
				assert!((at - wanted).abs() < 1.0e-3, "{at} is not {wanted}");
			}
		}
	}

	#[test]
	fn haze_of_any_density_starts_at_the_first_layer() {
		let deep = SIZE[2] as f32;

		for density in [0.0001_f32, 0.0049, 0.4] {
			// What the shader does with the haze up to `NEAREST`.
			let haze = density * NEAREST;
			let layer = haze.log2() * LAYERS / deep + LitAir::layer(density);
			assert!((layer * deep - 0.5).abs() < 1.0e-3, "{layer} at {density}");
		}

		assert_eq!(LitAir::layer(0.0), 0.0);
	}
}

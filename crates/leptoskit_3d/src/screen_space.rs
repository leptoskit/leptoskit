//! Visibility Buffer, Motion Vectors, Halton-jittered Temporal Anti-Aliasing
//! (TAA), Ground-Truth Ambient Occlusion (GTAO), and Hi-Z Screen-Space
//! Reflections (SSR) on `RenderTier::Modern`.

use bytemuck::Pod;
use bytemuck::Zeroable;
use glam::Mat4;

/// Raw WGSL source for the visibility buffer & motion-vector shader.
#[must_use]
pub const fn visbuffer_shader_source() -> &'static str {
	include_str!("visbuffer.wgsl")
}

/// Raw WGSL source for the TAA / GTAO / Hi-Z SSR compute shader.
#[must_use]
pub const fn taa_ss_shader_source() -> &'static str {
	include_str!("taa_ss.wgsl")
}

/// Computes the low-discrepancy Halton(2, 3) subpixel jitter offset in NDC
/// coordinates (`[-1/w, +1/w] × [-1/h, +1/h]`) for TAA camera projection.
#[must_use]
pub fn halton_jitter_ndc(frame_index: u64, width: u32, height: u32) -> [f32; 2] {
	let idx = (frame_index % 16) + 1;
	let h2 = halton(idx, 2) - 0.5;
	let h3 = halton(idx, 3) - 0.5;
	let w = width.max(1) as f32;
	let h = height.max(1) as f32;
	[(2.0 * h2) / w, (2.0 * h3) / h]
}

pub(crate) fn halton_offset(index: u32) -> glam::Vec2 {
	let index = u64::from(index) + 1;
	glam::Vec2::new(halton(index, 2), halton(index, 3)) - 0.5
}

fn halton(mut index: u64, base: u64) -> f32 {
	let mut f = 1.0_f32;
	let mut r = 0.0_f32;
	let b = base as f32;

	while index > 0 {
		f /= b;
		r += f * (index % base) as f32;
		index /= base;
	}

	r
}

/// Configuration for Temporal Anti-Aliasing, GTAO, and Hi-Z SSR.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScreenSpaceConfig {
	/// TAA current-frame blend weight (`0.08` smooth, `0.2` responsive).
	pub taa_blend: f32,
	/// `YCoCg` neighborhood variance clipping gamma (`1.25` balanced anti-ghosting).
	pub taa_variance_gamma: f32,
	/// GTAO world-space occlusion sampling radius in meters.
	pub gtao_radius: f32,
	/// GTAO contrast exponent.
	pub gtao_power: f32,
	/// Hi-Z SSR maximum ray march distance in view-space meters.
	pub ssr_max_distance: f32,
	/// Hi-Z SSR surface thickness threshold in meters.
	pub ssr_thickness: f32,
	/// Hi-Z SSR ray march step count (`8..=64`).
	pub ssr_steps: u32,
	/// Roughness above which SSR fades out.
	pub ssr_roughness_cutoff: f32,
}

impl Default for ScreenSpaceConfig {
	fn default() -> Self {
		Self {
			taa_blend: 0.1,
			taa_variance_gamma: 1.25,
			gtao_radius: 0.8,
			gtao_power: 1.5,
			ssr_max_distance: 18.0,
			ssr_thickness: 0.25,
			ssr_steps: 24,
			ssr_roughness_cutoff: 0.6,
		}
	}
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GpuScreenSpaceUniforms {
	projection: [[f32; 4]; 4],
	inv_projection: [[f32; 4]; 4],
	viewport: [f32; 4],
	taa_gtao: [f32; 4],
	ssr: [f32; 4],
}

/// Compiled GPU compute pipelines for TAA, GTAO, and Hi-Z SSR.
pub struct ScreenSpacePipelines {
	bgl: wgpu::BindGroupLayout,
	taa_pipeline: wgpu::ComputePipeline,
	gtao_pipeline: wgpu::ComputePipeline,
	ssr_pipeline: wgpu::ComputePipeline,
	sampler: wgpu::Sampler,
}

impl ScreenSpacePipelines {
	/// Compiles `taa_ss.wgsl` (`cs_taa_resolve`, `cs_gtao`, `cs_ssr_hiz`) on `device`.
	#[must_use]
	pub fn new(device: &wgpu::Device) -> Self {
		let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
			label: Some("leptoskit_3d taa_ss.wgsl"),
			source: wgpu::ShaderSource::Wgsl(taa_ss_shader_source().into()),
		});
		let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
			label: Some("leptoskit_3d screen_space bgl"),
			entries: &[
				wgpu::BindGroupLayoutEntry {
					binding: 0,
					visibility: wgpu::ShaderStages::COMPUTE,
					ty: wgpu::BindingType::Buffer {
						ty: wgpu::BufferBindingType::Uniform,
						has_dynamic_offset: false,
						min_binding_size: None,
					},
					count: None,
				},
				wgpu::BindGroupLayoutEntry {
					binding: 1,
					visibility: wgpu::ShaderStages::COMPUTE,
					ty: wgpu::BindingType::Texture {
						sample_type: wgpu::TextureSampleType::Float { filterable: true },
						view_dimension: wgpu::TextureViewDimension::D2,
						multisampled: false,
					},
					count: None,
				},
				wgpu::BindGroupLayoutEntry {
					binding: 2,
					visibility: wgpu::ShaderStages::COMPUTE,
					ty: wgpu::BindingType::Texture {
						sample_type: wgpu::TextureSampleType::Float { filterable: true },
						view_dimension: wgpu::TextureViewDimension::D2,
						multisampled: false,
					},
					count: None,
				},
				wgpu::BindGroupLayoutEntry {
					binding: 3,
					visibility: wgpu::ShaderStages::COMPUTE,
					ty: wgpu::BindingType::Texture {
						sample_type: wgpu::TextureSampleType::Float { filterable: false },
						view_dimension: wgpu::TextureViewDimension::D2,
						multisampled: false,
					},
					count: None,
				},
				wgpu::BindGroupLayoutEntry {
					binding: 4,
					visibility: wgpu::ShaderStages::COMPUTE,
					ty: wgpu::BindingType::Texture {
						sample_type: wgpu::TextureSampleType::Float { filterable: false },
						view_dimension: wgpu::TextureViewDimension::D2,
						multisampled: false,
					},
					count: None,
				},
				wgpu::BindGroupLayoutEntry {
					binding: 5,
					visibility: wgpu::ShaderStages::COMPUTE,
					ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
					count: None,
				},
				wgpu::BindGroupLayoutEntry {
					binding: 6,
					visibility: wgpu::ShaderStages::COMPUTE,
					ty: wgpu::BindingType::StorageTexture {
						access: wgpu::StorageTextureAccess::WriteOnly,
						format: wgpu::TextureFormat::Rgba16Float,
						view_dimension: wgpu::TextureViewDimension::D2,
					},
					count: None,
				},
			],
		});
		let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
			label: Some("leptoskit_3d screen_space layout"),
			bind_group_layouts: &[Some(&bgl)],
			immediate_size: 0,
		});
		let make = |label, entry| {
			device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
				label: Some(label),
				layout: Some(&layout),
				module: &shader,
				entry_point: Some(entry),
				compilation_options: wgpu::PipelineCompilationOptions::default(),
				cache: None,
			})
		};
		let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
			label: Some("leptoskit_3d screen_space linear sampler"),
			mag_filter: wgpu::FilterMode::Linear,
			min_filter: wgpu::FilterMode::Linear,
			..wgpu::SamplerDescriptor::default()
		});
		Self {
			bgl,
			taa_pipeline: make("leptoskit_3d cs_taa_resolve", "cs_taa_resolve"),
			gtao_pipeline: make("leptoskit_3d cs_gtao", "cs_gtao"),
			ssr_pipeline: make("leptoskit_3d cs_ssr_hiz", "cs_ssr_hiz"),
			sampler,
		}
	}

	/// Dispatches TAA, GTAO, or Hi-Z SSR into `output` (`Rgba16Float`, `STORAGE_BINDING`).
	#[allow(clippy::too_many_arguments)]
	fn dispatch(
		&self,
		device: &wgpu::Device,
		encoder: &mut wgpu::CommandEncoder,
		pipeline: &wgpu::ComputePipeline,
		label: &str,
		projection: Mat4,
		width: u32,
		height: u32,
		config: &ScreenSpaceConfig,
		color_curr: &wgpu::TextureView,
		color_history: &wgpu::TextureView,
		velocity: &wgpu::TextureView,
		depth: &wgpu::TextureView,
		output: &wgpu::TextureView,
	) {
		use wgpu::util::DeviceExt;
		let w = width.max(1);
		let h = height.max(1);
		let uniforms = GpuScreenSpaceUniforms {
			projection: projection.to_cols_array_2d(),
			inv_projection: projection.inverse().to_cols_array_2d(),
			viewport: [w as f32, h as f32, 1.0 / w as f32, 1.0 / h as f32],
			taa_gtao: [
				config.taa_blend,
				config.taa_variance_gamma,
				config.gtao_radius,
				config.gtao_power,
			],
			ssr: [
				config.ssr_max_distance,
				config.ssr_thickness,
				config.ssr_steps as f32,
				config.ssr_roughness_cutoff,
			],
		};
		let ubuf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
			label: Some("leptoskit_3d screen_space uniforms"),
			contents: bytemuck::bytes_of(&uniforms),
			usage: wgpu::BufferUsages::UNIFORM,
		});
		let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
			label: Some(label),
			layout: &self.bgl,
			entries: &[
				wgpu::BindGroupEntry {
					binding: 0,
					resource: ubuf.as_entire_binding(),
				},
				wgpu::BindGroupEntry {
					binding: 1,
					resource: wgpu::BindingResource::TextureView(color_curr),
				},
				wgpu::BindGroupEntry {
					binding: 2,
					resource: wgpu::BindingResource::TextureView(color_history),
				},
				wgpu::BindGroupEntry {
					binding: 3,
					resource: wgpu::BindingResource::TextureView(velocity),
				},
				wgpu::BindGroupEntry {
					binding: 4,
					resource: wgpu::BindingResource::TextureView(depth),
				},
				wgpu::BindGroupEntry {
					binding: 5,
					resource: wgpu::BindingResource::Sampler(&self.sampler),
				},
				wgpu::BindGroupEntry {
					binding: 6,
					resource: wgpu::BindingResource::TextureView(output),
				},
			],
		});
		let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
			label: Some(label),
			timestamp_writes: None,
		});
		pass.set_pipeline(pipeline);
		pass.set_bind_group(0, &bg, &[]);

		pass.dispatch_workgroups(w.div_ceil(8), h.div_ceil(8), 1);
	}

	/// Runs `cs_taa_resolve` writing temporal-resolved HDR color into `output`.
	///
	/// For pictures of your own. The renderer smooths its own with
	/// [`AntiAliasing::OverTime`](crate::AntiAliasing::OverTime), which follows what
	/// moves and doesn't use this.
	#[allow(clippy::too_many_arguments)]
	pub fn dispatch_taa(
		&self,
		device: &wgpu::Device,
		encoder: &mut wgpu::CommandEncoder,
		projection: Mat4,
		width: u32,
		height: u32,
		config: &ScreenSpaceConfig,
		color_curr: &wgpu::TextureView,
		color_history: &wgpu::TextureView,
		velocity: &wgpu::TextureView,
		depth: &wgpu::TextureView,
		output: &wgpu::TextureView,
	) {
		self.dispatch(
			device,
			encoder,
			&self.taa_pipeline,
			"leptoskit_3d TAA resolve",
			projection,
			width,
			height,
			config,
			color_curr,
			color_history,
			velocity,
			depth,
			output,
		);
	}

	/// Runs `cs_gtao` writing screen-space ambient occlusion into `output`.
	#[allow(clippy::too_many_arguments)]
	pub fn dispatch_gtao(
		&self,
		device: &wgpu::Device,
		encoder: &mut wgpu::CommandEncoder,
		projection: Mat4,
		width: u32,
		height: u32,
		config: &ScreenSpaceConfig,
		color_curr: &wgpu::TextureView,
		color_history: &wgpu::TextureView,
		velocity: &wgpu::TextureView,
		depth: &wgpu::TextureView,
		output: &wgpu::TextureView,
	) {
		self.dispatch(
			device,
			encoder,
			&self.gtao_pipeline,
			"leptoskit_3d GTAO",
			projection,
			width,
			height,
			config,
			color_curr,
			color_history,
			velocity,
			depth,
			output,
		);
	}

	/// Runs `cs_ssr_hiz` writing screen-space reflections + confidence alpha into `output`.
	#[allow(clippy::too_many_arguments)]
	pub fn dispatch_ssr(
		&self,
		device: &wgpu::Device,
		encoder: &mut wgpu::CommandEncoder,
		projection: Mat4,
		width: u32,
		height: u32,
		config: &ScreenSpaceConfig,
		color_curr: &wgpu::TextureView,
		color_history: &wgpu::TextureView,
		velocity: &wgpu::TextureView,
		depth: &wgpu::TextureView,
		output: &wgpu::TextureView,
	) {
		self.dispatch(
			device,
			encoder,
			&self.ssr_pipeline,
			"leptoskit_3d Hi-Z SSR",
			projection,
			width,
			height,
			config,
			color_curr,
			color_history,
			velocity,
			depth,
			output,
		);
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn halton_jitter_stays_within_subpixel_bounds_and_varies() {
		let j0 = halton_jitter_ndc(0, 1280, 720);
		let j1 = halton_jitter_ndc(1, 1280, 720);
		let j2 = halton_jitter_ndc(2, 1280, 720);
		assert_ne!(j0, j1);
		assert_ne!(j1, j2);

		for j in [j0, j1, j2] {
			assert!(j[0].abs() <= 1.0 / 1280.0 + 1.0e-6);
			assert!(j[1].abs() <= 1.0 / 720.0 + 1.0e-6);
		}
	}
}

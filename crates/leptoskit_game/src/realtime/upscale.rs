//! Stretches a 3D picture drawn at a lower resolution over a window.
//!
//! The interface is drawn afterwards at the window's own resolution, so its
//! text stays sharp however small the picture is. A canvas in a page needs none
//! of this: the browser stretches it, and its interface is the DOM.

use leptoskit_3d::wgpu;

const SHADER: &str = "
@group(0) @binding(0) var picture: texture_2d<f32>;
@group(0) @binding(1) var smooth_sampler: sampler;

struct Corner {
	@builtin(position) position: vec4<f32>,
	@location(0) uv: vec2<f32>,
}

// One triangle that covers the whole window.
@vertex
fn vertex(@builtin(vertex_index) index: u32) -> Corner {
	let uv = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
	return Corner(vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0), uv);
}

@fragment
fn fragment(corner: Corner) -> @location(0) vec4<f32> {
	return textureSample(picture, smooth_sampler, corner.uv);
}
";

/// A picture smaller than its window, and what stretches it. Rebuilt when
/// either changes size.
pub(crate) struct Upscaler {
	format: wgpu::TextureFormat,
	size: (u32, u32),
	picture: wgpu::TextureView,
	bindings: wgpu::BindGroup,
	pipeline: wgpu::RenderPipeline,
}

impl Upscaler {
	pub(crate) fn new(
		device: &wgpu::Device,
		format: wgpu::TextureFormat,
		size: (u32, u32),
	) -> Self {
		let label = Some("leptoskit_game upscale");
		let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
			label,
			source: wgpu::ShaderSource::Wgsl(SHADER.into()),
		});
		let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
			label,
			layout: None,
			vertex: wgpu::VertexState {
				module: &shader,
				entry_point: Some("vertex"),
				compilation_options: wgpu::PipelineCompilationOptions::default(),
				buffers: &[],
			},
			primitive: wgpu::PrimitiveState::default(),
			depth_stencil: None,
			multisample: wgpu::MultisampleState::default(),
			fragment: Some(wgpu::FragmentState {
				module: &shader,
				entry_point: Some("fragment"),
				compilation_options: wgpu::PipelineCompilationOptions::default(),
				targets: &[Some(format.into())],
			}),
			multiview_mask: None,
			cache: None,
		});
		let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
			label,
			mag_filter: wgpu::FilterMode::Linear,
			min_filter: wgpu::FilterMode::Linear,
			..wgpu::SamplerDescriptor::default()
		});
		let picture = device
			.create_texture(&wgpu::TextureDescriptor {
				label,
				size: wgpu::Extent3d {
					width: size.0,
					height: size.1,
					depth_or_array_layers: 1,
				},
				mip_level_count: 1,
				sample_count: 1,
				dimension: wgpu::TextureDimension::D2,
				format,
				usage: wgpu::TextureUsages::RENDER_ATTACHMENT
					| wgpu::TextureUsages::TEXTURE_BINDING,
				view_formats: &[],
			})
			.create_view(&wgpu::TextureViewDescriptor::default());
		let bindings = device.create_bind_group(&wgpu::BindGroupDescriptor {
			label,
			layout: &pipeline.get_bind_group_layout(0),
			entries: &[
				wgpu::BindGroupEntry {
					binding: 0,
					resource: wgpu::BindingResource::TextureView(&picture),
				},
				wgpu::BindGroupEntry {
					binding: 1,
					resource: wgpu::BindingResource::Sampler(&sampler),
				},
			],
		});

		Self {
			format,
			size,
			picture,
			bindings,
			pipeline,
		}
	}

	pub(crate) fn suits(&self, format: wgpu::TextureFormat, size: (u32, u32)) -> bool {
		self.format == format && self.size == size
	}

	/// Where the small picture goes.
	pub(crate) fn picture(&self) -> &wgpu::TextureView {
		&self.picture
	}

	/// Covers `view` with the picture.
	pub(crate) fn draw(
		&self,
		device: &wgpu::Device,
		queue: &wgpu::Queue,
		view: &wgpu::TextureView,
	) {
		let label = Some("leptoskit_game upscale");
		let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label });
		let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
			label,
			color_attachments: &[Some(wgpu::RenderPassColorAttachment {
				view,
				depth_slice: None,
				resolve_target: None,
				ops: wgpu::Operations {
					load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
					store: wgpu::StoreOp::Store,
				},
			})],
			..wgpu::RenderPassDescriptor::default()
		});
		pass.set_pipeline(&self.pipeline);
		pass.set_bind_group(0, &self.bindings, &[]);
		pass.draw(0..3, 0..1);
		drop(pass);
		queue.submit([encoder.finish()]);
	}
}

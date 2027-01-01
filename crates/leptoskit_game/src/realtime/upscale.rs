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

/// Stretches a picture of any size over windows of one format.
pub(crate) struct Upscaler {
	format: wgpu::TextureFormat,
	pipeline: wgpu::RenderPipeline,
	sampler: wgpu::Sampler,
	/// `None` until the first picture, and while none is wanted.
	picture: Option<Picture>,
}

/// A picture smaller than its window. A game can change its size on any frame,
/// so only this is made again when it does.
struct Picture {
	size: (u32, u32),
	view: wgpu::TextureView,
	bindings: wgpu::BindGroup,
}

const LABEL: Option<&str> = Some("leptoskit_game upscale");

impl Upscaler {
	pub(crate) fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
		let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
			label: LABEL,
			source: wgpu::ShaderSource::Wgsl(SHADER.into()),
		});
		let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
			label: LABEL,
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
			label: LABEL,
			mag_filter: wgpu::FilterMode::Linear,
			min_filter: wgpu::FilterMode::Linear,
			..wgpu::SamplerDescriptor::default()
		});

		Self {
			format,
			pipeline,
			sampler,
			picture: None,
		}
	}

	/// Whether it can draw into a window of `format`.
	pub(crate) fn suits(&self, format: wgpu::TextureFormat) -> bool {
		self.format == format
	}

	/// Where a picture of `size` goes.
	pub(crate) fn fit(&mut self, device: &wgpu::Device, size: (u32, u32)) -> &wgpu::TextureView {
		let picture = match self.picture.take() {
			Some(picture) if picture.size == size => picture,
			_ => self.make(device, size),
		};
		&self.picture.insert(picture).view
	}

	/// Lets the picture's memory go while the 3D picture fills the window.
	pub(crate) fn drop_picture(&mut self) {
		self.picture = None;
	}

	fn make(&self, device: &wgpu::Device, size: (u32, u32)) -> Picture {
		let view = device
			.create_texture(&wgpu::TextureDescriptor {
				label: LABEL,
				size: wgpu::Extent3d {
					width: size.0,
					height: size.1,
					depth_or_array_layers: 1,
				},
				mip_level_count: 1,
				sample_count: 1,
				dimension: wgpu::TextureDimension::D2,
				format: self.format,
				usage: wgpu::TextureUsages::RENDER_ATTACHMENT
					| wgpu::TextureUsages::TEXTURE_BINDING,
				view_formats: &[],
			})
			.create_view(&wgpu::TextureViewDescriptor::default());
		let bindings = device.create_bind_group(&wgpu::BindGroupDescriptor {
			label: LABEL,
			layout: &self.pipeline.get_bind_group_layout(0),
			entries: &[
				wgpu::BindGroupEntry {
					binding: 0,
					resource: wgpu::BindingResource::TextureView(&view),
				},
				wgpu::BindGroupEntry {
					binding: 1,
					resource: wgpu::BindingResource::Sampler(&self.sampler),
				},
			],
		});

		Picture {
			size,
			view,
			bindings,
		}
	}

	/// Covers `view` with the picture last fitted.
	pub(crate) fn draw(
		&self,
		device: &wgpu::Device,
		queue: &wgpu::Queue,
		view: &wgpu::TextureView,
	) {
		let Some(picture) = &self.picture else {
			return;
		};
		let mut encoder =
			device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: LABEL });
		let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
			label: LABEL,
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
		pass.set_bind_group(0, &picture.bindings, &[]);
		pass.draw(0..3, 0..1);
		drop(pass);
		queue.submit([encoder.finish()]);
	}
}

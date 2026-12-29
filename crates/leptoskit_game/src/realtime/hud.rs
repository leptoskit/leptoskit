//! The leptoskit interface over a desktop window's 3D picture.
//!
//! The tree is laid out in points and drawn by `leptoskit_canvas` at the
//! window's pixel ratio into a texture of its own, and only when it looks
//! different from last time. Each frame then lays that texture over the
//! picture, which costs one textured triangle.

use leptoskit_3d::wgpu;
use leptoskit_native::Element;
use leptoskit_native::EventOutcome;
use leptoskit_native::HeadlessBackend;
use leptoskit_native::NativeEvent;
use leptoskit_native::NativeSurface;

use super::Picture;
use crate::Error;
use crate::overlay;
use crate::overlay::Overlay;
use crate::raster::DrawList;
use crate::scene;
use crate::world::World;

/// What the canvas renderer draws into.
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// Copies a premultiplied texture the size of the target over it.
const SHADER: &str = "
@group(0) @binding(0) var interface_pixels: texture_2d<f32>;

@vertex
fn vertex(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
	let corner = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
	return vec4<f32>(corner * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn fragment(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
	return textureLoad(interface_pixels, vec2<i32>(at.xy), 0);
}
";

/// The interface, and the tree it was last given.
pub(crate) struct Hud {
	view: Box<dyn Fn(&World) -> Element>,
	surface: NativeSurface<HeadlessBackend>,
	/// Pixels per point.
	scale: f32,
	layer: Option<Layer>,
}

/// What draws the interface on one device.
struct Layer {
	generation: u64,
	canvas: leptoskit_canvas::Renderer,
	pipeline: wgpu::RenderPipeline,
	sheet: Option<Sheet>,
}

/// A transparent texture the size of the window, with the interface on it.
struct Sheet {
	texture: wgpu::TextureView,
	bindings: wgpu::BindGroup,
	size: (u32, u32),
	scale: f32,
	/// What it shows.
	drawn: Overlay,
}

impl Hud {
	pub(crate) fn new(view: Box<dyn Fn(&World) -> Element>) -> Self {
		Self {
			view,
			surface: NativeSurface::new(HeadlessBackend::new()),
			scale: 1.0,
			layer: None,
		}
	}

	/// Lays the interface out for a window `size` pixels large, `scale` of them
	/// to a point.
	pub(crate) fn resize(&mut self, size: (u32, u32), scale: f32) {
		self.scale = scale;
		self.surface
			.set_viewport(size.0 as f32 / scale, size.1 as f32 / scale);
	}

	/// Presses what is at a point of the window, in pixels. Returns whether a
	/// control there took it, so the game should not.
	pub(crate) fn press(&self, x: f32, y: f32) -> bool {
		self.surface
			.hit_test(x / self.scale, y / self.scale)
			.is_some_and(|node| {
				self.surface.dispatch_event(node, &NativeEvent::Press) == EventOutcome::Handled
			})
	}

	/// Lays the interface out for `world`.
	fn lay_out(&mut self, world: &World) -> Overlay {
		self.surface.set_owned_root((self.view)(world));
		// Nothing replays these: the tree is read, not mirrored in widgets.
		self.surface.backend_mut().take_log();
		overlay::read(&self.surface)
	}

	/// Lays out the interface for `world` and draws it over `picture`.
	pub(crate) fn draw(&mut self, world: &World, picture: &Picture<'_>) -> Result<(), Error> {
		let overlay = self.lay_out(world);

		if overlay.is_empty() {
			return Ok(());
		}

		let layer = match self.layer.take() {
			Some(layer) if layer.generation == picture.gpu.generation() => layer,
			_ => Layer::new(picture),
		};
		self.layer.insert(layer).draw(overlay, self.scale, picture)
	}
}

impl Layer {
	fn new(picture: &Picture<'_>) -> Self {
		let device = picture.gpu.device();
		let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
			label: Some("leptoskit_game interface"),
			source: wgpu::ShaderSource::Wgsl(SHADER.into()),
		});
		let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
			label: Some("leptoskit_game interface"),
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
				targets: &[Some(wgpu::ColorTargetState {
					format: picture.config.format,
					blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
					write_mask: wgpu::ColorWrites::ALL,
				})],
			}),
			multiview_mask: None,
			cache: None,
		});

		Self {
			generation: picture.gpu.generation(),
			canvas: leptoskit_canvas::Renderer::from_gpu(picture.gpu, FORMAT),
			pipeline,
			sheet: None,
		}
	}

	/// Draws `overlay` on the sheet when it is not there already, then lays the
	/// sheet over `picture`.
	fn draw(&mut self, overlay: Overlay, scale: f32, picture: &Picture<'_>) -> Result<(), Error> {
		let size = (picture.config.width, picture.config.height);
		let sheet = match self.sheet.take() {
			Some(sheet) if sheet.size == size && sheet.scale.to_bits() == scale.to_bits() => sheet,
			_ => self.sheet(picture.gpu.device(), size, scale),
		};
		let sheet = self.sheet.insert(sheet);

		if sheet.drawn != overlay {
			let list = DrawList {
				rects: overlay.rects.clone(),
				glyphs: overlay.glyphs.clone(),
				..DrawList::default()
			};
			self.canvas
				.render(
					&scene::to_scene(&list, size.0, size.1),
					&sheet.texture,
					size.0,
					size.1,
					scale,
				)
				.map_err(|error| Error::Gpu(error.to_string()))?;
			sheet.drawn = overlay;
		}

		let mut encoder =
			picture
				.gpu
				.device()
				.create_command_encoder(&wgpu::CommandEncoderDescriptor {
					label: Some("leptoskit_game interface"),
				});
		let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
			label: Some("leptoskit_game interface"),
			color_attachments: &[Some(wgpu::RenderPassColorAttachment {
				view: picture.view,
				depth_slice: None,
				resolve_target: None,
				ops: wgpu::Operations {
					load: wgpu::LoadOp::Load,
					store: wgpu::StoreOp::Store,
				},
			})],
			..wgpu::RenderPassDescriptor::default()
		});
		pass.set_pipeline(&self.pipeline);
		pass.set_bind_group(0, &sheet.bindings, &[]);
		pass.draw(0..3, 0..1);
		drop(pass);
		picture.gpu.queue().submit([encoder.finish()]);

		Ok(())
	}

	/// An empty sheet.
	fn sheet(&self, device: &wgpu::Device, size: (u32, u32), scale: f32) -> Sheet {
		let texture = device
			.create_texture(&wgpu::TextureDescriptor {
				label: Some("leptoskit_game interface"),
				size: wgpu::Extent3d {
					width: size.0,
					height: size.1,
					depth_or_array_layers: 1,
				},
				mip_level_count: 1,
				sample_count: 1,
				dimension: wgpu::TextureDimension::D2,
				format: FORMAT,
				usage: wgpu::TextureUsages::RENDER_ATTACHMENT
					| wgpu::TextureUsages::TEXTURE_BINDING,
				view_formats: &[],
			})
			.create_view(&wgpu::TextureViewDescriptor::default());
		let bindings = device.create_bind_group(&wgpu::BindGroupDescriptor {
			label: Some("leptoskit_game interface"),
			layout: &self.pipeline.get_bind_group_layout(0),
			entries: &[wgpu::BindGroupEntry {
				binding: 0,
				resource: wgpu::BindingResource::TextureView(&texture),
			}],
		});

		Sheet {
			texture,
			bindings,
			size,
			scale,
			drawn: Overlay::default(),
		}
	}
}

#[cfg(test)]
mod tests {
	use std::sync::Arc;
	use std::sync::atomic::AtomicU32;
	use std::sync::atomic::Ordering;

	use leptoskit_native::components::Button;
	use leptoskit_native::components::View;

	use super::*;

	#[test]
	fn a_press_reaches_the_control_under_it_at_any_scale() {
		let presses = Arc::new(AtomicU32::new(0));
		let count = Arc::clone(&presses);
		let mut hud = Hud::new(Box::new(move |_| {
			let count = Arc::clone(&count);
			View().class("w-full h-full").child(
				Button("Jump")
					.class("absolute left-4 top-4 w-24 h-8")
					.on_press(move || {
						count.fetch_add(1, Ordering::Relaxed);
					}),
			)
		}));
		// A window 400 by 300 points on a display with two pixels to a point.
		hud.resize((800, 600), 2.0);
		let _ = hud.lay_out(&World::new());

		assert!(hud.press(60.0, 60.0), "the button starts 32 pixels in");
		assert!(!hud.press(20.0, 20.0), "this would be in it at one to one");
		assert!(!hud.press(600.0, 400.0), "the game gets presses beside it");
		assert_eq!(presses.load(Ordering::Relaxed), 1);
	}
}

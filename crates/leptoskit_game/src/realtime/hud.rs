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
use winit::dpi::PhysicalPosition;
use winit::event::DeviceId;
use winit::event::ElementState;
use winit::event::MouseButton;
use winit::event::TouchPhase;
use winit::event::WindowEvent;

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
	cursor: PhysicalPosition<f64>,
	/// Whether the mouse button that is down went down on a control.
	owns_mouse: bool,
	/// The fingers that went down on a control and have not lifted.
	fingers: Vec<(DeviceId, u64)>,
	layer: Option<Layer>,
}

/// What draws the interface with one device over pictures of one format.
struct Layer {
	generation: u64,
	/// The format of the pictures it goes over. A window can change its own
	/// when it moves to another display.
	over: wgpu::TextureFormat,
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
			cursor: PhysicalPosition::default(),
			owns_mouse: false,
			fingers: Vec::new(),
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

	/// Offers the interface a window event. Returns whether it is the
	/// interface's, so the game should not see it: a press on a control, and
	/// what ends that press wherever it ends. The game would otherwise see a
	/// button or a finger lift that it never saw go down.
	pub(crate) fn takes(&mut self, event: &WindowEvent) -> bool {
		match event {
			WindowEvent::CursorMoved { position, .. } => {
				self.cursor = *position;
				false
			}
			WindowEvent::MouseInput {
				state,
				button: MouseButton::Left,
				..
			} => match state {
				ElementState::Pressed => {
					self.owns_mouse = self.press(self.cursor);
					self.owns_mouse
				}
				ElementState::Released => std::mem::take(&mut self.owns_mouse),
			},
			WindowEvent::Touch(touch) => {
				let finger = (touch.device_id, touch.id);
				let owned = self.fingers.contains(&finger);

				match touch.phase {
					TouchPhase::Started => {
						let taken = self.press(touch.location);

						if taken && !owned {
							self.fingers.push(finger);
						}

						taken
					}
					TouchPhase::Moved => owned,
					TouchPhase::Ended | TouchPhase::Cancelled => {
						self.fingers.retain(|held| *held != finger);
						owned
					}
				}
			}
			_ => false,
		}
	}

	/// Presses what is at a point of the window, in pixels. Returns whether a
	/// control there took it.
	fn press(&self, at: PhysicalPosition<f64>) -> bool {
		let at = at.to_logical::<f32>(f64::from(self.scale));
		self.surface.hit_test(at.x, at.y).is_some_and(|node| {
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
			Some(layer) if layer.suits(picture) => layer,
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
			over: picture.config.format,
			canvas: leptoskit_canvas::Renderer::from_gpu(picture.gpu, FORMAT),
			pipeline,
			sheet: None,
		}
	}

	/// Whether it can draw over `picture`.
	fn suits(&self, picture: &Picture<'_>) -> bool {
		self.generation == picture.gpu.generation() && self.over == picture.config.format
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
	use std::pin::pin;
	use std::sync::Arc;
	use std::sync::atomic::AtomicU32;
	use std::sync::atomic::Ordering;
	use std::task::Context;
	use std::task::Poll;
	use std::task::Waker;

	use leptoskit_canvas::leptoskit_gpu::GpuHub;
	use leptoskit_native::components::Button;
	use leptoskit_native::components::View;
	use winit::event::Touch;

	use super::*;

	/// A 400 by 300 window with one button from (16, 16) to (112, 48), and how
	/// often it was pressed.
	fn with_a_button() -> (Hud, Arc<AtomicU32>) {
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
		hud.resize((400, 300), 1.0);
		let _ = hud.lay_out(&World::new());
		(hud, presses)
	}

	fn mouse(button: MouseButton, state: ElementState) -> WindowEvent {
		WindowEvent::MouseInput {
			device_id: DeviceId::dummy(),
			state,
			button,
		}
	}

	fn move_to(x: f64, y: f64) -> WindowEvent {
		WindowEvent::CursorMoved {
			device_id: DeviceId::dummy(),
			position: PhysicalPosition::new(x, y),
		}
	}

	fn touch(id: u64, phase: TouchPhase, x: f64, y: f64) -> WindowEvent {
		WindowEvent::Touch(Touch {
			device_id: DeviceId::dummy(),
			phase,
			location: PhysicalPosition::new(x, y),
			force: None,
			id,
		})
	}

	#[test]
	fn a_press_the_interface_takes_is_its_own_until_it_is_let_go() {
		use ElementState::Pressed;
		use ElementState::Released;
		use MouseButton::Left;
		use MouseButton::Right;

		let (mut hud, presses) = with_a_button();
		hud.takes(&move_to(60.0, 30.0));
		assert!(hud.takes(&mouse(Left, Pressed)));
		assert!(
			!hud.takes(&mouse(Right, Pressed)),
			"the game has the others"
		);
		assert!(!hud.takes(&mouse(Right, Released)));
		// Dragged off the button before it is let go.
		hud.takes(&move_to(300.0, 200.0));
		assert!(hud.takes(&mouse(Left, Released)), "the game saw no press");
		assert_eq!(presses.load(Ordering::Relaxed), 1);

		assert!(!hud.takes(&mouse(Left, Pressed)));
		hud.takes(&move_to(60.0, 30.0));
		assert!(!hud.takes(&mouse(Left, Released)), "the game saw the press");
		assert_eq!(presses.load(Ordering::Relaxed), 1);
	}

	#[test]
	fn a_finger_on_a_control_is_the_interfaces_until_it_lifts() {
		use TouchPhase::Cancelled;
		use TouchPhase::Ended;
		use TouchPhase::Moved;
		use TouchPhase::Started;

		let (mut hud, presses) = with_a_button();

		for end in [Ended, Cancelled] {
			assert!(hud.takes(&touch(1, Started, 60.0, 30.0)));
			// A second finger plays the game meanwhile.
			assert!(!hud.takes(&touch(2, Started, 300.0, 200.0)));
			assert!(hud.takes(&touch(1, Moved, 300.0, 200.0)));
			assert!(!hud.takes(&touch(2, Moved, 60.0, 30.0)));
			assert!(hud.takes(&touch(1, end, 300.0, 200.0)));
			assert!(!hud.takes(&touch(2, end, 60.0, 30.0)));
			assert!(!hud.takes(&touch(1, Moved, 60.0, 30.0)), "it has lifted");
		}

		assert_eq!(presses.load(Ordering::Relaxed), 2);
	}

	/// A window moved to another display can change its format and keep its GPU.
	#[test]
	fn a_window_that_changes_format_keeps_its_interface() {
		let device = match GpuHub::global().device(None) {
			Ok(device) => device,
			Err(leptoskit_3d::Error::NoAdapter(why)) => return eprintln!("skipping: {why}"),
			Err(error) => panic!("{error}"),
		};
		let (mut hud, _) = with_a_button();
		let world = World::new();

		for format in [
			wgpu::TextureFormat::Bgra8Unorm,
			wgpu::TextureFormat::Rgba16Float,
		] {
			let texture = device.device().create_texture(&wgpu::TextureDescriptor {
				label: None,
				size: wgpu::Extent3d {
					width: 400,
					height: 300,
					depth_or_array_layers: 1,
				},
				mip_level_count: 1,
				sample_count: 1,
				dimension: wgpu::TextureDimension::D2,
				format,
				usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
				view_formats: &[],
			});
			let scope = device
				.device()
				.push_error_scope(wgpu::ErrorFilter::Validation);
			hud.draw(
				&world,
				&Picture {
					gpu: &device,
					view: &texture.create_view(&wgpu::TextureViewDescriptor::default()),
					config: &wgpu::SurfaceConfiguration {
						usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
						format,
						width: 400,
						height: 300,
						present_mode: wgpu::PresentMode::Fifo,
						desired_maximum_frame_latency: 2,
						alpha_mode: wgpu::CompositeAlphaMode::Auto,
						view_formats: Vec::new(),
						color_space: wgpu::SurfaceColorSpace::Auto,
					},
				},
			)
			.unwrap();
			let answer = pin!(scope.pop()).poll(&mut Context::from_waker(Waker::noop()));
			assert_eq!(
				answer.map(|refused| refused.map(|error| error.to_string())),
				Poll::Ready(None),
				"{format:?}"
			);
		}
	}

	#[test]
	fn a_press_reaches_the_control_under_it_at_any_scale() {
		let (mut hud, presses) = with_a_button();
		// The same window on a display with two pixels to a point.
		hud.resize((800, 600), 2.0);
		let _ = hud.lay_out(&World::new());

		let press = |x, y| hud.press(PhysicalPosition::new(x, y));
		assert!(press(60.0, 60.0), "the button starts 32 pixels in");
		assert!(!press(20.0, 20.0), "this would be in it at one to one");
		assert!(!press(600.0, 400.0), "the game gets presses beside it");
		assert_eq!(presses.load(Ordering::Relaxed), 1);
	}
}

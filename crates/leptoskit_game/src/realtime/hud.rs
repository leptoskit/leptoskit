//! The leptoskit interface over a desktop window's 3D picture.
//!
//! The tree is laid out in points and drawn by `leptoskit_canvas` at the
//! window's pixel ratio into a texture of its own, and only when it looks
//! different from last time. Each frame then lays that texture over the
//! picture, which costs one textured triangle.

use std::sync::Arc;

use leptoskit_3d::wgpu;
use leptoskit_canvas::Scene;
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
use super::lettering::Lettering;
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
	lettering: Lettering,
	surface: NativeSurface<HeadlessBackend>,
	/// What the tree looks like.
	overlay: Overlay,
	/// How often that changed.
	version: u64,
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
	/// The [`Hud::version`] it shows, or 0 for none.
	drawn: u64,
}

impl Hud {
	pub(crate) fn new(view: Box<dyn Fn(&World) -> Element>, lettering: Lettering) -> Self {
		let backend = HeadlessBackend::new().with_text_measurer(Arc::new(lettering.clone()));
		Self {
			view,
			lettering,
			surface: NativeSurface::new(backend),
			overlay: Overlay::default(),
			version: 0,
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
	pub(super) fn lay_out(&mut self, world: &World) {
		self.surface.set_root_with(|| (self.view)(world));

		// Nothing replays these: the tree is read, not mirrored in widgets. But
		// without any, it looks as it did.
		if self.surface.backend_mut().take_log().is_empty() {
			return;
		}

		let overlay = overlay::read(&self.surface);

		if overlay != self.overlay {
			self.overlay = overlay;
			self.version += 1;
		}
	}

	/// Lays out the interface for `world` and draws it over `picture`.
	pub(crate) fn draw(&mut self, world: &World, picture: &Picture<'_>) -> Result<(), Error> {
		self.lay_out(world);

		if self.overlay.is_empty() {
			return Ok(());
		}

		let layer = match self.layer.take() {
			Some(layer) if layer.suits(picture) => layer,
			_ => Layer::new(picture, &self.lettering)?,
		};
		let (overlay, lettering) = (&self.overlay, &self.lettering);
		let interface = || {
			let boxes = DrawList {
				rects: overlay.rects.clone(),
				..DrawList::default()
			};
			let boxes = scene::to_scene(&boxes, picture.config.width, picture.config.height);
			let write = |scene, label| lettering.write(scene, label);
			overlay.labels.iter().fold(boxes, write)
		};
		self.layer
			.insert(layer)
			.draw(interface, self.version, self.scale, picture)
	}
}

impl Layer {
	fn new(picture: &Picture<'_>, lettering: &Lettering) -> Result<Self, Error> {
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
		let mut canvas = leptoskit_canvas::Renderer::from_gpu(picture.gpu, FORMAT);
		lettering.install(&mut canvas)?;

		Ok(Self {
			generation: picture.gpu.generation(),
			over: picture.config.format,
			canvas,
			pipeline,
			sheet: None,
		})
	}

	/// Whether it can draw over `picture`.
	fn suits(&self, picture: &Picture<'_>) -> bool {
		self.generation == picture.gpu.generation() && self.over == picture.config.format
	}

	/// Draws the `interface` on the sheet when this `version` of it is not there
	/// already, then lays the sheet over `picture`.
	fn draw(
		&mut self,
		interface: impl FnOnce() -> Scene,
		version: u64,
		scale: f32,
		picture: &Picture<'_>,
	) -> Result<(), Error> {
		let size = (picture.config.width, picture.config.height);
		let sheet = match self.sheet.take() {
			Some(sheet) if sheet.size == size && sheet.scale.to_bits() == scale.to_bits() => sheet,
			_ => self.sheet(picture.gpu.device(), size, scale),
		};
		let sheet = self.sheet.insert(sheet);

		if sheet.drawn != version {
			self.canvas
				.render(&interface(), &sheet.texture, size.0, size.1, scale)
				.map_err(|error| Error::Gpu(error.to_string()))?;
			sheet.drawn = version;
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
			drawn: 0,
		}
	}
}

#[cfg(test)]
mod tests {
	use std::pin::pin;
	use std::sync::atomic::AtomicU32;
	use std::sync::atomic::Ordering;
	use std::task::Context;
	use std::task::Poll;
	use std::task::Waker;

	use leptoskit_canvas::leptoskit_gpu::GpuHub;
	use leptoskit_native::components::Button;
	use leptoskit_native::components::Text;
	use leptoskit_native::components::View;
	use winit::event::Touch;

	use super::*;

	fn showing(view: impl Fn(&World) -> Element + 'static) -> Hud {
		Hud::new(Box::new(view), Lettering::default())
	}

	/// A 400 by 300 window with one button from (16, 16) to (112, 48), and how
	/// often it was pressed.
	fn with_a_button() -> (Hud, Arc<AtomicU32>) {
		let presses = Arc::new(AtomicU32::new(0));
		let count = Arc::clone(&presses);
		let mut hud = showing(move |_| {
			let count = Arc::clone(&count);
			View().class("w-full h-full").child(
				Button("Jump")
					.class("absolute left-4 top-4 w-24 h-8")
					.on_press(move || {
						count.fetch_add(1, Ordering::Relaxed);
					}),
			)
		});
		hud.resize((400, 300), 1.0);
		hud.lay_out(&World::new());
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

	fn gpu() -> Option<leptoskit_3d::GpuDevice> {
		match GpuHub::global().device(None) {
			Ok(device) => Some(device),
			Err(leptoskit_3d::Error::NoAdapter(why)) => {
				eprintln!("skipping: {why}");
				None
			}
			Err(error) => panic!("{error}"),
		}
	}

	/// Draws `hud` over an empty picture, `size` pixels large.
	fn draw(
		hud: &mut Hud,
		gpu: &leptoskit_3d::GpuDevice,
		size: (u32, u32),
		format: wgpu::TextureFormat,
	) -> wgpu::Texture {
		let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC;
		let texture = gpu.device().create_texture(&wgpu::TextureDescriptor {
			label: None,
			size: wgpu::Extent3d {
				width: size.0,
				height: size.1,
				depth_or_array_layers: 1,
			},
			mip_level_count: 1,
			sample_count: 1,
			dimension: wgpu::TextureDimension::D2,
			format,
			usage,
			view_formats: &[],
		});
		hud.draw(
			&World::new(),
			&Picture {
				gpu,
				view: &texture.create_view(&wgpu::TextureViewDescriptor::default()),
				config: &wgpu::SurfaceConfiguration {
					usage,
					format,
					width: size.0,
					height: size.1,
					present_mode: wgpu::PresentMode::Fifo,
					desired_maximum_frame_latency: 2,
					alpha_mode: wgpu::CompositeAlphaMode::Auto,
					view_formats: Vec::new(),
					color_space: wgpu::SurfaceColorSpace::Auto,
				},
			},
		)
		.unwrap();
		texture
	}

	/// A window moved to another display can change its format and keep its GPU.
	#[test]
	fn a_window_that_changes_format_keeps_its_interface() {
		let Some(gpu) = gpu() else {
			return;
		};
		let (mut hud, _) = with_a_button();

		for format in [
			wgpu::TextureFormat::Bgra8Unorm,
			wgpu::TextureFormat::Rgba16Float,
		] {
			let scope = gpu.device().push_error_scope(wgpu::ErrorFilter::Validation);
			draw(&mut hud, &gpu, (400, 300), format);
			let answer = pin!(scope.pop()).poll(&mut Context::from_waker(Waker::noop()));
			assert_eq!(
				answer.map(|refused| refused.map(|error| error.to_string())),
				Poll::Ready(None),
				"{format:?}"
			);
		}
	}

	/// How far the white letters stay from each side of the red box they are in,
	/// in points: left, top, right, bottom. And how large that box is.
	fn margins(gpu: &leptoskit_3d::GpuDevice, text: Element, scale: f32) -> ([f32; 4], [f32; 2]) {
		let size = [300.0, 200.0].map(|points| (points * scale) as u32);
		let text = std::cell::Cell::new(Some(text));
		let mut hud = showing(move |_| {
			View().class("w-full h-full").children(
				text.take()
					.map(|text| text.class("absolute left-[12px] top-[8px]")),
			)
		});
		hud.resize((size[0], size[1]), scale);
		let format = wgpu::TextureFormat::Rgba8Unorm;
		let texture = draw(&mut hud, gpu, (size[0], size[1]), format);
		let pixels = leptoskit_3d::Renderer::new(&leptoskit_3d::Gpu::from_device(gpu.clone()))
			.read_back(&texture)
			.unwrap();
		let around = |is_in: fn(&[u8]) -> bool| {
			let (mut low, mut high) = ([f32::INFINITY; 2], [0.0_f32; 2]);

			for (index, _) in pixels
				.chunks(4)
				.enumerate()
				.filter(|(_, pixel)| is_in(pixel))
			{
				let at = [index as u32 % size[0], index as u32 / size[0]];

				for axis in 0..2 {
					low[axis] = low[axis].min(at[axis] as f32 / scale);
					high[axis] = high[axis].max((at[axis] + 1) as f32 / scale);
				}
			}

			(low, high)
		};
		let (low, high) = around(|pixel| pixel[0] > 127);
		let (first, last) = around(|pixel| pixel[1] > 127);
		(
			[
				first[0] - low[0],
				first[1] - low[1],
				high[0] - last[0],
				high[1] - last[1],
			],
			[high[0] - low[0], high[1] - low[1]],
		)
	}

	/// An `H` stands a tenth of the text's size from both ends of its place. Over
	/// it is a third for accents, and below it for tails.
	#[test]
	fn letters_fill_the_box_their_layout_gives_them() {
		let Some(gpu) = gpu() else {
			return;
		};

		for scale in [1.0, 1.5, 2.0] {
			for (class, size, line) in [
				("text-sm leading-5 max-w-[100px]", 14.0, 20.0),
				// The line height of the typeface.
				("text-3xl max-w-[210px]", 30.0, 40.86),
			] {
				let text = Text("HHHHHHHH HHHHHHHH HHHHHHHH")
					.class("bg-[#ff0000] text-white")
					.class(class);
				let ([left, top, right, bottom], [width, height]) = margins(&gpu, text, scale);
				let what = format!(
					"{class} at {scale}: {left} {top} {right} {bottom} in {width} by {height}"
				);
				let pixel = 1.0 / scale;
				assert!((height - 3.0 * line).abs() <= pixel, "{what}");
				assert!(
					(width - 8.0 * 0.782 * size).abs() < 0.05 * size + pixel,
					"{what}"
				);

				for side in [left, right] {
					assert!((side - 0.114 * size).abs() < 0.03 * size + pixel, "{what}");
				}

				for side in [top, bottom] {
					assert!((side - 0.33 * size).abs() < 0.12 * size + pixel, "{what}");
				}
			}
		}
	}

	#[test]
	fn text_goes_where_its_classes_say() {
		let Some(gpu) = gpu() else {
			return;
		};
		let red = "bg-[#ff0000] text-white text-base w-40 h-20";
		let at = |text: Element| margins(&gpu, text.class(red), 1.0).0;

		let [left, top, right, bottom] = at(Text("HHH").class("pl-5 pt-3"));
		assert!(
			(21.0..23.0).contains(&left) && right > 90.0,
			"{left} {right}"
		);
		assert!(
			(17.0..21.0).contains(&top) && bottom > 40.0,
			"{top} {bottom}"
		);
		let [left, _, right, _] = at(Text("HHH").class("text-center"));
		assert!((left - right).abs() <= 1.0, "{left} {right}");
		let [left, _, right, _] = at(Text("HHH").class("text-end"));
		assert!(left > 100.0 && right < 3.0, "{left} {right}");

		let [left, top, right, bottom] = at(Button("HHH"));
		assert!((left - right).abs() <= 1.0, "{left} {right}");
		assert!((top - bottom).abs() <= 2.0, "{top} {bottom}");
	}

	#[test]
	fn a_press_reaches_the_control_under_it_at_any_scale() {
		let (mut hud, presses) = with_a_button();
		// The same window on a display with two pixels to a point.
		hud.resize((800, 600), 2.0);
		hud.lay_out(&World::new());

		let press = |x, y| hud.press(PhysicalPosition::new(x, y));
		assert!(press(60.0, 60.0), "the button starts 32 pixels in");
		assert!(!press(20.0, 20.0), "this would be in it at one to one");
		assert!(!press(600.0, 400.0), "the game gets presses beside it");
		assert_eq!(presses.load(Ordering::Relaxed), 1);
	}

	#[test]
	fn an_interface_that_looks_the_same_is_not_drawn_again() {
		let trees = Arc::new(AtomicU32::new(0));
		let spent = Arc::new(AtomicU32::new(0));
		let (tree_count, purse) = (Arc::clone(&trees), Arc::clone(&spent));
		let mut hud = showing(move |world| {
			let coins = *world.get::<u32>().unwrap();
			Element::memo(coins, || {
				tree_count.fetch_add(1, Ordering::Relaxed);
				let purse = Arc::clone(&purse);
				View().class("w-full h-full").children([
					// From ten on, the purse is full.
					Text(format!("{} coins", coins.min(10))).class("text-white"),
					Button("Spend")
						.class("absolute right-4 top-4 w-24 h-8 bg-black")
						.on_press(move || {
							purse.fetch_add(coins, Ordering::Relaxed);
						}),
				])
			})
		});
		hud.resize((400, 300), 1.0);
		let mut world = World::new();
		let mut frame = |hud: &mut Hud, coins: u32| {
			world.insert(coins);
			hud.lay_out(&world);
			(hud.version, trees.load(Ordering::Relaxed))
		};
		assert_eq!(frame(&mut hud, 9), (1, 1));
		assert_eq!(frame(&mut hud, 9), (1, 1));
		assert_eq!(frame(&mut hud, 10), (2, 2));
		assert_eq!(hud.overlay.labels[0].text, "10 coins");
		assert_eq!(
			frame(&mut hud, 11),
			(2, 3),
			"it is built, and looks the same"
		);

		// A press gets what the interface was last built from.
		assert_eq!(frame(&mut hud, 11), (2, 3));
		assert!(hud.press(PhysicalPosition::new(340.0, 30.0)));
		assert_eq!(spent.load(Ordering::Relaxed), 11);

		// The button moves with the window's edge.
		let before = hud.overlay.rects[0].x;
		hud.resize((500, 300), 1.0);
		assert_eq!(frame(&mut hud, 11), (3, 3));
		assert_eq!(hud.overlay.rects[0].x - before, 100.0);
	}

	/// The numbers a HUD shows.
	#[derive(Clone, Copy, Hash)]
	struct Shown {
		health: u32,
		coins: u32,
	}

	/// About forty elements: bars, a purse, a quest list and an action bar.
	/// `keep` wraps each of them.
	fn adventure(shown: Shown, keep: fn(u32, &dyn Fn() -> Element) -> Element) -> Element {
		let bar = |name: &'static str, value: u32| {
			View().class("flex-row items-center gap-2").children([
				Text(name).class("text-white text-sm w-16"),
				View().class("w-40 h-3 bg-black rounded").child(
					View()
						.class("h-3 bg-red-500 rounded")
						.class(format!("w-[{value}%]")),
				),
			])
		};
		let quests = || {
			(0..6).map(|quest| {
				View().class("flex-row gap-2 px-2 py-1").children([
					Text(format!("{quest}.")).class("text-white text-sm"),
					Text("Bring the lantern home").class("text-white text-sm"),
				])
			})
		};
		let slots = || {
			(1..=8).map(|slot| {
				Button(format!("{slot}")).class("w-10 h-10 bg-slate-800 text-white rounded")
			})
		};

		View().class("w-full h-full").children([
			keep(shown.health, &|| {
				View()
					.class("absolute left-4 top-4 flex-col gap-2")
					.children([bar("Health", shown.health), bar("Stamina", 80)])
			}),
			keep(shown.coins, &|| {
				Text(format!("{} coins", shown.coins)).class("absolute right-4 top-4 text-white")
			}),
			keep(1_000_001, &|| {
				View()
					.class("absolute right-4 top-16 w-64 flex-col bg-black/50")
					.children(quests())
			}),
			keep(1_000_002, &|| {
				View()
					.class("absolute left-4 bottom-4 flex-row gap-2")
					.children(slots())
			}),
		])
	}

	/// What the interface costs the CPU each frame before it is drawn.
	///
	/// ```sh
	/// cargo test --release -p leptoskit_game --lib --features window hud_bench -- --ignored --nocapture
	/// ```
	#[test]
	#[ignore = "a benchmark: run it on purpose, in release"]
	fn hud_bench() {
		type Build = fn(Shown) -> Element;
		let built: Build = |shown| adventure(shown, |_, build| build());
		let parts: Build = |shown| adventure(shown, |deps, build| Element::memo(deps, build));
		let whole: Build = |shown| {
			Element::memo(shown, || {
				adventure(shown, |deps, build| Element::memo(deps, build))
			})
		};
		let rows = [
			("built, unchanged", false, built),
			("built, one number changes", true, built),
			("memo parts, unchanged", false, parts),
			("memo parts, one changes", true, parts),
			("memo whole, unchanged", false, whole),
			("memo whole, one changes", true, whole),
		];

		for (name, changes, build) in rows {
			let mut hud = showing(move |world| {
				build(Shown {
					health: 60,
					coins: *world.get::<u32>().unwrap(),
				})
			});
			hud.resize((1280, 720), 1.0);
			let mut world = World::new();
			world.insert(0_u32);
			let frame = |_| {
				*world.get_mut::<u32>().unwrap() += u32::from(changes);
				let start = std::time::Instant::now();
				hud.lay_out(&world);
				std::hint::black_box(&hud.overlay);
				start.elapsed()
			};
			// The first frames shape the text.
			let mut times: Vec<_> = (0..3_000).map(frame).skip(100).collect();
			times.sort_unstable();
			println!(
				"{name:<26} median {:>7.2} µs, p10 {:>7.2} µs",
				times[times.len() / 2].as_secs_f64() * 1e6,
				times[times.len() / 10].as_secs_f64() * 1e6,
			);
		}
	}
}

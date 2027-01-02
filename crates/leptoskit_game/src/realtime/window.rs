//! A game in a desktop window: macOS, Windows, and Linux on X11 or Wayland.
//!
//! winit opens the window and says when it moves, resizes, hides, or wants a
//! frame. wgpu presents to it. The window owns nothing the game needs, so
//! losing its surface or the GPU costs a few frames and no state.

use std::sync::Arc;
use std::sync::OnceLock;
use std::time::Duration;
use std::time::Instant;

use glam::Vec2;
use leptoskit_3d::GpuDevice;
use leptoskit_3d::wgpu;
use leptoskit_canvas::leptoskit_gpu::GpuHub;
use leptoskit_native::Element;
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::dpi::PhysicalPosition;
use winit::error::ExternalError;
use winit::event::DeviceEvent;
use winit::event::DeviceId;
use winit::event::ElementState;
use winit::event::StartCause;
use winit::event::WindowEvent;
use winit::event_loop::ActiveEventLoop;
use winit::event_loop::ControlFlow;
use winit::event_loop::EventLoop;
use winit::keyboard::Key;
use winit::keyboard::NamedKey;
use winit::window::CursorGrabMode;
use winit::window::Window;
use winit::window::WindowId;

use super::Outcome;
use super::Presenter;
use super::Running;
use super::hud::Hud;
use super::lettering::Lettering;
use crate::Error;
use crate::ecs::GameApp;
use crate::inbox::GameSender;
use crate::pointer::Pointer;
use crate::scene_sync::SceneSync;
use crate::world::World;

/// How long to wait before asking again for a picture the window did not have.
/// Asking at once would spin while it is covered or changing size.
const RETRY: Duration = Duration::from_millis(50);

type EventHook = Box<dyn FnMut(&mut World, &WindowEvent)>;
type HudView = Box<dyn Fn(&World) -> Element>;

/// Insert it as a resource to close the game's window when the frame ends.
///
/// ```
/// use leptoskit_game::CloseWindow;
/// use leptoskit_game::GameApp;
/// use leptoskit_game::Input;
/// use leptoskit_game::Stage;
///
/// let mut app = GameApp::new();
/// app.add_fn(Stage::Update, "quit", |world| {
/// 	let quit = world
/// 		.get::<Input>()
/// 		.is_some_and(|input| input.messages().iter().any(|message| message == "quit"));
/// 	if quit {
/// 		world.insert(CloseWindow);
/// 	}
/// });
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CloseWindow;

/// Runs a [`GameApp`] in a desktop window.
///
/// The simulation keeps its fixed step whatever the display's refresh rate,
/// and the picture moves smoothly between steps. The game pauses while the
/// window is minimised or fully covered, and carries on where it was. Losing
/// the window's surface or the GPU is repaired without losing the game.
///
/// Windows and Wayland do not say when a window is covered, so there the game
/// plays on behind other windows. Wayland does not say when it is minimised
/// either.
///
/// ```no_run
/// use leptoskit_game::GameApp;
/// use leptoskit_game::GameWindow;
/// use leptoskit_game::RenderStats;
/// use leptoskit_native::components::Text;
///
/// # fn main() -> Result<(), leptoskit_game::Error> {
/// GameWindow::new(GameApp::new())
/// 	.title("Lighthouse")
/// 	.size(1280.0, 720.0)
/// 	.hud(|world| {
/// 		let cost = world.get::<RenderStats>().map_or(0.0, |stats| {
/// 			stats.cpu.as_secs_f64() * 1000.0
/// 		});
/// 		Text(format!("{cost:.1} ms")).class("text-white")
/// 	})
/// 	.run()
/// # }
/// ```
pub struct GameWindow {
	app: GameApp,
	title: String,
	size: (f64, f64),
	vsync: bool,
	hud: Option<HudView>,
	lettering: Option<Lettering>,
	on_event: Option<EventHook>,
}

impl GameWindow {
	/// A window for `app`, 1280 by 720 points.
	#[must_use]
	pub fn new(app: GameApp) -> Self {
		Self {
			app,
			title: "leptoskit".to_owned(),
			size: (1280.0, 720.0),
			vsync: true,
			hud: None,
			lettering: None,
			on_event: None,
		}
	}

	/// The window's title.
	#[must_use]
	pub fn title(mut self, title: impl Into<String>) -> Self {
		self.title = title.into();
		self
	}

	/// The size the window opens at, in points.
	#[must_use]
	pub const fn size(mut self, width: f64, height: f64) -> Self {
		self.size = (width, height);
		self
	}

	/// Whether frames wait for the display, as they do unless this is `false`.
	/// Without it frames may tear, and come as fast as the game and the platform
	/// allow: macOS still paces a window to its display.
	#[must_use]
	pub const fn vsync(mut self, vsync: bool) -> Self {
		self.vsync = vsync;
		self
	}

	/// Draws an interface over the game, from the world each frame leaves.
	///
	/// `view` runs in every frame. Wrap what seldom changes in
	/// [`Element::memo`], and it is built again only when a value it shows has
	/// changed.
	///
	/// It is an ordinary leptoskit tree. A click or a touch that a control
	/// handles belongs to the control until it is let go: neither the press nor
	/// its release reaches [`Self::on_event`]. A button can send the game a
	/// message, for it to read from its [`Input`](crate::Input), with
	/// [`post`](crate::post) or a [`GameSender`].
	///
	/// Text is as large as its classes say, in points, and sharp on every
	/// display. All of it is in one face: see [`Self::font`].
	#[must_use]
	pub fn hud(mut self, view: impl Fn(&World) -> Element + 'static) -> Self {
		self.hud = Some(Box::new(view));
		self
	}

	/// Writes the interface in the face of a TrueType file (`.ttf`).
	///
	/// Without one it is in Skribble Noto, which has the letters of Western and
	/// Central Europe, and of West African languages such as Efik, Ibibio, Igbo,
	/// and Yoruba. A character that the face lacks is drawn as the box it has for
	/// that.
	///
	/// Bold and italic classes change nothing, and nor does a font class: the
	/// interface has one face.
	///
	/// ```no_run
	/// # use leptoskit_game::{GameApp, GameWindow};
	/// # fn open(app: GameApp, file: &[u8]) -> Result<(), leptoskit_game::Error> {
	/// GameWindow::new(app).font(file)?.run()
	/// # }
	/// ```
	///
	/// # Errors
	///
	/// [`Error::Font`] when it is no TrueType file. Fonts with cubic outlines
	/// (`.otf`) and web fonts (`.woff2`) are not.
	pub fn font(mut self, file: &[u8]) -> Result<Self, Error> {
		self.lettering = Some(Lettering::new(file)?);
		Ok(self)
	}

	/// Hands the game every window event its interface did not take, as winit
	/// reports it, before the next frame.
	///
	/// This is where keyboards, mice, and touch reach a game. It maps nothing:
	/// what a key means is for the game, or an input layer over this. A game that
	/// turns with the mouse reads its [`Pointer`] instead.
	#[must_use]
	pub fn on_event(mut self, hook: impl FnMut(&mut World, &WindowEvent) + 'static) -> Self {
		self.on_event = Some(Box::new(hook));
		self
	}

	/// Opens the window and runs the game until it closes.
	///
	/// Call it once, from the main thread: the platforms allow a window nowhere
	/// else. Warnings go to the platform's log, as in any leptoskit app.
	pub fn run(self) -> Result<(), Error> {
		leptoskit_log::install();
		let event_loop = EventLoop::new().map_err(|error| Error::Window(error.to_string()))?;
		event_loop.set_control_flow(ControlFlow::Wait);

		let mut host = Host {
			game: Running::new(self.app, now),
			title: self.title,
			size: self.size,
			present_mode: if self.vsync {
				wgpu::PresentMode::Fifo
			} else {
				wgpu::PresentMode::Immediate
			},
			hud: self
				.hud
				.map(|view| Hud::new(view, self.lettering.unwrap_or_default())),
			on_event: self.on_event,
			open: None,
			covered: false,
			escaping: false,
			failure: None,
		};
		event_loop
			.run_app(&mut host)
			.map_err(|error| Error::Window(error.to_string()))?;

		host.failure.map_or(Ok(()), Err)
	}
}

/// Time since the first call.
fn now() -> Duration {
	static START: OnceLock<Instant> = OnceLock::new();
	START.get_or_init(Instant::now).elapsed()
}

/// The window and what draws into it.
struct Open {
	window: Arc<Window>,
	presenter: Presenter,
}

struct Host {
	game: Running,
	title: String,
	size: (f64, f64),
	present_mode: wgpu::PresentMode,
	hud: Option<Hud>,
	on_event: Option<EventHook>,
	open: Option<Open>,
	/// Whether the platform says nothing of the window can be seen.
	covered: bool,
	/// Whether the Escape that let go of the pointer is still down.
	escaping: bool,
	/// What ended the game, when the player did not.
	failure: Option<Error>,
}

impl Host {
	fn open(&mut self, event_loop: &ActiveEventLoop) -> Result<(), Error> {
		let window = event_loop
			.create_window(
				Window::default_attributes()
					.with_title(&self.title)
					.with_inner_size(LogicalSize::new(self.size.0, self.size.1)),
			)
			.map_err(|error| Error::Window(error.to_string()))?;
		let window = Arc::new(window);
		let presenter = connect(&window, self.present_mode, SceneSync::scene())?;
		window.request_redraw();
		self.open = Some(Open { window, presenter });
		self.fit();
		Ok(())
	}

	/// Fits the picture and the interface to the window.
	fn fit(&mut self) {
		let Some(open) = &mut self.open else {
			return;
		};
		let size = open.window.inner_size().into();
		open.presenter.resize(size);

		if let Some(hud) = &mut self.hud {
			hud.resize(size, open.window.scale_factor() as f32);
		}
	}

	fn is_hidden(&self) -> bool {
		self.covered
			|| self.open.as_ref().is_none_or(|open| {
				let size = open.window.inner_size();
				size.width == 0 || size.height == 0 || open.window.is_minimized() == Some(true)
			})
	}

	/// Runs one frame and asks for the next.
	fn frame(&mut self, event_loop: &ActiveEventLoop) -> Result<(), Error> {
		if self.is_hidden() {
			self.game.pause();
			return Ok(());
		}

		let Some(open) = &mut self.open else {
			return Ok(());
		};
		let (hud, window) = (&mut self.hud, &open.window);
		let outcome = self
			.game
			.frame(now(), &mut open.presenter, |world, picture| {
				if let Some(hud) = hud {
					hud.draw(world, picture)?;
				}

				window.pre_present_notify();
				Ok(())
			})?;

		if self.game.world().get::<CloseWindow>().is_some() {
			event_loop.exit();
			return Ok(());
		}

		match outcome {
			Outcome::Presented(_) => open.window.request_redraw(),
			// The next frame makes up for this one.
			Outcome::Skipped => wait_to_retry(event_loop),
			// The time until the window can be seen again is not played. The
			// platform may never say when that is, so keep asking.
			Outcome::Covered => {
				self.game.pause();
				wait_to_retry(event_loop);
			}
			Outcome::SurfaceLost => {
				log::warn!(
					target: leptoskit_log::target::GPU,
					"the window's surface was lost; making another"
				);
				let window = &open.window;
				open.presenter
					.replace_surface(|instance| surface(instance, window))?;
				open.window.request_redraw();
			}
			Outcome::DeviceLost => {
				log::warn!(
					target: leptoskit_log::target::GPU,
					"the GPU was lost; drawing the game with another device"
				);

				if let Some(Open { window, presenter }) = self.open.take() {
					let presenter = connect(&window, self.present_mode, presenter.into_scene())?;
					window.request_redraw();
					self.open = Some(Open { window, presenter });
				}
			}
		}

		Ok(())
	}

	fn fail(&mut self, event_loop: &ActiveEventLoop, error: Error) {
		self.failure = Some(error);
		event_loop.exit();
	}
}

fn wait_to_retry(event_loop: &ActiveEventLoop) {
	event_loop.set_control_flow(ControlFlow::WaitUntil(Instant::now() + RETRY));
}

impl ApplicationHandler for Host {
	fn resumed(&mut self, event_loop: &ActiveEventLoop) {
		if self.open.is_none()
			&& let Err(error) = self.open(event_loop)
		{
			self.fail(event_loop, error);
		}
	}

	fn new_events(&mut self, event_loop: &ActiveEventLoop, cause: StartCause) {
		if matches!(cause, StartCause::ResumeTimeReached { .. }) {
			event_loop.set_control_flow(ControlFlow::Wait);

			if let Some(open) = &self.open {
				open.window.request_redraw();
			}
		}
	}

	fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
		match event {
			WindowEvent::RedrawRequested => {
				if let Err(error) = self.frame(event_loop) {
					self.fail(event_loop, error);
				}

				self.hold_pointer();
			}
			event => {
				if event == WindowEvent::CloseRequested {
					event_loop.exit();
				}

				self.follow(&event);
				self.hold_pointer();
			}
		}
	}

	fn device_event(&mut self, _: &ActiveEventLoop, _: DeviceId, event: DeviceEvent) {
		if let DeviceEvent::MouseMotion { delta: (x, y) } = event {
			self.pointer().moved(Vec2::new(x as f32, y as f32));
		}
	}

	fn exiting(&mut self, _: &ActiveEventLoop) {
		self.pointer().release();
		self.hold_pointer();
	}
}

impl Host {
	/// Follows the window, then offers the event to the interface and to the
	/// game, in that order.
	fn follow(&mut self, event: &WindowEvent) {
		match event {
			WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
				self.fit();
				self.pause_or_wake();
			}
			WindowEvent::Occluded(covered) => {
				self.covered = *covered;
				self.pause_or_wake();
			}
			WindowEvent::Focused(false) => {
				self.escaping = false;
				self.pointer().release();
			}
			WindowEvent::KeyboardInput { event, .. }
				if event.logical_key == Key::Named(NamedKey::Escape)
					&& self.escapes(event.state, event.repeat) =>
			{
				return;
			}
			_ => {}
		}

		let _speaking = GameSender::speaking(self.game.world());
		// Nobody can see where a pointer that is held would press.
		let is_blind = self.pointer().is_captured()
			&& matches!(
				event,
				WindowEvent::MouseInput {
					state: ElementState::Pressed,
					..
				}
			);

		if (is_blind || !self.hud.as_mut().is_some_and(|hud| hud.takes(event)))
			&& let Some(hook) = &mut self.on_event
		{
			hook(self.game.world_mut(), event);
		}
	}

	fn pointer(&mut self) -> &mut Pointer {
		self.game.world_mut().get_or_insert_default()
	}

	/// Whether Escape going down or up is the one that lets go of the pointer.
	/// The game hears of neither, nor of the repeats between them.
	fn escapes(&mut self, state: ElementState, is_repeat: bool) -> bool {
		// One that closed a menu, and is still down, is not a new one.
		if state.is_pressed() && !is_repeat && self.pointer().is_captured() {
			self.pointer().release();
			self.escaping = true;
		}

		let escapes = self.escaping;
		self.escaping &= state.is_pressed();
		escapes
	}

	/// Holds the pointer in the window, or lets go of it, as the game or the
	/// player last asked.
	fn hold_pointer(&mut self) {
		let pointer = self.game.world_mut().get_or_insert_default::<Pointer>();
		let Some(window) = self.open.as_ref().map(|open| &open.window) else {
			return;
		};

		match (pointer.is_wanted(), pointer.is_captured()) {
			// It is wanted until the window is in front.
			(true, false) if window.has_focus() => match grab(window) {
				Ok(()) => pointer.hold(),
				Err(error) => {
					log::warn!(
						target: leptoskit_log::target::RENDER,
						"the window cannot hold the mouse pointer: {error}"
					);
					pointer.let_go();
				}
			},
			(false, true) => {
				let_go(window);
				pointer.let_go();
			}
			_ => {}
		}
	}

	/// Stops the game's clock if the window can no longer be seen. The frame that
	/// would notice may not come until it can. Otherwise asks for one.
	fn pause_or_wake(&mut self) {
		if self.is_hidden() {
			self.game.pause();
		} else if let Some(open) = &self.open {
			open.window.request_redraw();
		}
	}
}

/// Holds the mouse pointer in `window`, out of sight.
fn grab(window: &Window) -> Result<(), ExternalError> {
	let size = window.inner_size();
	let middle = PhysicalPosition::new(size.width / 2, size.height / 2);
	// macOS holds it where it is, and a click there may belong to another window.
	// Wayland allows no moving it, and holds only one that is over the window.
	let _ = window.set_cursor_position(middle);
	// X11 can only keep it inside. The mouse says how it moves all the same.
	window
		.set_cursor_grab(CursorGrabMode::Locked)
		.or_else(|_| window.set_cursor_grab(CursorGrabMode::Confined))?;
	window.set_cursor_visible(false);
	Ok(())
}

fn let_go(window: &Window) {
	if let Err(error) = window.set_cursor_grab(CursorGrabMode::None) {
		log::warn!(
			target: leptoskit_log::target::RENDER,
			"the window did not let go of the mouse pointer: {error}"
		);
	}

	window.set_cursor_visible(true);
}

fn surface(
	instance: &wgpu::Instance,
	window: &Arc<Window>,
) -> Result<wgpu::Surface<'static>, Error> {
	instance
		.create_surface(Arc::clone(window))
		.map_err(|error| Error::Gpu(error.to_string()))
}

/// Presents `scene` to `window` with the process's shared device, or a new one
/// if that was lost.
fn connect(
	window: &Arc<Window>,
	present_mode: wgpu::PresentMode,
	scene: leptoskit_3d::World,
) -> Result<Presenter, Error> {
	let hub = GpuHub::global();
	let surface = surface(hub.instance(), window)?;
	let device: GpuDevice = hub
		.device(Some(&surface))
		.map_err(|error| Error::Gpu(error.to_string()))?;
	Presenter::new(
		surface,
		device,
		window.inner_size().into(),
		present_mode,
		scene,
	)
}

#[cfg(test)]
mod tests {
	use std::cell::Cell;
	use std::rc::Rc;

	use leptoskit_native::components::Button;
	use winit::event::MouseButton;

	use super::*;

	/// A host whose window has yet to open.
	fn host() -> Host {
		Host {
			game: Running::new(GameApp::new(), || Duration::ZERO),
			title: String::new(),
			size: (400.0, 300.0),
			present_mode: wgpu::PresentMode::Fifo,
			hud: None,
			on_event: None,
			open: None,
			covered: false,
			escaping: false,
			failure: None,
		}
	}

	/// No frame need follow the event, and the next one can be minutes away.
	#[test]
	fn a_window_that_is_covered_stops_the_clock_at_once() {
		let mut host = host();
		let _ = host.game.since_last(Duration::from_secs(5));
		host.follow(&WindowEvent::Occluded(true));
		assert_eq!(
			host.game.since_last(Duration::from_secs(65)),
			Duration::ZERO
		);
	}

	#[test]
	fn the_escape_that_frees_the_pointer_is_not_the_games() {
		use ElementState::Pressed;
		use ElementState::Released;

		let mut host = host();
		assert!(!host.escapes(Pressed, false));
		// The game closes its menu, and goes on.
		host.pointer().capture();
		host.pointer().hold();
		assert!(!host.escapes(Pressed, true) && !host.escapes(Released, false));
		assert!(host.pointer().is_wanted(), "it was down before");

		assert!(host.escapes(Pressed, false));
		assert!(!host.pointer().is_wanted());
		// As the window does once it has let go.
		host.pointer().let_go();
		assert!(host.escapes(Pressed, true) && host.escapes(Released, false));
		assert!(!host.escapes(Pressed, false), "the next one is the game's");
	}

	#[test]
	fn a_window_that_is_no_longer_in_front_gives_the_pointer_back() {
		let mut host = host();
		host.pointer().capture();
		host.pointer().hold();
		host.follow(&WindowEvent::Focused(false));
		assert!(!host.pointer().is_wanted());
	}

	#[test]
	fn no_control_takes_a_click_while_the_pointer_is_held() {
		let mut host = host();
		let heard = Rc::new(Cell::new(0));
		let hear = Rc::clone(&heard);
		host.on_event = Some(Box::new(move |_, _| hear.set(hear.get() + 1)));
		let play = |_: &World| Button("Play").class("w-full h-full").on_press(|| {});
		let mut hud = Hud::new(Box::new(play), Lettering::default());
		hud.resize((400, 300), 1.0);
		hud.lay_out(host.game.world());
		host.hud = Some(hud);

		let click = |host: &mut Host| {
			for state in [ElementState::Pressed, ElementState::Released] {
				host.follow(&WindowEvent::MouseInput {
					device_id: DeviceId::dummy(),
					state,
					button: MouseButton::Left,
				});
			}
			heard.take()
		};
		assert_eq!(click(&mut host), 0, "it is on the button");
		host.pointer().capture();
		host.pointer().hold();
		assert_eq!(click(&mut host), 2);
	}
}

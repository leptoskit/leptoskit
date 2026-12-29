//! A game in a desktop window: macOS, Windows, and Linux on X11 or Wayland.
//!
//! winit opens the window and says when it moves, resizes, hides, or wants a
//! frame. wgpu presents to it. The window owns nothing the game needs, so
//! losing its surface or the GPU costs a few frames and no state.

use std::sync::Arc;
use std::sync::OnceLock;
use std::time::Duration;
use std::time::Instant;

use leptoskit_3d::GpuDevice;
use leptoskit_3d::wgpu;
use leptoskit_canvas::leptoskit_gpu::GpuHub;
use leptoskit_native::Element;
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::StartCause;
use winit::event::WindowEvent;
use winit::event_loop::ActiveEventLoop;
use winit::event_loop::ControlFlow;
use winit::event_loop::EventLoop;
use winit::window::Window;
use winit::window::WindowId;

use super::Outcome;
use super::Presenter;
use super::Running;
use super::hud::Hud;
use crate::Error;
use crate::ecs::GameApp;
use crate::inbox::GameSender;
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
	#[must_use]
	pub fn hud(mut self, view: impl Fn(&World) -> Element + 'static) -> Self {
		self.hud = Some(Box::new(view));
		self
	}

	/// Hands the game every window event its interface did not take, as winit
	/// reports it, before the next frame.
	///
	/// This is where keyboards, mice, and touch reach a game. It maps nothing:
	/// what a key means is for the game, or an input layer over this.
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
			hud: self.hud.map(Hud::new),
			on_event: self.on_event,
			open: None,
			covered: false,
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
			}
			event => {
				if event == WindowEvent::CloseRequested {
					event_loop.exit();
				}

				self.follow(&event);
			}
		}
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
			_ => {}
		}

		let _speaking = GameSender::speaking(self.game.world());

		if !self.hud.as_mut().is_some_and(|hud| hud.takes(event))
			&& let Some(hook) = &mut self.on_event
		{
			hook(self.game.world_mut(), event);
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
}

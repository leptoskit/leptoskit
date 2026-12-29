//! A game in a page's `<canvas>`: WebGPU, or WebGL2 where there is none.
//!
//! The browser asks for each frame, says how many pixels the canvas covers,
//! and takes the GPU away when it needs to. Everything runs on the page's one
//! thread. The interface over the game is the page's own DOM, so nothing here
//! draws it.

use std::cell::Cell;
use std::cell::RefCell;
use std::rc::Rc;
use std::rc::Weak;
use std::time::Duration;

use leptoskit_3d::Backend;
use leptoskit_3d::GpuDevice;
use leptoskit_3d::wgpu;
use wasm_bindgen::JsCast as _;
use wasm_bindgen::JsValue;
use wasm_bindgen::closure::Closure;
use web_sys::HtmlCanvasElement;

use super::Outcome;
use super::Presenter;
use super::Running;
use crate::Error;
use crate::ecs::GameApp;
use crate::scene_sync::SceneSync;
use crate::world::World;

/// How often to ask a browser for a GPU after it took one away. Its GPU
/// process can take a moment to start again.
const RECOVERY_ATTEMPTS: u32 = 6;
/// The wait before the second attempt. Each one after it waits twice as long.
const RECOVERY_DELAY: Duration = Duration::from_millis(100);

/// What the browser calls for each animation frame, with the time in
/// milliseconds.
type Tick = Closure<dyn FnMut(f64)>;

/// Runs a [`GameApp`] in a `<canvas>`.
///
/// It draws with WebGPU, or with WebGL2 where the browser has none. The
/// simulation keeps its fixed step whatever the display's refresh rate, and
/// the picture moves smoothly between steps. The game pauses while the page is
/// hidden or the canvas has no size, and carries on where it was. Losing the
/// GPU is repaired without losing the game.
///
/// The canvas is drawn at the display's own pixels, so its size must come from
/// CSS: one sized by its `width` and `height` attributes grows as they are set.
///
/// An interface over the game is ordinary leptoskit in an element above the
/// canvas, mounted with `leptoskit::web::mount_element_to`. Pass it what it
/// shows through signals a system sets. A button can [`post`](crate::post) a
/// message for the game to read from its [`Input`](crate::Input).
///
/// ```ignore
/// let game = GameCanvas::new(app).attach(canvas).await?;
/// // The game stops when its handle goes. A page that is the game keeps it.
/// game.forget();
/// ```
pub struct GameCanvas {
	app: GameApp,
	backend: Backend,
}

impl GameCanvas {
	/// A canvas host for `app`.
	#[must_use]
	pub fn new(app: GameApp) -> Self {
		Self {
			app,
			backend: Backend::Auto,
		}
	}

	/// The graphics API to draw with: [`Backend::Auto`] for WebGPU falling back
	/// to WebGL2, [`Backend::WebGpu`], or [`Backend::Gl`] for WebGL2.
	#[must_use]
	pub const fn backend(mut self, backend: Backend) -> Self {
		self.backend = backend;
		self
	}

	/// Starts the game in `canvas`, once the browser has a GPU to draw with.
	///
	/// It fails when the browser has neither API, and the page can then say so.
	pub async fn attach(self, canvas: HtmlCanvasElement) -> Result<RunningGame, Error> {
		let page = Rc::new(Page {
			css_size: Cell::new((
				f64::from(canvas.client_width()),
				f64::from(canvas.client_height()),
			)),
			canvas,
			backend: self.backend,
			game: RefCell::new(Running::new(self.app, now)),
			presenter: RefCell::new(None),
			parked: RefCell::new(None),
			pixels: Cell::new(None),
			due: Cell::new(None),
			stopped: Cell::new(false),
			tick: RefCell::new(None),
			listeners: RefCell::new(Vec::new()),
			resizes: RefCell::new(None),
		});
		// The handle stops the game when dropped, so a failure below, or a
		// caller that gives up waiting, leaves nothing running.
		let running = RunningGame(Rc::clone(&page));
		page.listen()?;
		page.connect(SceneSync::scene(), 1).await?;
		page.wake();
		Ok(running)
	}
}

/// A game running in a canvas. Dropping it stops the game.
#[must_use = "dropping it stops the game; call `forget` to keep it for as long as the page"]
pub struct RunningGame(Rc<Page>);

impl RunningGame {
	/// Reads or changes the world between frames.
	///
	/// This is where keyboards, mice, and touch reach a game: listen for the
	/// page's own events and hand them over here. It maps nothing: what a key
	/// means is for the game, or an input layer over this.
	///
	/// # Panics
	///
	/// Panics when called from one of the game's own systems, which already
	/// have the world.
	pub fn with_world<T>(&self, action: impl FnOnce(&mut World) -> T) -> T {
		action(self.0.game.borrow_mut().world_mut())
	}

	/// The graphics API the game draws with. `None` while the browser has taken
	/// the GPU away.
	#[must_use]
	pub fn backend(&self) -> Option<wgpu::Backend> {
		self.0
			.presenter
			.borrow()
			.as_ref()
			.map(|presenter| presenter.device().backend())
	}

	/// Keeps the game running for as long as the page.
	pub fn forget(self) {
		std::mem::forget(self);
	}
}

impl Drop for RunningGame {
	fn drop(&mut self) {
		self.0.stop();
	}
}

/// Time since the page opened.
fn now() -> Duration {
	let milliseconds = web_sys::window()
		.and_then(|window| window.performance())
		.map_or(0.0, |performance| performance.now());
	Duration::from_secs_f64(milliseconds.max(0.0) / 1000.0)
}

type Handler = Closure<dyn FnMut(web_sys::Event)>;

/// An event listener, removed when dropped.
struct Listener {
	target: web_sys::EventTarget,
	name: &'static str,
	handler: Handler,
}

impl Drop for Listener {
	fn drop(&mut self) {
		// Fails only for a listener that is not there.
		let _ = self
			.target
			.remove_event_listener_with_callback(self.name, self.handler.as_ref().unchecked_ref());
	}
}

type Resizes = (web_sys::ResizeObserver, Closure<dyn FnMut(js_sys::Array)>);

/// A canvas and the game in it.
struct Page {
	canvas: HtmlCanvasElement,
	backend: Backend,
	game: RefCell<Running>,
	/// `None` while the browser has taken the GPU away.
	presenter: RefCell<Option<Presenter>>,
	/// The scene, while a lost WebGL context waits to be given back.
	parked: RefCell<Option<leptoskit_3d::World>>,
	/// The canvas's box in CSS pixels.
	css_size: Cell<(f64, f64)>,
	/// The device pixels it covers exactly, from browsers that say.
	pixels: Cell<Option<(u32, u32)>>,
	/// The animation frame the browser owes.
	due: Cell<Option<i32>>,
	stopped: Cell<bool>,
	tick: RefCell<Option<Tick>>,
	listeners: RefCell<Vec<Listener>>,
	resizes: RefCell<Option<Resizes>>,
}

impl Page {
	/// Watches the canvas and the page for everything that starts, stops, or
	/// resizes the game.
	fn listen(self: &Rc<Self>) -> Result<(), Error> {
		let page = Rc::downgrade(self);
		*self.tick.borrow_mut() = Some(Closure::new(move |time: f64| {
			if let Some(page) = page.upgrade() {
				page.due.set(None);
				page.frame(Duration::from_secs_f64(time.max(0.0) / 1000.0));
			}
		}));

		let document = web_sys::window()
			.and_then(|window| window.document())
			.ok_or_else(|| Error::Window("there is no page".to_owned()))?;
		self.on(&document, "visibilitychange", |page, _| {
			if is_hidden() {
				page.sleep();
			} else {
				page.wake();
			}
		})?;
		self.on(&self.canvas, "webglcontextlost", |page, event| {
			// Without this the browser never gives the context back.
			event.prevent_default();
			page.sleep();

			let lost = page.presenter.borrow_mut().take();
			if let Some(lost) = lost {
				*page.parked.borrow_mut() = Some(lost.into_scene());
			}
		})?;
		self.on(&self.canvas, "webglcontextrestored", |page, _| {
			let parked = page.parked.borrow_mut().take();
			if let Some(scene) = parked {
				page.recover(scene);
			}
		})?;
		self.watch_size()
	}

	fn on(
		self: &Rc<Self>,
		target: &web_sys::EventTarget,
		name: &'static str,
		action: impl Fn(&Rc<Self>, &web_sys::Event) + 'static,
	) -> Result<(), Error> {
		let page = Rc::downgrade(self);
		let handler = Handler::new(move |event: web_sys::Event| {
			if let Some(page) = page.upgrade() {
				action(&page, &event);
			}
		});
		target
			.add_event_listener_with_callback(name, handler.as_ref().unchecked_ref())
			.map_err(|error| Error::Window(describe(&error)))?;
		self.listeners.borrow_mut().push(Listener {
			target: target.clone(),
			name,
			handler,
		});
		Ok(())
	}

	/// Follows the canvas's size, to the device pixel where the browser says.
	fn watch_size(self: &Rc<Self>) -> Result<(), Error> {
		let exact = reports_device_pixels();
		let page: Weak<Self> = Rc::downgrade(self);
		let resized = Closure::<dyn FnMut(js_sys::Array)>::new(move |entries: js_sys::Array| {
			let Some(page) = page.upgrade() else {
				return;
			};
			let Ok(entry) = entries
				.get(entries.length().saturating_sub(1))
				.dyn_into::<web_sys::ResizeObserverEntry>()
			else {
				return;
			};
			let rect = entry.content_rect();
			page.css_size.set((rect.width(), rect.height()));

			if exact
				&& let Ok(size) = entry
					.device_pixel_content_box_size()
					.get(0)
					.dyn_into::<web_sys::ResizeObserverSize>()
			{
				page.pixels
					.set(Some((size.inline_size() as u32, size.block_size() as u32)));
			}

			page.wake();
		});
		let observer = web_sys::ResizeObserver::new(resized.as_ref().unchecked_ref())
			.map_err(|error| Error::Window(describe(&error)))?;

		if exact {
			let options = web_sys::ResizeObserverOptions::new();
			options.set_box(web_sys::ResizeObserverBoxOptions::DevicePixelContentBox);
			observer.observe_with_options(&self.canvas, &options);
		} else {
			observer.observe(&self.canvas);
		}

		*self.resizes.borrow_mut() = Some((observer, resized));
		Ok(())
	}

	/// How many device pixels the canvas covers.
	fn size(&self) -> (u32, u32) {
		self.pixels.get().unwrap_or_else(|| {
			let ratio = web_sys::window().map_or(1.0, |window| window.device_pixel_ratio());
			let (width, height) = self.css_size.get();
			(
				(width * ratio).round() as u32,
				(height * ratio).round() as u32,
			)
		})
	}

	/// Finds a GPU and starts drawing `scene` with it, asking `attempts` times.
	async fn connect(&self, scene: leptoskit_3d::World, attempts: u32) -> Result<(), Error> {
		let mut attempt = 1;
		let (surface, device) = loop {
			match self.find_gpu().await {
				Ok(found) => break found,
				Err(error) if attempt >= attempts => return Err(error),
				Err(_) => wait(RECOVERY_DELAY * 2_u32.pow(attempt - 1)).await,
			}

			attempt += 1;
		};
		let presenter =
			Presenter::new(surface, device, self.size(), wgpu::PresentMode::Fifo, scene)?;
		*self.presenter.borrow_mut() = Some(presenter);
		Ok(())
	}

	async fn find_gpu(&self) -> Result<(wgpu::Surface<'static>, GpuDevice), Error> {
		let instance = GpuDevice::instance(self.backend).await;
		let surface = instance
			.create_surface(wgpu::SurfaceTarget::Canvas(self.canvas.clone()))
			.map_err(|error| Error::Gpu(error.to_string()))?;
		let device = GpuDevice::request_on(instance, Some(&surface))
			.await
			.map_err(|error| Error::Gpu(error.to_string()))?;
		Ok((surface, device))
	}

	/// Draws `scene` with another GPU after the last one was lost.
	fn recover(self: &Rc<Self>, scene: leptoskit_3d::World) {
		log::warn!(
			target: leptoskit_log::target::GPU,
			"the browser took the GPU away; asking for another"
		);
		let page = Rc::clone(self);
		wasm_bindgen_futures::spawn_local(async move {
			match page.connect(scene, RECOVERY_ATTEMPTS).await {
				Ok(()) => page.wake(),
				Err(error) => page.fail(&error),
			}
		});
	}

	/// Asks the browser for a frame, unless one is due or there is nothing to
	/// draw or nobody to see it.
	fn wake(&self) {
		if self.stopped.get()
			|| self.due.get().is_some()
			|| is_hidden()
			|| self.presenter.borrow().is_none()
		{
			return;
		}

		if let (Some(window), Some(tick)) = (web_sys::window(), &*self.tick.borrow())
			&& let Ok(due) = window.request_animation_frame(tick.as_ref().unchecked_ref())
		{
			self.due.set(Some(due));
		}
	}

	/// Stops the frames and the game's clock until [`Self::wake`].
	fn sleep(&self) {
		if let Some(due) = self.due.take()
			&& let Some(window) = web_sys::window()
		{
			let _ = window.cancel_animation_frame(due);
		}

		self.game.borrow_mut().pause();
	}

	/// Runs one frame and asks for the next.
	fn frame(self: &Rc<Self>, now: Duration) {
		let size = self.size();

		// The size observer wakes the game when the canvas has a size again.
		if size.0 == 0 || size.1 == 0 {
			self.game.borrow_mut().pause();
			return;
		}

		let outcome = {
			let mut presenter = self.presenter.borrow_mut();
			let Some(presenter) = presenter.as_mut() else {
				return;
			};

			// The event that says so comes later, and WebGL calls made until
			// then fail in ways wgpu does not expect.
			if presenter.device().backend() == wgpu::Backend::Gl && self.webgl_is_lost() {
				return;
			}

			presenter.resize(size);
			self.game.borrow_mut().frame(now, presenter, |_, _| Ok(()))
		};

		match outcome {
			Ok(Outcome::Presented(_) | Outcome::Skipped) => self.wake(),
			// A canvas has one surface for each device, so both need another.
			Ok(Outcome::SurfaceLost | Outcome::DeviceLost) => {
				self.sleep();
				let lost = self.presenter.borrow_mut().take();
				if let Some(lost) = lost {
					self.recover(lost.into_scene());
				}
			}
			Err(error) => self.fail(&error),
		}
	}

	fn webgl_is_lost(&self) -> bool {
		self.canvas
			.get_context("webgl2")
			.ok()
			.flatten()
			.and_then(|context| context.dyn_into::<web_sys::WebGl2RenderingContext>().ok())
			.is_some_and(|context| context.is_context_lost())
	}

	/// Stops for good, saying why where a developer will look.
	fn fail(&self, error: &Error) {
		web_sys::console::error_1(&format!("leptoskit_game: {error}").into());
		self.stop();
	}

	fn stop(&self) {
		self.stopped.set(true);

		if let Some(due) = self.due.take()
			&& let Some(window) = web_sys::window()
		{
			let _ = window.cancel_animation_frame(due);
		}

		if let Some((observer, _)) = self.resizes.borrow_mut().take() {
			observer.disconnect();
		}

		self.listeners.borrow_mut().clear();
	}
}

/// Whether nobody can see the page.
fn is_hidden() -> bool {
	web_sys::window()
		.and_then(|window| window.document())
		.is_some_and(|document| document.hidden())
}

/// Whether the browser says how many device pixels an element covers. Safari
/// does not, and rounding CSS pixels can be one out.
fn reports_device_pixels() -> bool {
	let entry = js_sys::Reflect::get(&js_sys::global(), &"ResizeObserverEntry".into())
		.and_then(|entry| js_sys::Reflect::get(&entry, &"prototype".into()));
	entry.is_ok_and(|entry| {
		js_sys::Reflect::has(&entry, &"devicePixelContentBoxSize".into()).unwrap_or(false)
	})
}

async fn wait(delay: Duration) {
	let promise = js_sys::Promise::new(&mut |resolve, _| {
		if let Some(window) = web_sys::window() {
			let _ = window.set_timeout_with_callback_and_timeout_and_arguments_0(
				&resolve,
				i32::try_from(delay.as_millis()).unwrap_or(i32::MAX),
			);
		}
	});
	let _ = wasm_bindgen_futures::JsFuture::from(promise).await;
}

fn describe(error: &JsValue) -> String {
	format!("{error:?}")
}

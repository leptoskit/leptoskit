//! GTK startup and event delivery. Application screens live in __NAME___app.

#[cfg(target_os = "linux")]
mod runtime;

#[cfg(target_os = "linux")]
mod generated {
	include!(concat!(
		env!("CARGO_MANIFEST_DIR"),
		"/../.leptoskit/linux/registrant.rs"
	));
}

#[cfg(target_os = "linux")]
mod application {
	#[cfg(feature = "rive")]
	use std::cell::Cell;
	use std::cell::RefCell;
	use std::rc::Rc;
	use std::rc::Weak;
	use std::time::Duration;

	use leptoskit::gtk::GtkBackend;
	use leptoskit::gtk::gtk;
	use leptoskit::gtk::gtk::prelude::*;
	use leptoskit::native::EventOutcome;
	use leptoskit::native::NativeEvent;
	#[cfg(feature = "rive")]
	use leptoskit::native::RiveEnvironment;
	use leptoskit::wasm::WasmHost;
	use leptoskit_bridge_ffi::app::Frame;
	use leptoskit_bridge_ffi::app::PluginHost;

	use super::runtime;

	type Host = Rc<RefCell<WasmHost<GtkBackend>>>;
	type Plugins = Rc<RefCell<PluginHost>>;
	type Failure = Rc<RefCell<Option<Box<dyn std::error::Error>>>>;
	const INITIAL_WIDTH: i32 = 800;
	const INITIAL_HEIGHT: i32 = 600;
	/// How often a development or CodePush session polls for a replacement guest.
	#[cfg(any(feature = "dev-reload", feature = "codepush"))]
	const RELOAD_POLL: std::time::Duration = std::time::Duration::from_millis(100);

	/// Boots the GTK 4 host, loading the active CodePush bundle when enabled
	/// and rolling back to the embedded guest if startup fails.
	pub(super) fn run() -> runtime::AppResult<()> {
		gtk::init()?;
		let (codepush, wasm, mut host) = open_initial_host()?;

		if let Err(error) = host.enable_timers() {
			eprintln!("leptoskit: timers unavailable: {error}");
		}

		super::generated::configure(&mut host);
		let mut plugins = PluginHost::new(wake_from_plugin);
		super::generated::plugins(&mut plugins, &mut host)?;
		plugins.enable_frames(&mut host)?;

		if let Some(settings) = gtk::Settings::default() {
			host.set_text_scale(leptoskit::gtk::text_scale(&settings));
		}

		start_or_rollback(&mut host, &mut plugins, codepush.as_ref())?;

		#[cfg(feature = "codepush")]
		if let Some(session) = codepush.as_ref() {
			session.confirm_initial();
		}

		let host = Rc::new(RefCell::new(host));
		let plugins = Rc::new(RefCell::new(plugins));
		let failure = Rc::new(RefCell::new(None));
		let window = host.borrow().surface().backend().create_window(
			super::generated::DISPLAY_NAME,
			INITIAL_WIDTH,
			INITIAL_HEIGHT,
		);
		let frames = Rc::new(RiveFrames {
			#[cfg(feature = "rive")]
			host: Rc::downgrade(&host),
			#[cfg(feature = "rive")]
			window: window.downgrade(),
			#[cfg(feature = "rive")]
			failure: Rc::clone(&failure),
			#[cfg(feature = "rive")]
			callback: RefCell::new(None),
			#[cfg(feature = "rive")]
			previous: Cell::new(None),
			#[cfg(feature = "rive")]
			deadline: Cell::new(0),
		});
		let wake = Rc::new(GuestWake {
			host: Rc::downgrade(&host),
			plugins: Rc::downgrade(&plugins),
			window: window.downgrade(),
			failure: Rc::clone(&failure),
			source: RefCell::new(None),
			frame: RefCell::new(None),
		});
		PLUGIN_WAKE.with(|plugin_wake| plugin_wake.replace(Rc::downgrade(&wake)));
		install_events(&host, &window, &failure, &frames, &wake);

		install_viewport(&host, &window, &frames, &wake);
		let (settings, motion_listener, dark_listener) =
			install_rive_environment(&host, &window, &frames);
		let text_listener = install_text_scale(&host, &settings, &frames, &wake);
		install_development(&host, &plugins, &wasm, &frames, &wake);
		#[cfg(feature = "codepush")]
		if let Some(session) = codepush {
			install_codepush(&host, &plugins, session, &frames, &wake);
		}

		wake.arm();
		frames.request();
		leptoskit::gtk::run_application();
		frames.stop();
		wake.stop();
		settings.disconnect(motion_listener);
		settings.disconnect(dark_listener);
		settings.disconnect(text_listener);

		if let Some(error) = failure.take() {
			return Err(error);
		}

		Ok(())
	}

	#[cfg(feature = "codepush")]
	type InitialSession = Option<runtime::codepush::Session>;
	#[cfg(not(feature = "codepush"))]
	type InitialSession = Option<()>;

	fn open_initial_host() -> runtime::AppResult<(InitialSession, Vec<u8>, WasmHost<GtkBackend>)> {
		#[cfg(feature = "codepush")]
		let (codepush, wasm) =
			match runtime::codepush::Session::open("linux", super::generated::APPLICATION_ID) {
				Ok(Some((session, wasm))) => (Some(session), wasm),
				Ok(None) => (None, runtime::guest("linux")?),
				Err(error) => {
					eprintln!("leptoskit codepush: falling back to embedded guest: {error}");
					(None, runtime::guest("linux")?)
				}
			};
		#[cfg(not(feature = "codepush"))]
		let (codepush, wasm): (InitialSession, Vec<u8>) = (None, runtime::guest("linux")?);

		let host = match runtime::host(GtkBackend::new(), &wasm) {
			Ok(host) => host,
			#[cfg(feature = "codepush")]
			Err(error) if codepush.is_some() => {
				eprintln!("leptoskit codepush: candidate failed to load, rolling back: {error}");
				let fallback = codepush
					.as_ref()
					.expect("checked")
					.reject_initial_and_fallback()?;
				runtime::host(GtkBackend::new(), &fallback)?
			}
			Err(error) => return Err(error),
		};

		Ok((codepush, wasm, host))
	}

	fn start_or_rollback(
		host: &mut WasmHost<GtkBackend>,
		plugins: &mut PluginHost,
		#[cfg(feature = "codepush")] codepush: Option<&runtime::codepush::Session>,
		#[cfg(not(feature = "codepush"))] _codepush: Option<&()>,
	) -> runtime::AppResult<()> {
		let Err(error) = host.start(INITIAL_WIDTH as f32, INITIAL_HEIGHT as f32) else {
			return Ok(());
		};

		#[cfg(feature = "codepush")]
		if let Some(session) = codepush {
			eprintln!("leptoskit codepush: candidate failed to start, rolling back: {error}");
			let fallback = session.reject_initial_and_fallback()?;
			return reload(host, plugins, &fallback);
		}

		let _ = plugins;
		Err(error.into())
	}

	fn install_events(
		host: &Host,
		window: &gtk::Window,
		failure: &Failure,
		frames: &Rc<RiveFrames>,
		wake: &Rc<GuestWake>,
	) {
		let weak = Rc::downgrade(host);
		let weak_window = window.downgrade();
		let event_failure = Rc::clone(failure);
		let frames = Rc::clone(frames);
		let wake = Rc::clone(wake);
		let deliver = Rc::new(move |node, event: &NativeEvent| {
			let Some(host) = weak.upgrade().filter(|_| event_failure.borrow().is_none()) else {
				return EventOutcome::Unhandled;
			};
			let result = host.borrow_mut().dispatch(node, event);

			match result {
				Ok(outcome) => {
					frames.request();
					wake.arm();

					outcome
				}
				Err(error) => {
					event_failure.replace(Some(error.into()));
					close_window(&weak_window);

					EventOutcome::Unhandled
				}
			}
		});
		let events = Rc::clone(&deliver);
		let host = host.borrow();
		let backend = host.surface().backend();
		backend.set_event_listener(move |node, event| {
			events(node, &event);
		});
		backend.set_key_listener(move |node, key| deliver(node, &NativeEvent::Key(key.clone())));
	}

	fn close_window(window: &gtk::glib::WeakRef<gtk::Window>) {
		if let Some(window) = window.upgrade() {
			window.close();
		}
	}

	/// Swaps in verified background CodePush updates in place without
	/// restarting the window, confirming and cleaning up superseded releases.
	#[cfg(feature = "codepush")]
	fn install_codepush(
		host: &Host,
		plugins: &Plugins,
		session: runtime::codepush::Session,
		frames: &Rc<RiveFrames>,
		wake: &Rc<GuestWake>,
	) {
		let updates = session.spawn_background_sync();
		let weak = Rc::downgrade(host);
		let plugins = Rc::downgrade(plugins);
		let frames = Rc::downgrade(frames);
		let wake = Rc::downgrade(wake);
		gtk::glib::timeout_add_local(RELOAD_POLL, move || {
			let (Some(host), Some(plugins), Some(frames)) =
				(weak.upgrade(), plugins.upgrade(), frames.upgrade())
			else {
				return gtk::glib::ControlFlow::Break;
			};

			match updates.try_recv() {
				Ok(update) => {
					apply_codepush_update(&host, &plugins, &session, &frames, &wake, update);

					gtk::glib::ControlFlow::Break
				}
				Err(std::sync::mpsc::TryRecvError::Empty) => gtk::glib::ControlFlow::Continue,
				Err(std::sync::mpsc::TryRecvError::Disconnected) => gtk::glib::ControlFlow::Break,
			}
		});
	}

	#[cfg(feature = "codepush")]
	fn apply_codepush_update(
		host: &Host,
		plugins: &Plugins,
		session: &runtime::codepush::Session,
		frames: &Rc<RiveFrames>,
		wake: &std::rc::Weak<GuestWake>,
		update: runtime::codepush::InAppUpdate,
	) {
		let result = reload(
			&mut host.borrow_mut(),
			&mut plugins.borrow_mut(),
			&update.wasm,
		);

		if let Err(error) = result {
			eprintln!("leptoskit codepush: in-app refresh failed: {error}");
			session.reject_update(&update.receipt);
			return;
		}

		session.confirm_update(&update.receipt);
		eprintln!(
			"leptoskit codepush: hot-refreshed to {} ({})",
			update.version, update.build
		);
		frames.stop();
		frames.request();

		if let Some(wake) = wake.upgrade() {
			wake.arm();
		}
	}

	/// Swaps in each guest `leptoskit dev` rebuilds, when it launched this
	/// debug build. The window and its unchanged widgets stay as they are.
	#[cfg(feature = "dev-reload")]
	fn install_development(
		host: &Host,
		plugins: &Plugins,
		running: &[u8],
		frames: &Rc<RiveFrames>,
		wake: &Rc<GuestWake>,
	) {
		let Some(guests) = leptoskit::codepush::dev::follow_environment(running) else {
			return;
		};
		let weak = Rc::downgrade(host);
		let plugins = Rc::downgrade(plugins);
		let frames = Rc::downgrade(frames);
		let wake = Rc::downgrade(wake);
		gtk::glib::timeout_add_local(RELOAD_POLL, move || {
			let (Some(host), Some(plugins), Some(frames)) =
				(weak.upgrade(), plugins.upgrade(), frames.upgrade())
			else {
				return gtk::glib::ControlFlow::Break;
			};

			if let Some(wasm) = guests.try_iter().last() {
				let result = reload(&mut host.borrow_mut(), &mut plugins.borrow_mut(), &wasm);
				if let Err(error) = result {
					eprintln!("leptoskit dev: {error}");
				} else {
					frames.stop();
					frames.request();
					if let Some(wake) = wake.upgrade() {
						wake.arm();
					}
				}
			}

			gtk::glib::ControlFlow::Continue
		});
	}

	#[cfg(not(feature = "dev-reload"))]
	fn install_development(
		_host: &Host,
		_plugins: &Plugins,
		_running: &[u8],
		_frames: &Rc<RiveFrames>,
		_wake: &Rc<GuestWake>,
	) {
	}

	/// A guest that fails to load leaves the running one, and its plugins,
	/// as they were.
	#[cfg(any(feature = "dev-reload", feature = "codepush"))]
	fn reload(
		host: &mut WasmHost<GtkBackend>,
		plugins: &mut PluginHost,
		wasm: &[u8],
	) -> runtime::AppResult<()> {
		host.replace_guest(wasm)?;
		// Calls the old guest made answer no one now.
		plugins.reset();
		super::generated::configure(host);
		super::generated::plugins(plugins, host)?;
		plugins.enable_frames(host)?;
		let viewport = host.surface().viewport();
		host.start(viewport.width, viewport.height)?;
		host.pump_timers()?;
		Ok(())
	}

	fn install_viewport(
		host: &Host,
		window: &gtk::Window,
		frames: &Rc<RiveFrames>,
		wake: &Rc<GuestWake>,
	) {
		let weak = Rc::downgrade(host);
		let resized = Rc::clone(frames);
		let resize_wake = Rc::clone(wake);
		host.borrow()
			.surface()
			.backend()
			.set_resize_listener(move |width, height| {
				if let Some(host) = weak.upgrade() {
					host.borrow_mut().set_viewport(width, height);
					resized.request();
					resize_wake.arm();
				}
			});
		let weak = Rc::downgrade(host);
		let frames = Rc::clone(frames);
		let scale_wake = Rc::clone(wake);
		window.connect_scale_factor_notify(move |_| {
			if let Some(host) = weak.upgrade() {
				host.borrow_mut().refresh_text_measurer();
				frames.request();
				scale_wake.arm();
			}
		});
	}

	thread_local! {
		/// The wake a plugin's reply runs on the GTK thread.
		static PLUGIN_WAKE: RefCell<Weak<GuestWake>> = const { RefCell::new(Weak::new()) };
	}

	/// Runs on worker and runtime threads when a plugin's reply is ready, and
	/// asks the GTK thread to deliver it. The idle source runs from the main
	/// loop, never inside a borrow of the host.
	fn wake_from_plugin() {
		gtk::glib::idle_add_once(|| {
			let wake = PLUGIN_WAKE.with(|wake| wake.borrow().upgrade());

			if let Some(wake) = wake {
				wake.arm();
			}
		});
	}

	/// Lets the guest read due timers and plugin replies, then keeps one GTK
	/// timeout at the guest timer's next deadline. It is rearmed only while a
	/// timer waits, so an idle app has no timer source at all. While the
	/// guest waits for a display frame, the window's frame clock resolves
	/// the wait on each frame, so what the guest renders lands on that frame.
	struct GuestWake {
		host: Weak<RefCell<WasmHost<GtkBackend>>>,
		plugins: Weak<RefCell<PluginHost>>,
		window: gtk::glib::WeakRef<gtk::Window>,
		failure: Failure,
		source: RefCell<Option<gtk::glib::SourceId>>,
		frame: RefCell<Option<gtk::TickCallbackId>>,
	}

	impl GuestWake {
		fn stop(&self) {
			self.stop_timer();

			if let Some(frame) = self.frame.take() {
				frame.remove();
			}
		}

		fn stop_timer(&self) {
			if let Some(source) = self.source.take() {
				source.remove();
			}
		}

		/// Starts the frame callback when the guest waits for a frame and
		/// none runs yet.
		fn request_frame(self: &Rc<Self>) {
			if self.frame.borrow().is_some() {
				return;
			}

			let (Some(plugins), Some(window)) = (self.plugins.upgrade(), self.window.upgrade())
			else {
				return;
			};

			if !plugins.borrow().wants_frame() {
				return;
			}

			let weak = Rc::downgrade(self);
			let frame = window.add_tick_callback(move |_, clock| {
				let Some(owner) = weak.upgrade() else {
					return gtk::glib::ControlFlow::Break;
				};

				if owner.deliver_frame(clock) {
					gtk::glib::ControlFlow::Continue
				} else {
					// Returning Break removes the callback.
					owner.frame.borrow_mut().take();
					gtk::glib::ControlFlow::Break
				}
			});
			self.frame.replace(Some(frame));
		}

		/// Resolves the guest's frame waits with this frame. Returns whether
		/// it waits for another.
		fn deliver_frame(self: &Rc<Self>, clock: &gtk::gdk::FrameClock) -> bool {
			let (Some(host), Some(plugins)) = (self.host.upgrade(), self.plugins.upgrade()) else {
				return false;
			};
			// Microseconds on the monotonic clock.
			let now = clock.frame_time();
			let (period, _) = clock.refresh_info(now);
			let frame = Frame {
				timestamp_ns: u64::try_from(now).unwrap_or(0).saturating_mul(1_000),
				period_ns: u64::try_from(period).unwrap_or(0).saturating_mul(1_000),
			};
			let result = plugins.borrow_mut().frame(&mut host.borrow_mut(), frame);

			if let Err(error) = result {
				self.failure.replace(Some(error.into()));
				close_window(&self.window);

				return false;
			}

			// The guest may have set a timer while it ran.
			self.arm();
			plugins.borrow().wants_frame()
		}

		fn arm(self: &Rc<Self>) {
			self.stop_timer();

			let Some(host) = self.host.upgrade() else {
				return;
			};
			let mut result = host.borrow_mut().pump_timers().map(|_| ());

			if let (Ok(()), Some(plugins)) = (&result, self.plugins.upgrade()) {
				result = plugins.borrow_mut().pump(&mut host.borrow_mut());
			}

			if let Err(error) = result {
				self.failure.replace(Some(error.into()));
				close_window(&self.window);

				return;
			}

			self.request_frame();

			let Some(deadline) = host.borrow().next_timer_deadline() else {
				return;
			};
			let delay = deadline.max(Duration::from_millis(1));
			let weak = Rc::downgrade(self);
			let source = gtk::glib::timeout_add_local_once(delay, move || {
				let Some(owner) = weak.upgrade() else {
					return;
				};
				owner.source.borrow_mut().take();
				owner.arm();
			});
			self.source.replace(Some(source));
		}
	}

	/// The GTK frame clock drives visible scenes, with no polling source while
	/// idle.
	struct RiveFrames {
		#[cfg(feature = "rive")]
		host: Weak<RefCell<WasmHost<GtkBackend>>>,
		#[cfg(feature = "rive")]
		window: gtk::glib::WeakRef<gtk::Window>,
		#[cfg(feature = "rive")]
		failure: Failure,
		#[cfg(feature = "rive")]
		callback: RefCell<Option<gtk::TickCallbackId>>,
		#[cfg(feature = "rive")]
		previous: Cell<Option<i64>>,
		#[cfg(feature = "rive")]
		deadline: Cell<i64>,
	}

	impl RiveFrames {
		#[cfg(feature = "rive")]
		fn stop(&self) {
			if let Some(callback) = self.callback.take() {
				callback.remove();
			}

			self.previous.set(None);
			self.deadline.set(0);
		}

		#[cfg(not(feature = "rive"))]
		fn stop(&self) {
			let _ = self;
		}

		#[cfg(feature = "rive")]
		fn request(self: &Rc<Self>) {
			let Some(window) = self.window.upgrade() else {
				self.stop();

				return;
			};

			if !window.is_mapped() || !window.is_active() || self.failure.borrow().is_some() {
				self.stop();

				return;
			}

			if self.callback.borrow().is_some() {
				return;
			}

			let Some(host) = self.host.upgrade() else {
				return;
			};

			if !host.borrow().has_rive_players() {
				return;
			}

			let weak = Rc::downgrade(self);
			let callback = window.add_tick_callback(move |window, clock| {
				let Some(owner) = weak.upgrade() else {
					return gtk::glib::ControlFlow::Break;
				};
				let Some(host) = owner.host.upgrade() else {
					return gtk::glib::ControlFlow::Break;
				};
				let now = clock.frame_time();
				// High-refresh displays still rasterize at most 60
				// frames/second.
				if now + 500 < owner.deadline.get() {
					return gtk::glib::ControlFlow::Continue;
				}
				owner.deadline.set(if owner.deadline.get() == 0 {
					now + 16_667
				} else {
					(owner.deadline.get() + 16_667).max(now + 1_000)
				});

				let elapsed = owner
					.previous
					.replace(Some(now))
					.map_or(Duration::ZERO, |last| {
						Duration::from_micros(now.saturating_sub(last).max(0) as u64)
					});
				let result = host.borrow_mut().tick_rive(
					elapsed,
					RiveEnvironment {
						scale: window.scale_factor() as f32,
						active: window.is_mapped() && window.is_active(),
						reduced_motion: !window.settings().is_gtk_enable_animations(),
					},
				);
				match result {
					Ok(true) => gtk::glib::ControlFlow::Continue,
					result => {
						owner.callback.take();
						owner.previous.set(None);
						owner.deadline.set(0);
						if let Err(error) = result {
							owner.failure.replace(Some(error.into()));
							window.close();
						}

						gtk::glib::ControlFlow::Break
					}
				}
			});
			self.callback.replace(Some(callback));
		}

		#[cfg(not(feature = "rive"))]
		fn request(self: &Rc<Self>) {
			let _ = self;
		}
	}

	fn is_dark_theme(settings: &gtk::Settings) -> bool {
		settings.is_gtk_application_prefer_dark_theme()
			|| settings
				.gtk_theme_name()
				.is_some_and(|name| name.to_ascii_lowercase().ends_with("-dark"))
	}

	/// Follows the text size in the desktop's settings while the app runs.
	fn install_text_scale(
		host: &Host,
		settings: &gtk::Settings,
		frames: &Rc<RiveFrames>,
		wake: &Rc<GuestWake>,
	) -> gtk::glib::SignalHandlerId {
		let weak = Rc::downgrade(host);
		let frames = Rc::clone(frames);
		let wake = Rc::clone(wake);
		settings.connect_gtk_xft_dpi_notify(move |settings| {
			if let Some(host) = weak.upgrade() {
				host.borrow_mut()
					.set_text_scale(leptoskit::gtk::text_scale(settings));
				frames.request();
				wake.arm();
			}
		})
	}

	fn install_rive_environment(
		host: &Host,
		window: &gtk::Window,
		frames: &Rc<RiveFrames>,
	) -> (
		gtk::Settings,
		gtk::glib::SignalHandlerId,
		gtk::glib::SignalHandlerId,
	) {
		let owner = Rc::clone(frames);
		window.connect_is_active_notify(move |_| owner.request());
		let owner = Rc::clone(frames);
		window.connect_map(move |_| owner.request());
		let owner = Rc::clone(frames);
		window.connect_unmap(move |_| owner.stop());
		let owner = Rc::downgrade(frames);
		let settings = window.settings();
		host.borrow_mut().set_dark_mode(is_dark_theme(&settings));

		let listener = settings.connect_gtk_enable_animations_notify(move |_| {
			if let Some(owner) = owner.upgrade() {
				owner.request();
			}
		});
		let weak_host = Rc::downgrade(host);
		let dark_listener = settings.connect_gtk_theme_name_notify(move |settings| {
			if let Some(host) = weak_host.upgrade() {
				host.borrow_mut().set_dark_mode(is_dark_theme(settings));
			}
		});
		(settings, listener, dark_listener)
	}
}

#[cfg(target_os = "linux")]
fn main() -> runtime::AppResult<()> {
	application::run().inspect_err(|error| {
		leptoskit::gtk::show_stopped(generated::DISPLAY_NAME, &error.to_string());
	})
}

#[cfg(not(target_os = "linux"))]
fn main() {
	eprintln!("build the Linux runner on Linux with `leptoskit build --platform linux`");
	std::process::exit(1);
}

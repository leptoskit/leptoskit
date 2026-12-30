//! Win32 startup and event delivery. Application screens live in __NAME___app.

#[cfg(target_os = "windows")]
mod runtime;

#[cfg(target_os = "windows")]
mod generated {
	include!(concat!(
		env!("CARGO_MANIFEST_DIR"),
		"/../.leptoskit/windows/registrant.rs"
	));
}

#[cfg(target_os = "windows")]
mod application {
	use std::cell::Cell;
	use std::cell::RefCell;
	use std::rc::Rc;
	use std::sync::atomic::AtomicBool;
	use std::sync::atomic::Ordering;
	use std::time::Duration;
	use std::time::Instant;

	use leptoskit::native::EventOutcome;
	use leptoskit::native::NativeEvent;
	#[cfg(feature = "rive")]
	use leptoskit::native::RiveEnvironment;
	use leptoskit::wasm::WasmHost;
	use leptoskit::windows::WindowsBackend;
	use leptoskit::windows::WindowsWindow;
	use leptoskit::yoga::NodeId;
	use leptoskit_bridge_ffi::app::Frame;
	use leptoskit_bridge_ffi::app::PluginHost;

	use super::runtime;

	type Host = Rc<RefCell<WasmHost<WindowsBackend>>>;
	type Plugins = Rc<RefCell<PluginHost>>;
	type Mounted = Rc<Cell<Option<NodeId>>>;
	type Failure = Rc<RefCell<Option<Box<dyn std::error::Error>>>>;
	const INITIAL_WIDTH: i32 = 800;
	const INITIAL_HEIGHT: i32 = 600;
	const FRAME_PERIOD_NS: u64 = 1_000_000_000 / 60;
	/// How often a development or CodePush session checks for a replacement guest.
	#[cfg(any(feature = "dev-reload", feature = "codepush"))]
	const RELOAD_POLL: Duration = Duration::from_millis(100);
	/// Maximum wait while an off-thread worker or async plugin call is in flight.
	const PLUGIN_POLL: Duration = Duration::from_millis(8);

	static PLUGIN_READY: AtomicBool = AtomicBool::new(false);

	fn wake_from_plugin() {
		PLUGIN_READY.store(true, Ordering::Release);
	}

	/// Boots the Windows host, loading the active CodePush bundle when enabled
	/// and rolling back to the embedded guest if startup fails.
	pub(super) fn run() -> runtime::AppResult<()> {
		let window = Rc::new(WindowsWindow::new(
			super::generated::DISPLAY_NAME,
			INITIAL_WIDTH,
			INITIAL_HEIGHT,
		)?);
		let (codepush, wasm, mut app) = open_initial_host(&window)?;

		if let Err(error) = app.enable_timers() {
			eprintln!("leptoskit: timers unavailable: {error}");
		}

		super::generated::configure(&mut app);
		let mut plugins = PluginHost::new(wake_from_plugin);
		super::generated::plugins(&mut plugins, &mut app)?;
		plugins.enable_frames(&mut app)?;
		app.set_dark_mode(WindowsWindow::is_dark_mode());
		app.set_text_scale(WindowsWindow::text_scale());
		start_or_rollback(&mut app, &mut plugins, &window, codepush.as_ref())?;
		plugins.pump(&mut app)?;

		let root = app
			.surface()
			.root()
			.ok_or("the application committed no root")?;
		window.mount(app.surface().backend(), root)?;

		#[cfg(feature = "codepush")]
		let codepush_updates = codepush.as_ref().map(|session| {
			session.confirm_initial();
			session.spawn_background_sync()
		});

		let mounted = Rc::new(Cell::new(Some(root)));
		let host = Rc::new(RefCell::new(app));
		let plugins = Rc::new(RefCell::new(plugins));
		let failure = Rc::new(RefCell::new(None));
		install_events(&host, &plugins, &window, &mounted, &failure);
		install_viewport(&host, &plugins, &window, &mounted, &failure);
		#[cfg(feature = "dev-reload")]
		let guests = leptoskit::codepush::dev::follow_environment(&wasm);
		#[cfg(not(feature = "dev-reload"))]
		let guests: Option<std::sync::mpsc::Receiver<Vec<u8>>> = None;
		let _ = &wasm;
		window.show();
		run_frames(
			&host,
			&plugins,
			&window,
			&mounted,
			guests.as_ref(),
			#[cfg(feature = "codepush")]
			codepush.as_ref().zip(codepush_updates.as_ref()),
		)?;

		if let Some(error) = failure.take() {
			return Err(error);
		}

		Ok(())
	}

	#[cfg(feature = "codepush")]
	type InitialSession = Option<runtime::codepush::Session>;
	#[cfg(not(feature = "codepush"))]
	type InitialSession = Option<()>;

	fn open_initial_host(
		window: &WindowsWindow,
	) -> runtime::AppResult<(InitialSession, Vec<u8>, WasmHost<WindowsBackend>)> {
		let mut backend = WindowsBackend::new()?;
		backend.set_dpi(window.dpi());

		#[cfg(feature = "codepush")]
		let (codepush, wasm) =
			match runtime::codepush::Session::open("windows", super::generated::APPLICATION_ID) {
				Ok(Some((session, wasm))) => (Some(session), wasm),
				Ok(None) => (None, runtime::guest("windows")?),
				Err(error) => {
					eprintln!("leptoskit codepush: falling back to embedded guest: {error}");
					(None, runtime::guest("windows")?)
				}
			};
		#[cfg(not(feature = "codepush"))]
		let (codepush, wasm): (InitialSession, Vec<u8>) = (None, runtime::guest("windows")?);

		let app = match runtime::host(backend, &wasm) {
			Ok(app) => app,
			#[cfg(feature = "codepush")]
			Err(error) if codepush.is_some() => {
				eprintln!("leptoskit codepush: candidate failed to load, rolling back: {error}");
				let fallback = codepush
					.as_ref()
					.expect("checked")
					.reject_initial_and_fallback()?;
				let mut fallback_backend = WindowsBackend::new()?;
				fallback_backend.set_dpi(window.dpi());
				runtime::host(fallback_backend, &fallback)?
			}
			Err(error) => return Err(error),
		};

		Ok((codepush, wasm, app))
	}

	fn start_or_rollback(
		app: &mut WasmHost<WindowsBackend>,
		plugins: &mut PluginHost,
		window: &WindowsWindow,
		#[cfg(feature = "codepush")] codepush: Option<&runtime::codepush::Session>,
		#[cfg(not(feature = "codepush"))] _codepush: Option<&()>,
	) -> runtime::AppResult<()> {
		let (width, height) = window.client_size()?;
		let Err(error) = app.start(width, height) else {
			return Ok(());
		};

		#[cfg(feature = "codepush")]
		if let Some(session) = codepush {
			eprintln!("leptoskit codepush: candidate failed to start, rolling back: {error}");
			let fallback = session.reject_initial_and_fallback()?;
			return reload(app, plugins, window, &fallback);
		}

		let _ = plugins;
		Err(error.into())
	}

	#[cfg(any(feature = "dev-reload", feature = "codepush"))]
	fn reload(
		host: &mut WasmHost<WindowsBackend>,
		plugins: &mut PluginHost,
		window: &WindowsWindow,
		wasm: &[u8],
	) -> runtime::AppResult<()> {
		host.replace_guest(wasm)?;
		plugins.reset();
		super::generated::configure(host);
		super::generated::plugins(plugins, host)?;
		plugins.enable_frames(host)?;
		let (width, height) = window.client_size()?;
		host.start(width, height)?;
		host.pump_timers()?;
		plugins.pump(host)?;

		Ok(())
	}

	#[cfg(feature = "codepush")]
	fn poll_codepush_update(
		host: &Host,
		plugins: &Plugins,
		window: &WindowsWindow,
		mounted: &Mounted,
		codepush: &mut Option<(
			&runtime::codepush::Session,
			&std::sync::mpsc::Receiver<runtime::codepush::InAppUpdate>,
		)>,
	) -> bool {
		let Some((session, rx)) = *codepush else {
			return false;
		};

		match rx.try_recv() {
			Ok(update) => {
				let applied =
					apply_codepush_update(host, plugins, window, mounted, session, update);
				*codepush = None;

				applied
			}
			Err(std::sync::mpsc::TryRecvError::Disconnected) => {
				*codepush = None;

				false
			}
			Err(std::sync::mpsc::TryRecvError::Empty) => false,
		}
	}

	#[cfg(feature = "codepush")]
	fn apply_codepush_update(
		host: &Host,
		plugins: &Plugins,
		window: &WindowsWindow,
		mounted: &Mounted,
		session: &runtime::codepush::Session,
		update: runtime::codepush::InAppUpdate,
	) -> bool {
		let result = reload(
			&mut host.borrow_mut(),
			&mut plugins.borrow_mut(),
			window,
			&update.wasm,
		)
		.and_then(|()| remount(window, &host.borrow(), mounted));

		if let Err(error) = result {
			eprintln!("leptoskit codepush: in-app refresh failed: {error}");
			session.reject_update(&update.receipt);

			return false;
		}

		session.confirm_update(&update.receipt);
		eprintln!(
			"leptoskit codepush: hot-refreshed to {} ({})",
			update.version, update.build
		);

		true
	}

	/// Sleep on native messages when idle. Active scenes use a capped 60 Hz
	/// deadline; no timer survives minimization, focus loss, or reduced motion.
	/// Development guests and CodePush updates share this loop without keeping
	/// a frame timer alive.
	fn run_frames(
		host: &Host,
		plugins: &Plugins,
		window: &WindowsWindow,
		mounted: &Mounted,
		guests: Option<&std::sync::mpsc::Receiver<Vec<u8>>>,
		#[cfg(feature = "codepush")] mut codepush: Option<(
			&runtime::codepush::Session,
			&std::sync::mpsc::Receiver<runtime::codepush::InAppUpdate>,
		)>,
	) -> runtime::AppResult<()> {
		let interval = Duration::from_nanos(FRAME_PERIOD_NS);
		let started = Instant::now();
		let mut deadline = started;
		#[cfg(feature = "rive")]
		let mut previous = None;
		#[cfg(feature = "rive")]
		let mut pending = false;
		#[cfg(not(feature = "rive"))]
		let pending = false;
		#[cfg(not(feature = "dev-reload"))]
		let _ = guests;

		while window.is_open() {
			window.pump_messages();

			if !window.is_open() {
				break;
			}

			if window.take_settings_change() {
				let mut host = host.borrow_mut();
				host.set_dark_mode(WindowsWindow::is_dark_mode());
				host.set_text_scale(WindowsWindow::text_scale());
			}

			// Closing the window delivers its last events, which borrow the host.
			let timed = host.borrow_mut().pump_timers();

			if let Err(error) = timed {
				eprintln!("application timer: {error}");
				close_failed(window);

				return Err(error.into());
			}

			PLUGIN_READY.store(false, Ordering::Release);
			let pumped = plugins.borrow_mut().pump(&mut host.borrow_mut());

			if let Err(error) = pumped {
				eprintln!("application plugin: {error}");
				close_failed(window);

				return Err(error.into());
			}

			let mounting = remount(window, &host.borrow(), mounted);

			if let Err(error) = mounting {
				eprintln!("application timer: {error}");
				close_failed(window);

				return Err(error);
			}

			#[cfg(feature = "codepush")]
			if poll_codepush_update(host, plugins, window, mounted, &mut codepush) {
				#[cfg(feature = "rive")]
				{
					previous = None;
					pending = false;
				}
			}

			#[cfg(feature = "dev-reload")]
			if let Some(wasm) = guests.and_then(|guests| guests.try_iter().last()) {
				let result = reload(
					&mut host.borrow_mut(),
					&mut plugins.borrow_mut(),
					window,
					&wasm,
				);
				let result = result.and_then(|()| remount(window, &host.borrow(), mounted));

				if let Err(error) = result {
					eprintln!("leptoskit dev: {error}");
				} else {
					#[cfg(feature = "rive")]
					{
						previous = None;
						pending = false;
					}
				}
			}

			let now = Instant::now();
			let wants_frame = plugins.borrow().wants_frame();

			if !(pending || wants_frame) || now >= deadline {
				if wants_frame {
					let frame = Frame {
						timestamp_ns: u64::try_from(
							now.saturating_duration_since(started).as_nanos(),
						)
						.unwrap_or(u64::MAX),
						period_ns: FRAME_PERIOD_NS,
					};
					plugins.borrow_mut().frame(&mut host.borrow_mut(), frame)?;
					remount(window, &host.borrow(), mounted)?;
				}

				#[cfg(feature = "rive")]
				{
					let elapsed =
						previous.map_or(Duration::ZERO, |last| now.saturating_duration_since(last));
					pending = host.borrow_mut().tick_rive(
						elapsed,
						RiveEnvironment {
							scale: window.dpi() as f32 / 96.0,
							active: window.is_active(),
							reduced_motion: !window.animations_enabled()?,
						},
					)?;
					previous = pending.then_some(now);
				}
				deadline = now + interval;
			}

			let wait = (pending || plugins.borrow().wants_frame())
				.then(|| deadline.saturating_duration_since(Instant::now()));

			let wait = match (wait, host.borrow().next_timer_deadline()) {
				(Some(frame), Some(timer)) => Some(frame.min(timer)),
				(Some(frame), None) => Some(frame),
				(None, Some(timer)) => Some(timer),
				(None, None) => None,
			};
			let wait = if PLUGIN_READY.load(Ordering::Acquire) {
				Some(Duration::ZERO)
			} else if plugins.borrow().has_running() {
				Some(wait.map_or(PLUGIN_POLL, |wait| wait.min(PLUGIN_POLL)))
			} else {
				wait
			};
			#[cfg(feature = "dev-reload")]
			let wait = if guests.is_some() {
				Some(wait.map_or(RELOAD_POLL, |wait| wait.min(RELOAD_POLL)))
			} else {
				wait
			};
			#[cfg(feature = "codepush")]
			let wait = if codepush.is_some() {
				Some(wait.map_or(RELOAD_POLL, |wait| wait.min(RELOAD_POLL)))
			} else {
				wait
			};

			window.wait_for_messages(wait)?;
		}

		Ok(())
	}

	fn install_events(
		host: &Host,
		plugins: &Plugins,
		window: &Rc<WindowsWindow>,
		mounted: &Mounted,
		failure: &Failure,
	) {
		let (weak, weak_plugins, weak_window) = (
			Rc::downgrade(host),
			Rc::downgrade(plugins),
			Rc::downgrade(window),
		);
		let event_mounted = Rc::clone(mounted);
		let event_failure = Rc::clone(failure);
		let deliver = Rc::new(move |node, event: &NativeEvent| {
			let (Some(host), Some(plugins), Some(window)) = (
				weak.upgrade(),
				weak_plugins.upgrade(),
				weak_window.upgrade(),
			) else {
				return EventOutcome::Unhandled;
			};

			if !window.is_open() {
				return EventOutcome::Unhandled;
			}

			let dispatch = host.borrow_mut().dispatch(node, event);
			let result = dispatch
				.and_then(|outcome| {
					plugins.borrow_mut().pump(&mut host.borrow_mut())?;

					Ok(outcome)
				})
				.map_err(|error| -> Box<dyn std::error::Error> { error.into() })
				.and_then(|outcome| {
					remount(&window, &host.borrow(), &event_mounted)?;

					Ok(outcome)
				});

			result.unwrap_or_else(|error| {
				event_failure.replace(Some(error));
				close_failed(&window);

				EventOutcome::Unhandled
			})
		});
		let events = Rc::clone(&deliver);
		host.borrow_mut().update_backend(|backend| {
			backend.set_event_listener(Rc::new(move |node, event| {
				events(node, &event);
			}));
			backend.set_key_listener(Rc::new(move |node, key| {
				deliver(node, &NativeEvent::Key(key.clone()))
			}));
		});
	}

	fn install_viewport(
		host: &Host,
		plugins: &Plugins,
		window: &Rc<WindowsWindow>,
		mounted: &Mounted,
		failure: &Failure,
	) {
		let mounted = Rc::clone(mounted);
		let (weak, weak_plugins, weak_window) = (
			Rc::downgrade(host),
			Rc::downgrade(plugins),
			Rc::downgrade(window),
		);
		let resize_failure = Rc::clone(failure);
		let previous_dpi = Cell::new(window.dpi());
		window.set_resize_listener(Rc::new(move |width, height, dpi| {
			let (Some(host), Some(plugins), Some(window)) = (
				weak.upgrade(),
				weak_plugins.upgrade(),
				weak_window.upgrade(),
			) else {
				return;
			};

			if !window.is_open() {
				return;
			}

			update_viewport(&host, &previous_dpi, (width, height, dpi));

			// Ends the borrow of the host, which mounting takes again.
			let pumped = plugins.borrow_mut().pump(&mut host.borrow_mut());
			let result = pumped
				.map_err(|error| -> Box<dyn std::error::Error> { error.into() })
				.and_then(|()| remount(&window, &host.borrow(), &mounted));

			if let Err(error) = result {
				resize_failure.replace(Some(error));
				close_failed(&window);
			}
		}));
	}

	fn update_viewport(host: &Host, previous_dpi: &Cell<u32>, size: (f32, f32, u32)) {
		let (width, height, dpi) = size;
		let mut host = host.borrow_mut();

		if previous_dpi.replace(dpi) != dpi {
			host.update_backend(|backend| backend.set_dpi(dpi));
		}

		host.set_viewport(width, height);
	}

	fn close_failed(window: &WindowsWindow) {
		if let Err(error) = window.close() {
			eprintln!("could not close the failed application: {error}");
			std::process::exit(1);
		}
	}

	/// A guest may replace its root while responding to an event or viewport.
	#[cfg(target_os = "windows")]
	fn remount(
		window: &leptoskit::windows::WindowsWindow,
		host: &leptoskit::wasm::WasmHost<leptoskit::windows::WindowsBackend>,
		mounted: &std::cell::Cell<Option<leptoskit::yoga::NodeId>>,
	) -> runtime::AppResult<()> {
		if !window.is_open() {
			return Ok(());
		}

		let root = host
			.surface()
			.root()
			.ok_or("the application committed no root")?;

		if mounted.get() != Some(root) {
			window.mount(host.surface().backend(), root)?;
			mounted.set(Some(root));
		}

		Ok(())
	}
}

#[cfg(target_os = "windows")]
fn main() -> runtime::AppResult<()> {
	application::run().inspect_err(|error| {
		leptoskit::windows::show_stopped(generated::DISPLAY_NAME, &error.to_string());
	})
}

#[cfg(not(target_os = "windows"))]
fn main() {
	eprintln!("build the Windows runner on Windows with `leptoskit build --platform windows`");
	std::process::exit(1);
}

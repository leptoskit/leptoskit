//! Terminal startup and event delivery. Application screens live in
//! __NAME___app.

#[cfg(not(target_arch = "wasm32"))]
mod runtime;

#[cfg(not(target_arch = "wasm32"))]
mod generated {
	include!(concat!(
		env!("CARGO_MANIFEST_DIR"),
		"/../.leptoskit/tui/registrant.rs"
	));
}

#[cfg(not(target_arch = "wasm32"))]
mod application {
	use std::sync::atomic::AtomicBool;
	use std::sync::atomic::Ordering;
	use std::time::Duration;
	use std::time::Instant;

	use leptoskit::native::EventOutcome;
	use leptoskit::native::NativeEvent;
	use leptoskit::tui::Exit;
	use leptoskit::tui::TuiApplication;
	use leptoskit::tui::TuiBackend;
	use leptoskit::tui::TuiHost;
	use leptoskit::tui::TuiOptions;
	use leptoskit::tui::host::OutputSink;
	use leptoskit::tui::terminal::CrosstermSource;
	use leptoskit::tui::terminal::Terminal;
	use leptoskit::wasm::WasmError;
	use leptoskit::wasm::WasmHost;
	use leptoskit::yoga::NodeId;
	use leptoskit_bridge_ffi::app::Frame;
	use leptoskit_bridge_ffi::app::PluginHost;

	use super::runtime;

	const FRAME_PERIOD_NS: u64 = 1_000_000_000 / 60;
	const FRAME_INTERVAL: Duration = Duration::from_nanos(FRAME_PERIOD_NS);
	const PLUGIN_POLL: Duration = Duration::from_millis(8);

	static PLUGIN_READY: AtomicBool = AtomicBool::new(false);

	fn wake_from_plugin() {
		PLUGIN_READY.store(true, Ordering::Release);
	}

	/// The wasm guest over the terminal backend.
	struct Guest {
		host: WasmHost<TuiBackend>,
		plugins: PluginHost,
		started: Instant,
		frame_deadline: Option<Instant>,
		failure: Option<WasmError>,
	}

	impl TuiApplication for Guest {
		fn backend(&mut self) -> &mut TuiBackend {
			self.host.surface_mut().backend_mut()
		}

		fn dispatch(&mut self, node: NodeId, event: &NativeEvent) -> EventOutcome {
			if self.failure.is_some() {
				return EventOutcome::Unhandled;
			}

			let outcome = match self.host.dispatch(node, event) {
				Ok(outcome) => outcome,
				Err(error) => {
					self.failure = Some(error);
					return EventOutcome::Unhandled;
				}
			};

			if let Err(error) = self.plugins.pump(&mut self.host) {
				self.failure = Some(error);
			}

			outcome
		}

		fn resize(&mut self, cols: u16, rows: u16) {
			let (width, height) = leptoskit::tui::viewport(cols, rows);
			self.host.set_viewport(width, height);
		}

		fn pump(&mut self) -> bool {
			if self.failure.is_some() {
				return false;
			}

			let mut changed = match self.host.pump_timers() {
				Ok(changed) => changed,
				Err(error) => {
					self.failure = Some(error);
					return false;
				}
			};

			PLUGIN_READY.store(false, Ordering::Release);
			match self.plugins.pump_changed(&mut self.host) {
				Ok(woke) => changed |= woke,
				Err(error) => {
					self.failure = Some(error);
					return false;
				}
			}

			if self.plugins.wants_frame() {
				let now = Instant::now();
				if self.frame_deadline.is_none_or(|deadline| now >= deadline) {
					let frame = Frame {
						timestamp_ns: u64::try_from(
							now.saturating_duration_since(self.started).as_nanos(),
						)
						.unwrap_or(u64::MAX),
						period_ns: FRAME_PERIOD_NS,
					};
					match self.plugins.frame(&mut self.host, frame) {
						Ok(()) => {
							changed = true;
							self.frame_deadline =
								self.plugins.wants_frame().then(|| now + FRAME_INTERVAL);
						}
						Err(error) => {
							self.failure = Some(error);
							return false;
						}
					}
				}
			} else {
				self.frame_deadline = None;
			}

			changed
		}

		fn deadline(&self) -> Option<Duration> {
			if self.failure.is_some() {
				return None;
			}

			if PLUGIN_READY.load(Ordering::Acquire) {
				return Some(Duration::ZERO);
			}

			let mut wait = self.host.next_timer_deadline();

			if self.plugins.wants_frame() {
				let remaining = self.frame_deadline.map_or(Duration::ZERO, |deadline| {
					deadline.saturating_duration_since(Instant::now())
				});
				wait = Some(wait.map_or(remaining, |current| current.min(remaining)));
			}

			if self.plugins.has_running() {
				wait = Some(wait.map_or(PLUGIN_POLL, |current| current.min(PLUGIN_POLL)));
			}

			wait
		}
	}

	pub(super) fn run() -> runtime::AppResult<()> {
		let options = TuiOptions {
			title: super::generated::DISPLAY_NAME.into(),
			..TuiOptions::default()
		};
		let mut terminal = Terminal::new(&options)?;
		let (cols, rows) = terminal.size()?;

		let wasm = runtime::guest("tui")?;
		let mut host = runtime::host(TuiBackend::new(), &wasm)?;

		if let Err(error) = host.enable_timers() {
			eprintln!("leptoskit: timers unavailable: {error}");
		}

		super::generated::configure(&mut host);
		let mut plugins = PluginHost::new(wake_from_plugin);
		super::generated::plugins(&mut plugins, &mut host)?;
		plugins.enable_frames(&mut host)?;
		host.set_dark_mode(options.dark);
		host.start(cols as f32 * 8.0, rows as f32 * 16.0)?;
		host.pump_timers()
			.map_err(|error| format!("pump timers: {error}"))?;
		plugins
			.pump(&mut host)
			.map_err(|error| format!("pump plugins: {error}"))?;

		let mut app = Guest {
			host,
			plugins,
			started: Instant::now(),
			frame_deadline: None,
			failure: None,
		};
		let mut source = CrosstermSource;

		let exit = TuiHost::new(options).run(&mut app, &mut source, &mut terminal)?;

		if exit == Exit::ExitKey {
			eprintln!("(exited with ctrl+c)");
		}

		if let Some(error) = app.failure {
			return Err(error.into());
		}

		Ok(())
	}
}

#[cfg(not(target_arch = "wasm32"))]
fn main() -> runtime::AppResult<()> {
	application::run()
}

#[cfg(target_arch = "wasm32")]
fn main() {
	eprintln!("build the terminal runner on a desktop with `leptoskit build --platform tui`");
	std::process::exit(1);
}

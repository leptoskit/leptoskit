//! The host loop: events in, dispatch, repaint.

use std::time::Duration;
use std::time::Instant;

use leptoskit_native::EventOutcome;
use leptoskit_native::NativeBackend;
use leptoskit_native::NativeEvent;
use leptoskit_yoga::NodeId;

use crate::backend::TuiBackend;
use crate::buffer::Buffer;
use crate::input::Key;
use crate::input::KeyCode;

/// The duration between animation ticks.
const TICK: Duration = Duration::from_millis(80);

/// What an application provides the host loop: its backend, a dispatch hop
/// through its own state, and a viewport resize.
///
/// A direct app wraps a [`NativeSurface`](leptoskit_native::NativeSurface); a
/// generated terminal runner wraps its wasm host. The host owns the terminal.
pub trait TuiApplication {
	/// The backend the surface commits into.
	fn backend(&mut self) -> &mut TuiBackend;

	/// Dispatches one shared event, commits whatever re-render follows, and
	/// reports whether a handler consumed it.
	fn dispatch(&mut self, node: NodeId, event: &NativeEvent) -> EventOutcome;

	/// Resizes to a terminal size in cells.
	fn resize(&mut self, cols: u16, rows: u16);

	/// Commits the first tree; called once after the first resize.
	fn mount(&mut self) {}

	/// Advances host-owned work whose deadline is not an input or animation
	/// tick, such as a timer the guest is waiting for. Returns whether the
	/// interface changed and needs a repaint.
	fn pump(&mut self) -> bool {
		false
	}

	/// How long until [`Self::pump`] has work, so the loop can wake then
	/// instead of polling. `None` means no host-owned deadline waits.
	fn deadline(&self) -> Option<Duration> {
		None
	}
}

/// Where painted frames go: a terminal, or a test recorder.
pub trait OutputSink {
	/// The terminal size in cells.
	///
	/// # Errors
	///
	/// Returns an error when the size cannot be read.
	fn size(&mut self) -> Result<(u16, u16), crate::TuiError>;

	/// Draws one frame, reporting whether anything changed.
	///
	/// # Errors
	///
	/// Returns an error when the frame cannot be written.
	fn draw(&mut self, next: &Buffer) -> Result<bool, crate::TuiError>;
}

/// One decoded terminal event.
#[derive(Debug, Clone, PartialEq)]
pub enum SourceEvent {
	/// A key press.
	Key(Key),
	/// A mouse event.
	Mouse(crate::input::Mouse),
	/// The terminal resized.
	Resize(u16, u16),
	/// Text pasted into the terminal, bracketed by the terminal itself.
	Paste(String),
}

/// Where terminal events come from.
pub trait EventSource {
	/// Waits up to `timeout` for an event.
	///
	/// # Errors
	///
	/// Returns an error when the source failed.
	fn poll(&mut self, timeout: Duration) -> Result<bool, crate::TuiError>;

	/// Reads the event a successful poll announced.
	///
	/// # Errors
	///
	/// Returns an error when the source failed. `Ok(None)` ends the host
	/// loop, which scripted test sources use to finish a session.
	fn read(&mut self) -> Result<Option<SourceEvent>, crate::TuiError>;

	/// Whether the source can still produce events. A source that is done
	/// ends the host loop; real terminals never are.
	fn done(&mut self) -> bool {
		false
	}
}

/// Why a host loop stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exit {
	/// The configured exit key was pressed.
	ExitKey,
	/// The event source ended.
	SourceEnded,
}

/// The keystrokes a terminal's reply to a query decodes into, swallowed so
/// none of it reaches the app.
///
/// The host never asks the terminal anything, and widget text can no longer
/// carry a query, but a reply can still arrive on stdin — a terminal
/// answering a frame already on screen, or another program sharing the input.
/// Crossterm has no reply parser: `ESC ]52;c;<payload> BEL` decodes as
/// `Alt+]`, the payload characters, then `Ctrl+G`, which read as typing. None
/// of a reply is input, so the introducer opens a swallow that the reply's
/// terminator (`Ctrl+G` for BEL, `Alt+\` for ST) closes, bounded so a reply
/// cut short cannot hide real keystrokes forever.
#[derive(Debug, Clone)]
struct ReplyGuard {
	/// Keys the open swallow may still drop; zero when idle.
	remaining: usize,
}

/// The most payload a reply may swallow before the guard gives up.
const REPLY_LIMIT: usize = 4096;

impl ReplyGuard {
	const fn fresh() -> Self {
		Self { remaining: 0 }
	}

	/// Whether a decoded key is input. The reply's introducer opens the
	/// swallow, its terminator closes it, and both are dropped with the
	/// payload between them.
	fn admit(&mut self, key: Key) -> bool {
		if self.remaining > 0 {
			let terminator = (key.code == KeyCode::Char('g') && key.ctrl)
				|| (key.code == KeyCode::Char('\\') && key.alt);
			self.remaining = if terminator { 0 } else { self.remaining - 1 };

			return false;
		}

		if key.alt && !key.ctrl && key.code == KeyCode::Char(']') {
			self.remaining = REPLY_LIMIT;

			return false;
		}

		true
	}
}

/// Terminal host options.
#[derive(Debug, Clone)]
pub struct TuiOptions {
	/// The terminal window title to set while running.
	pub title: String,
	/// Whether to run on the alternate screen buffer, restored on exit.
	pub alternate_screen: bool,
	/// Whether to capture the mouse for clicks and wheel scrolling.
	pub mouse: bool,
	/// Whether the host's color scheme is dark, which the backend paints
	/// defaults for.
	pub dark: bool,
	/// The animation tick, driving spinners and indeterminate progress.
	pub tick: Duration,
	/// The key that quits the host loop, pressed with control by default.
	pub exit: Option<Key>,
}

impl Default for TuiOptions {
	fn default() -> Self {
		Self {
			title: String::new(),
			alternate_screen: true,
			mouse: true,
			dark: true,
			tick: TICK,
			exit: Some(Key::controlled(KeyCode::Char('c'))),
		}
	}
}

/// Runs an application against an event source and an output sink until the
/// exit key or the source ends.
///
/// Every input routes through [`TuiBackend::handle_key`] or
/// [`TuiBackend::handle_mouse`], every returned event dispatches through the
/// application, and the frame repaints afterwards. Ticks advance animations
/// between input.
#[derive(Debug, Clone)]
pub struct TuiHost {
	options: TuiOptions,
	size: (u16, u16),
	/// Swallows the keystrokes terminal replies decode into.
	replies: ReplyGuard,
}

impl TuiHost {
	/// A host for the options.
	pub const fn new(options: TuiOptions) -> Self {
		Self {
			options,
			size: (1, 1),
			replies: ReplyGuard::fresh(),
		}
	}

	/// The host's options.
	pub const fn options(&self) -> &TuiOptions {
		&self.options
	}

	/// Runs the loop.
	///
	/// # Errors
	///
	/// Returns the source's or the sink's errors.
	pub fn run(
		&mut self,
		app: &mut dyn TuiApplication,
		source: &mut dyn EventSource,
		out: &mut dyn OutputSink,
	) -> Result<Exit, crate::TuiError> {
		// ⌘ never reaches a terminal, so shortcuts use control on a Mac too.
		leptoskit_native::props::register_primary_is_command_hook(|| false);
		// A terminal can briefly report a zero dimension during startup;
		// every frame needs at least one cell.
		self.size = clamped(out.size()?);
		app.resize(self.size.0, self.size.1);
		app.backend().set_dark_mode(self.options.dark);
		app.mount();
		Self::settle(app);
		self.repaint(app, out)?;

		let mut last_tick = Instant::now();

		loop {
			if source.done() {
				return Ok(Exit::SourceEnded);
			}

			if app.pump() {
				Self::settle(app);
				self.repaint(app, out)?;
			}

			let timeout = self.options.tick.saturating_sub(last_tick.elapsed());

			let timeout = match app.deadline() {
				Some(deadline) => timeout.min(deadline),
				None => timeout,
			};

			if source.poll(timeout)? {
				let Some(event) = source.read()? else {
					return Ok(Exit::SourceEnded);
				};

				if let Some(exit) = self.handle(app, event) {
					return Ok(exit);
				}

				Self::settle(app);
				self.repaint(app, out)?;
			}

			if last_tick.elapsed() >= self.options.tick {
				last_tick = Instant::now();

				if app.backend().advance_tick() {
					self.repaint(app, out)?;
				}
			}
		}
	}

	/// Routes one input event into the application, or returns why the loop
	/// ends.
	fn handle(&mut self, app: &mut dyn TuiApplication, event: SourceEvent) -> Option<Exit> {
		match event {
			SourceEvent::Key(key) => {
				// A reply is dropped before anything reads it as a key, so
				// the exit chord inside one is not the exit key either.
				if !self.replies.admit(key) {
					return None;
				}

				if self.is_exit(key) {
					return Some(Exit::ExitKey);
				}

				Self::key(app, key);
			}
			SourceEvent::Mouse(mouse) => {
				for dispatch in app.backend().handle_mouse(&mouse) {
					app.dispatch(dispatch.node, &dispatch.event);
				}
			}
			// A paste is text, never the keys it could decode as: it lands
			// in the focused field as literal text, or nowhere.
			SourceEvent::Paste(text) => {
				for dispatch in crate::input::paste_text(app.backend(), &text) {
					app.dispatch(dispatch.node, &dispatch.event);
				}
			}
			SourceEvent::Resize(cols, rows) => {
				self.size = clamped((cols, rows));
				app.resize(self.size.0, self.size.1);
			}
		}

		None
	}

	/// Delivers a key. The application hears every key first, at the focused
	/// widget and up through its ancestors, so a root view can take ctrl+p
	/// while a text field is focused; a key it leaves unhandled drives the
	/// backend's own input, such as typing and moving focus.
	fn key(app: &mut dyn TuiApplication, key: Key) {
		let target = app.backend().focused().or_else(|| app.backend().root());

		let taken = match (target, crate::input::key_press(key)) {
			(Some(target), Some(press)) => {
				app.dispatch(target, &NativeEvent::Key(press)) == EventOutcome::Handled
			}
			_ => false,
		};

		if taken {
			return;
		}

		for dispatch in app.backend().handle_key(&key) {
			app.dispatch(dispatch.node, &dispatch.event);
		}
	}

	/// Dispatches the events the backend raised on its own, such as focus
	/// moving to a widget that asked for it, until no more arrive.
	fn settle(app: &mut dyn TuiApplication) {
		// Each round can commit a tree that asks for focus again; a handful
		// of rounds covers any real interface without risking a loop.
		for _ in 0..4 {
			let events = app.backend().take_events();

			if events.is_empty() {
				return;
			}

			for dispatch in events {
				app.dispatch(dispatch.node, &dispatch.event);
			}
		}
	}

	fn is_exit(&self, key: Key) -> bool {
		self.options.exit.is_some_and(|exit| {
			exit.code == key.code && exit.ctrl == key.ctrl && exit.alt == key.alt
		})
	}

	fn repaint(
		&self,
		app: &mut dyn TuiApplication,
		out: &mut dyn OutputSink,
	) -> Result<(), crate::TuiError> {
		let buffer = app.backend().render(self.size.0, self.size.1);
		out.draw(&buffer)?;
		Ok(())
	}
}

/// A terminal size with at least one cell of each dimension.
fn clamped(size: (u16, u16)) -> (u16, u16) {
	(size.0.max(1), size.1.max(1))
}

#[cfg(test)]
mod tests {
	use super::ReplyGuard;
	use crate::input::Key;
	use crate::input::KeyCode;

	/// The introducer crossterm decodes an OSC reply's `ESC ]` into.
	fn introducer() -> Key {
		Key {
			code: KeyCode::Char(']'),
			ctrl: false,
			alt: true,
		}
	}

	/// The keystrokes crossterm decodes from the OSC 52 clipboard reply
	/// `ESC ]52;c;aGVsbG8= BEL`.
	fn osc_52_reply() -> Vec<Key> {
		let mut keys = vec![introducer()];
		keys.extend(
			"52;c;aGVsbG8="
				.chars()
				.map(|c| Key::plain(KeyCode::Char(c))),
		);
		keys.push(Key::controlled(KeyCode::Char('g')));

		keys
	}

	#[test]
	fn a_reply_is_never_delivered_as_keystrokes() {
		let mut guard = ReplyGuard::fresh();

		for key in osc_52_reply() {
			assert!(!guard.admit(key), "{key:?} belongs to the reply");
		}

		// The reply is over: real typing flows again.
		assert!(guard.admit(Key::plain(KeyCode::Char('x'))));
	}

	#[test]
	fn a_reply_terminated_by_the_string_terminator_closes_too() {
		let mut guard = ReplyGuard::fresh();
		assert!(!guard.admit(introducer()));
		assert!(!guard.admit(Key::plain(KeyCode::Char('5'))));
		assert!(
			!guard.admit(Key {
				code: KeyCode::Char('\\'),
				ctrl: false,
				alt: true,
			}),
			"`ESC \\` decodes as `Alt+\\` and ends the reply"
		);
		assert!(guard.admit(Key::plain(KeyCode::Char('x'))));
	}

	#[test]
	fn ordinary_typing_passes_the_idle_guard() {
		let mut guard = ReplyGuard::fresh();

		for key in [
			Key::plain(KeyCode::Char('a')),
			Key::controlled(KeyCode::Char('c')),
			Key::plain(KeyCode::Tab),
			Key {
				code: KeyCode::Char('k'),
				ctrl: false,
				alt: true,
			},
		] {
			assert!(guard.admit(key), "{key:?} is input");
		}
	}

	#[test]
	fn a_reply_cut_short_cannot_hide_typing_forever() {
		let mut guard = ReplyGuard::fresh();
		assert!(!guard.admit(introducer()));

		for _ in 0..super::REPLY_LIMIT {
			assert!(!guard.admit(Key::plain(KeyCode::Char('5'))));
		}

		assert!(
			guard.admit(Key::plain(KeyCode::Char('x'))),
			"the swallow gives up and typing flows again"
		);
	}
}

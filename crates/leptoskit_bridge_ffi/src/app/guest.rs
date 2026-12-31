//! The guest thread: runs one application's guest, layout, and rendering off
//! the platform UI thread, so slow app logic never stops native scrolling,
//! animation, or touch handling. `docs/agents/guest-thread.md` has the design.
//!
//! The UI thread creates the [`App`], registers its plugins, and lends it to
//! [`lk_guest_spawn`]. Until [`lk_guest_stop`] returns, only the guest thread
//! touches it. Every other function here runs on the UI thread: each posts a
//! command or takes something the guest posted, and none waits for the guest,
//! but [`lk_guest_key`], which waits a moment for its answer.

use std::collections::VecDeque;
use std::ffi::c_void;
use std::mem::ManuallyDrop;
use std::panic::AssertUnwindSafe;
use std::ptr;
use std::sync::Arc;
use std::sync::Condvar;
use std::sync::Mutex;
use std::sync::MutexGuard;
use std::sync::PoisonError;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::thread::JoinHandle;
use std::time::Duration;

use leptoskit_bridge::Bytes;
use leptoskit_bridge::CallId;
use leptoskit_bridge::Error;
use leptoskit_bridge::frame::Frame;
use leptoskit_bridge::lifecycle::AppLifecycle;
use leptoskit_bridge::lifecycle::AppState;
use leptoskit_native::NativeEvent;
#[cfg(all(feature = "rive", not(target_arch = "wasm32")))]
use leptoskit_native::RiveEnvironment;
#[cfg(all(feature = "rive", not(target_arch = "wasm32")))]
use leptoskit_native::RiveError;
#[cfg(all(feature = "rive", not(target_arch = "wasm32")))]
use leptoskit_native::RiveFrame;
#[cfg(all(feature = "rive", not(target_arch = "wasm32")))]
use leptoskit_native::RivePresenter;
#[cfg(all(feature = "rive", not(target_arch = "wasm32")))]
use leptoskit_yoga::NodeId;

use super::App;
use super::AsyncJob;
use super::NextRequest;
use super::RustWorker;
use super::WorkerReply;
use super::binary;
use super::render::MAX_TRANSACTION_BYTES;
use crate::Buffer;
use crate::NativeRequest;

/// Native requests the guest moves ahead of the UI thread. The platform's job
/// budget bounds the calls in flight; this bounds the ones waiting for it.
const MAX_WAITING_REQUESTS: usize = 64;

/// How long the guest watches for work before it parks, after a step that
/// handed the platform a call. Most plugin replies arrive sooner, and waking
/// a parked thread costs more than the reply itself.
const SPIN: Duration = Duration::from_micros(200);

/// How long the UI thread waits to hear whether the guest took a key press,
/// before the control has it. A guest at rest answers in well under a
/// millisecond.
const KEY_WAIT: Duration = Duration::from_millis(100);

/// The same for a key that types into a text field, which must not feel slow
/// when the guest is.
const TYPING_WAIT: Duration = Duration::from_millis(8);

/// How the guest thread reaches the UI thread.
#[repr(C)]
pub struct GuestCallbacks {
	/// Passed to both callbacks.
	pub context: *mut c_void,
	/// Runs on the guest thread when it has posted something: a transaction,
	/// a request, a cancellation, a Rive frame, a system Back answer, a
	/// changed frame or Rive flag, or a failure. Post a turn to the UI thread,
	/// and there call [`lk_guest_ack`] before taking what the guest posted.
	/// It runs again only after that acknowledgement.
	pub notify: Option<unsafe extern "C" fn(*mut c_void)>,
	/// Runs once, on the thread calling [`lk_guest_stop`], after the guest
	/// thread has exited, so no `notify` can follow.
	pub release: Option<unsafe extern "C" fn(*mut c_void)>,
}

/// The guest thread of one application.
pub struct Guest {
	shared: Arc<Shared>,
	thread: JoinHandle<()>,
	/// Written on the UI thread at the moment of each change, so a plugin
	/// never waits for a busy guest to learn the app left the screen.
	lifecycle: AppLifecycle,
}

/// What the UI thread and the guest thread share.
struct Shared {
	state: Mutex<State>,
	/// Wakes the guest thread when the inbox gains something.
	work_ready: Condvar,
	/// Wakes the UI thread when the guest has answered a key press.
	key_answered: Condvar,
	notifier: Notifier,
	/// Set by a notification until the UI thread acknowledges it.
	notified: AtomicBool,
	/// Whether the guest waits for a display frame.
	frame_wanted: AtomicBool,
	/// Whether the guest owns Rive scenes, including paused ones.
	has_rive: AtomicBool,
	/// Whether the last Rive tick needs another.
	rive_pending: AtomicBool,
	failed: AtomicBool,
	/// Set with every change that gives the guest work, so a spinning guest
	/// notices it without the lock.
	work: AtomicBool,
}

#[derive(Default)]
struct State {
	// The inbox, from the UI thread.
	commands: VecDeque<Command>,
	unsettled: Unsettled,
	/// The newest display frame not yet delivered: a slow guest skips to it
	/// rather than working through every frame it missed.
	frame: Option<Frame>,
	/// The UI thread took a request after the guest filled the outbox.
	refill: bool,
	stop: bool,
	// The outbox, from the guest thread.
	transactions: VecDeque<Bytes>,
	requests: VecDeque<PlatformRequest>,
	/// Whether the guest left native requests behind for want of room.
	requests_capped: bool,
	cancelled: VecDeque<u64>,
	rive_images: Vec<RiveImage>,
	/// Answers to system Back offers, oldest first: whether the guest went
	/// back.
	system_back: VecDeque<bool>,
	keys: Keys,
	error: Option<String>,
}

/// The key presses the guest was sent, and what it made of them.
#[derive(Default)]
struct Keys {
	sent: u64,
	answered: u64,
	/// Whether the guest handled the last key it answered.
	handled: bool,
}

/// The events the guest has not finished, queued or in the step it is running.
#[derive(Default)]
struct Unsettled {
	events: usize,
	/// One of them was a text edit. Its field waits for
	/// [`lk_guest_events_settled`], so the guest notifies once it is settled,
	/// whatever the events changed.
	edited: bool,
}

impl Unsettled {
	fn send(&mut self, event: &NativeEvent) {
		self.events += 1;
		self.edited |= matches!(event, NativeEvent::Change { .. });
	}

	/// Counts `events` as finished. Returns whether that settled a text edit.
	fn finish(&mut self, events: usize) -> bool {
		self.events -= events;
		self.events == 0 && std::mem::take(&mut self.edited)
	}
}

enum Command {
	Start {
		width: f32,
		height: f32,
	},
	Resize {
		width: f32,
		height: f32,
		dark: bool,
	},
	TextScale(f32),
	FontsChanged,
	Event {
		node: usize,
		event: NativeEvent,
	},
	/// A key press whose answer the UI thread waits for.
	Key {
		node: usize,
		event: NativeEvent,
	},
	Complete {
		id: CallId,
		reply: Result<Bytes, Error>,
	},
	CompleteWorker {
		id: CallId,
		reply: Box<WorkerReply>,
	},
	/// A service or async plugin has work: run a step for it.
	Wake,
	/// A platform background tick (an Android foreground-service interval or an
	/// iOS background task): run a step so the service can poll, and mark the
	/// reason so the service can tell it from an app call.
	BackgroundWake,
	/// The app's lifecycle changed: answer the guest's calls waiting for it.
	/// Every change is its own command, in order.
	Lifecycle(AppState),
	/// The platform's Back: offer it to the guest and post its answer.
	SystemBack,
	#[cfg(all(feature = "rive", not(target_arch = "wasm32")))]
	RiveTick {
		elapsed: Duration,
		environment: RiveEnvironment,
		visible: Vec<usize>,
	},
}

impl Command {
	/// Whether running this command does not depend on settled guest state
	/// from prior plugin completions in the same batch.
	const fn defers_completion_wake(&self) -> bool {
		matches!(
			self,
			Self::Complete { .. } | Self::CompleteWorker { .. } | Self::Wake | Self::BackgroundWake
		)
	}
}

/// A call for the platform, with the Rust job it resolved to, if any.
struct PlatformRequest {
	request: NativeRequest,
	worker: *mut RustWorker,
	job: *mut AsyncJob,
}

// SAFETY: The payload buffer, the worker, and the async job each own their
// allocation and refer to no app, bridge, or interpreter; the FFI already
// hands them to other threads to run.
unsafe impl Send for PlatformRequest {}

impl PlatformRequest {
	/// Hands every part to the caller, who releases each once.
	fn into_parts(self) -> (NativeRequest, *mut RustWorker, *mut AsyncJob) {
		let parts = ManuallyDrop::new(self);
		// SAFETY: `parts` is never dropped, so the request moves out once.
		(
			unsafe { ptr::read(&raw const parts.request) },
			parts.worker,
			parts.job,
		)
	}
}

impl Drop for PlatformRequest {
	/// Releases a request the UI thread never took.
	fn drop(&mut self) {
		// SAFETY: An untaken request still owns all three allocations.
		unsafe {
			crate::lk_buffer_release(ptr::read(&raw const self.request.payload));
			super::lk_worker_release(self.worker);
			super::lk_async_release(self.job);
		}
	}
}

/// One rendered Rive frame, copied for the UI thread to present.
struct RiveImage {
	node: usize,
	width: u32,
	height: u32,
	pixels: Vec<u8>,
}

/// The platform's callbacks, as plain values the threads can share.
struct Notifier {
	context: usize,
	notify: unsafe extern "C" fn(*mut c_void),
	release: unsafe extern "C" fn(*mut c_void),
}

/// The app, lent to the guest thread.
struct LentApp(*mut App);

// SAFETY: `lk_guest_spawn`'s caller lends the app exclusively until
// `lk_guest_stop` joins the thread, and nothing inside it is shared with code
// outside it. Spawning and joining the thread order every access, so the app
// is only ever used by one thread at a time. Its Rive players, which must
// stay on one thread, are created, advanced, and released on the guest.
unsafe impl Send for LentApp {}

impl Shared {
	fn new(notifier: Notifier) -> Self {
		Self {
			state: Mutex::default(),
			work_ready: Condvar::new(),
			key_answered: Condvar::new(),
			notifier,
			notified: AtomicBool::new(false),
			frame_wanted: AtomicBool::new(false),
			has_rive: AtomicBool::new(false),
			rive_pending: AtomicBool::new(false),
			failed: AtomicBool::new(false),
			work: AtomicBool::new(false),
		}
	}

	/// Wakes the guest thread, spinning or parked, for new work.
	fn wake_guest(&self) {
		self.work.store(true, Ordering::Release);
		self.work_ready.notify_one();
	}

	/// Watches for work for up to `limit` before the guest parks.
	fn spin(&self, limit: Duration) {
		let deadline = std::time::Instant::now() + limit;

		while !self.work.load(Ordering::Acquire) && std::time::Instant::now() < deadline {
			std::hint::spin_loop();
		}
	}

	/// The state lock. Every holder only moves values in or out, so a panic
	/// while it is held cannot leave the queues half changed.
	fn lock(&self) -> MutexGuard<'_, State> {
		self.state.lock().unwrap_or_else(PoisonError::into_inner)
	}

	/// Queues a command and wakes the guest thread.
	fn post(&self, command: Command) {
		let mut state = self.lock();

		if state.stop {
			return;
		}

		match (&command, state.commands.back_mut()) {
			// The guest only needs where the view or pointer settled.
			(
				Command::Event {
					node,
					event: NativeEvent::Scroll { .. },
				},
				Some(Command::Event {
					node: queued,
					event: queued_event @ NativeEvent::Scroll { .. },
				}),
			) if node == queued => {
				if let Command::Event { event, .. } = command {
					*queued_event = event;
				}
			}
			(
				Command::Event {
					node,
					event: NativeEvent::Pointer(next),
				},
				Some(Command::Event {
					node: queued,
					event: NativeEvent::Pointer(prev),
				}),
			) if node == queued
				&& next.phase == leptoskit_native::PointerPhase::Move
				&& prev.phase == leptoskit_native::PointerPhase::Move
				&& next.pointer_id == prev.pointer_id =>
			{
				*prev = *next;
			}

			(Command::Wake, Some(Command::Wake))
			| (Command::BackgroundWake, Some(Command::BackgroundWake)) => {}
			_ => {
				if let Command::Event { event, .. } = &command {
					state.unsettled.send(event);
				}

				state.commands.push_back(command);
			}
		}

		drop(state);
		self.wake_guest();
	}

	/// Sends a key press and waits up to `limit` to hear whether the guest
	/// handled it.
	///
	/// While an earlier key has no answer the guest is busy, and this one is
	/// not waited for: a slow guest holds up the first key of a word, not
	/// every letter. The guest still hears each key.
	fn offer_key(&self, node: usize, event: NativeEvent, limit: Duration) -> bool {
		let mut state = self.lock();

		if state.stop || state.error.is_some() {
			return false;
		}

		let waits = state.keys.answered == state.keys.sent;
		state.keys.sent += 1;
		let turn = state.keys.sent;
		state.unsettled.send(&event);
		state.commands.push_back(Command::Key { node, event });
		drop(state);
		self.wake_guest();

		if !waits {
			return false;
		}

		let (state, _) = self
			.key_answered
			.wait_timeout_while(self.lock(), limit, |state| {
				state.keys.answered < turn && state.error.is_none()
			})
			.unwrap_or_else(PoisonError::into_inner);

		state.keys.answered >= turn && state.keys.handled
	}

	/// Says whether the guest handled the oldest key without an answer.
	fn answer_key(&self, handled: bool) {
		let mut state = self.lock();
		state.keys.answered += 1;
		state.keys.handled = handled;
		drop(state);
		self.key_answered.notify_all();
	}

	fn post_frame(&self, frame: Frame) {
		let mut state = self.lock();

		if state.stop {
			return;
		}

		state.frame = Some(frame);
		drop(state);
		self.wake_guest();
	}

	/// The commands and frame to run next, or `None` once asked to stop.
	fn next_batch(&self) -> Option<(VecDeque<Command>, Option<Frame>)> {
		let mut state = self.lock();

		while !state.stop && state.commands.is_empty() && state.frame.is_none() && !state.refill {
			state = self
				.work_ready
				.wait(state)
				.unwrap_or_else(PoisonError::into_inner);
		}

		if state.stop {
			return None;
		}

		state.refill = false;
		self.work.store(false, Ordering::Release);
		Some((std::mem::take(&mut state.commands), state.frame.take()))
	}

	/// Tells the UI thread to look, unless it has not looked since the last
	/// time.
	fn notify(&self) {
		if !self.notified.swap(true, Ordering::AcqRel) {
			// SAFETY: The platform keeps the context alive until `release`,
			// which runs only after this thread has exited.
			unsafe { (self.notifier.notify)(self.notifier.context as *mut c_void) };
		}
	}

	/// Records the first failure. The guest takes no more commands.
	fn fail(&self, message: String) {
		self.lock().error.get_or_insert(message);
		self.failed.store(true, Ordering::Release);
		self.key_answered.notify_all();
		self.notify();
	}
}

/// Lends an app to a new guest thread. Returns null, leaving the app and the
/// callbacks' context with the caller, when either callback is null or the
/// thread cannot start.
///
/// Create the app, register its plugins, set its text measurer, enable its
/// frames and timers, and activate its service first: from here until
/// [`lk_guest_stop`] returns, do not pass the app to any other function.
///
/// # Safety
/// `app` is a live app the caller owns and stops touching. `context` stays
/// valid for both callbacks until `release` runs.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lk_guest_spawn(app: *mut App, callbacks: GuestCallbacks) -> *mut Guest {
	let (Some(notify), Some(release)) = (callbacks.notify, callbacks.release) else {
		return ptr::null_mut();
	};

	if app.is_null() {
		return ptr::null_mut();
	}

	let shared = Arc::new(Shared::new(Notifier {
		context: callbacks.context as usize,
		notify,
		release,
	}));
	let wake = Arc::clone(&shared);
	// SAFETY: The app is this call's alone until it is lent below.
	unsafe { app.as_mut() }
		.expect("the caller lends a live app")
		.with_host(|host| host.set_timer_wake(move || wake.post(Command::Wake)));
	// SAFETY: As above.
	let lifecycle = unsafe { &*app }.lifecycle().clone();
	let lent = LentApp(app);
	let thread = std::thread::Builder::new()
		.name("leptoskit-guest".into())
		.spawn({
			let shared = Arc::clone(&shared);
			move || lent.run(&shared)
		});

	match thread {
		Ok(thread) => Box::into_raw(Box::new(Guest {
			shared,
			thread,
			lifecycle,
		})),
		Err(_) => ptr::null_mut(),
	}
}

/// Stops the guest thread and gives the app back. Waits for the step in
/// progress, then for the guest to release its Rive players on its own
/// thread, then runs the `release` callback. Commands still queued and
/// requests never taken are dropped. Returns 0, or -1 when the guest thread
/// panicked outside a step; either way the app is the caller's again, to
/// close.
///
/// # Safety
/// `guest` is null or a live guest from [`lk_guest_spawn`], stopped once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lk_guest_stop(guest: *mut Guest) -> i32 {
	if guest.is_null() {
		return -1;
	}

	// SAFETY: The caller returns the allocation from `lk_guest_spawn` once.
	let guest = unsafe { Box::from_raw(guest) };
	guest.shared.lock().stop = true;
	guest.shared.wake_guest();
	let joined = guest.thread.join();
	let notifier = &guest.shared.notifier;
	// SAFETY: The guest thread has exited, so no notification can follow.
	unsafe { (notifier.release)(notifier.context as *mut c_void) };

	if joined.is_ok() { 0 } else { -1 }
}

/// Acknowledges a notification. Call it on the UI thread before taking what
/// the guest posted, so anything posted afterwards notifies again.
///
/// # Safety
/// `guest` is null or live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lk_guest_ack(guest: *const Guest) {
	// SAFETY: The caller lends a live guest.
	if let Some(guest) = unsafe { guest.as_ref() } {
		guest.shared.notified.store(false, Ordering::Release);
	}
}

/// Starts the guest at a viewport size, in layout units.
///
/// # Safety
/// `guest` is null or live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lk_guest_start(guest: *const Guest, width: f32, height: f32) -> i32 {
	// SAFETY: The caller lends a live guest.
	unsafe { post(guest, Command::Start { width, height }) }
}

/// Lays the screen out again for a new viewport or appearance.
///
/// # Safety
/// `guest` is null or live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lk_guest_resize(
	guest: *const Guest,
	width: f32,
	height: f32,
	dark: bool,
) -> i32 {
	// SAFETY: The caller lends a live guest.
	unsafe {
		post(
			guest,
			Command::Resize {
				width,
				height,
				dark,
			},
		)
	}
}

/// Shows text `factor` times its usual size, as the person chose for their
/// device, where 1 is the platform's standard size. Call it before
/// [`lk_guest_start`] and again when the setting changes. A host that scales
/// text itself, as Android does with scaled pixels, must not call it.
///
/// # Safety
/// `guest` is null or live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lk_guest_set_text_scale(guest: *const Guest, factor: f32) -> i32 {
	// SAFETY: The caller keeps the guest live for this call.
	unsafe { post(guest, Command::TextScale(factor)) }
}

/// Measures all text again, once the person turned bold text on or off, which
/// changes the system's fonts. A guest that hasn't started measures with the
/// new fonts anyway.
///
/// # Safety
/// `guest` is null or live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lk_guest_fonts_changed(guest: *const Guest) -> i32 {
	// SAFETY: The caller keeps the guest live for this call.
	unsafe { post(guest, Command::FontsChanged) }
}

/// Sends an event, as [`super::lk_app_event`] describes it, for the guest to
/// dispatch. A scroll replaces the previous scroll of the same view while
/// the guest has not taken it. A malformed event fails the guest.
///
/// # Safety
/// `guest` is null or live; `text` addresses `len` bytes, null only when 0.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lk_guest_event(
	guest: *const Guest,
	node: usize,
	kind: u32,
	text: *const u8,
	len: usize,
) -> i32 {
	// SAFETY: The caller lends a live guest and the event's text.
	let (Some(guest), event) = (unsafe { guest.as_ref() }, unsafe {
		super::decode_event(kind, text, len)
	}) else {
		return -1;
	};

	match event {
		Ok(event) => {
			guest.shared.post(Command::Event { node, event });
			0
		}
		Err(error) => {
			let message = format!("event {kind} for view {node}: {error}");
			log::error!(target: leptoskit_log::target::BRIDGE, "{message}");
			guest.shared.fail(message);
			-1
		}
	}
}

/// Offers a key press to the guest before a control acts on it, at the focused
/// node or the root, and waits a moment for the answer: 1 when the guest
/// handled it and the control should not see it, 0 when the control may have
/// it, -1 for a malformed key, which fails the guest. Text is a `KeyPress` as
/// JSON. `typing` says that the key writes a character in a text field.
///
/// A guest that is busy does not hold the key up for long. It hears the key
/// later, and the control has it already.
///
/// # Safety
/// `guest` is null or live; `text` addresses `len` bytes, null only when 0.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lk_guest_key(
	guest: *const Guest,
	node: usize,
	text: *const u8,
	len: usize,
	typing: bool,
) -> i32 {
	// SAFETY: The caller lends a live guest and the key's text.
	let (Some(guest), event) = (unsafe { guest.as_ref() }, unsafe {
		super::decode_event(super::KEY, text, len)
	}) else {
		return -1;
	};

	match event {
		Ok(event) => {
			let limit = if typing { TYPING_WAIT } else { KEY_WAIT };
			i32::from(guest.shared.offer_key(node, event, limit))
		}
		Err(error) => {
			let message = format!("key press for view {node}: {error}");
			log::error!(target: leptoskit_log::target::BRIDGE, "{message}");
			guest.shared.fail(message);
			-1
		}
	}
}

/// Whether the guest has finished every event it was sent (1) or not (0). -1
/// for a null guest.
///
/// A text field shows what a person types before the guest answers, so until
/// this is 1 its text is newer than the value the guest last rendered. Read
/// this after [`lk_guest_ack`] and before taking the transactions: when it is
/// 1, they hold every answer, and after applying them a field whose text still
/// differs from its value was refused or rewritten. A notification follows
/// once the events after a text edit are settled, even when they changed
/// nothing.
///
/// # Safety
/// `guest` is null or live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lk_guest_events_settled(guest: *const Guest) -> i32 {
	// SAFETY: The caller lends a live guest.
	unsafe { guest.as_ref() }.map_or(-1, |guest| {
		i32::from(guest.shared.lock().unsettled.events == 0)
	})
}

/// Delivers a display frame from the platform's display link. A frame the
/// guest has not taken yet is replaced, so a slow guest skips to the newest.
///
/// # Safety
/// `guest` is null or live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lk_guest_frame(
	guest: *const Guest,
	timestamp_ns: u64,
	period_ns: u64,
) -> i32 {
	// SAFETY: The caller lends a live guest.
	let Some(guest) = (unsafe { guest.as_ref() }) else {
		return -1;
	};
	guest.shared.post_frame(Frame {
		timestamp_ns,
		period_ns,
	});
	0
}

/// Whether the guest waits for a display frame (1) or not (0). Run the
/// display link only while this is 1; a notification follows each change.
///
/// # Safety
/// `guest` is null or live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lk_guest_frame_requested(guest: *const Guest) -> i32 {
	// SAFETY: The caller lends a live guest.
	unsafe { flag(guest, |shared| &shared.frame_wanted) }
}

/// Reports the app's lifecycle, as [`super::lk_app_enable_lifecycle`]
/// describes it. Rust plugins see it before this returns; the guest's calls
/// waiting for a change are answered on its own thread.
///
/// # Safety
/// `guest` is null or live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lk_guest_set_lifecycle(guest: *const Guest, state: i32) -> i32 {
	// SAFETY: The caller lends a live guest.
	let (Some(guest), Some(state)) = (unsafe { guest.as_ref() }, super::decode_app_state(state))
	else {
		return -1;
	};

	if guest.lifecycle.set(state) {
		guest.shared.post(Command::Lifecycle(state));
	}

	0
}

/// Runs a guest step for a service or async plugin that has work.
///
/// # Safety
/// `guest` is null or live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lk_guest_wake(guest: *const Guest) -> i32 {
	// SAFETY: The caller lends a live guest.
	unsafe { post(guest, Command::Wake) }
}

/// Runs a guest step for a platform background tick, marking the wake reason so
/// the app's service can tell it from an ordinary app call.
///
/// # Safety
/// `guest` is null or live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lk_guest_wake_background(guest: *const Guest) -> i32 {
	// SAFETY: The caller lends a live guest.
	unsafe { post(guest, Command::BackgroundWake) }
}

/// Offers the platform's Back, such as Android's Back gesture or button, to
/// the guest's optional `leptoskit_system_back` export. The guest answers on
/// its own thread: after a notification, take the answer with
/// [`lk_guest_take_system_back`]. Offers are answered in the order they were
/// made. A guest that fails or stops first never answers.
///
/// # Safety
/// `guest` is null or live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lk_guest_system_back(guest: *const Guest) -> i32 {
	// SAFETY: The caller lends a live guest.
	unsafe { post(guest, Command::SystemBack) }
}

/// No answer to [`lk_guest_system_back`] is waiting.
pub const SYSTEM_BACK_NONE: i32 = 0;
/// The guest went back: the platform stays where it is.
pub const SYSTEM_BACK_WENT_BACK: i32 = 1;
/// The guest had nothing to go back to, or does not export
/// `leptoskit_system_back`: the platform leaves, as Back does when nothing
/// handles it.
pub const SYSTEM_BACK_LEAVE: i32 = 2;

/// Takes the oldest answer to [`lk_guest_system_back`]:
/// [`SYSTEM_BACK_WENT_BACK`], [`SYSTEM_BACK_LEAVE`], or [`SYSTEM_BACK_NONE`]
/// when none is waiting. -1 for a null guest.
///
/// # Safety
/// `guest` is null or live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lk_guest_take_system_back(guest: *const Guest) -> i32 {
	// SAFETY: The caller lends a live guest.
	let Some(guest) = (unsafe { guest.as_ref() }) else {
		return -1;
	};

	match guest.shared.lock().system_back.pop_front() {
		Some(true) => SYSTEM_BACK_WENT_BACK,
		Some(false) => SYSTEM_BACK_LEAVE,
		None => SYSTEM_BACK_NONE,
	}
}

/// Completes a platform plugin call, as `lk_bridge_complete` does: `error` 0
/// with the reply's bytes, which are copied, or a plugin error code.
///
/// # Safety
/// `guest` is null or live; `data` addresses `len` bytes, null only when 0.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lk_guest_complete(
	guest: *const Guest,
	id: u64,
	error: i32,
	data: *const u8,
	len: usize,
) -> i32 {
	let reply = if error != 0 {
		Err(Error::from_status(-i64::from(error) - 1))
	} else if len == 0 {
		Ok(Bytes::new())
	} else if data.is_null() {
		Err(Error::InvalidArgument)
	} else {
		// SAFETY: The caller lends `len` readable bytes, copied here.
		Ok(Bytes::copy_from_slice(unsafe {
			std::slice::from_raw_parts(data, len)
		}))
	};

	// SAFETY: The caller lends a live guest.
	unsafe {
		post(
			guest,
			Command::Complete {
				id: CallId(id),
				reply,
			},
		)
	}
}

/// Completes a call with a worker's or async job's reply, moving its bytes.
/// The reply is consumed on every path.
///
/// # Safety
/// `guest` is null or live; `reply` uniquely owns an unreleased reply.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lk_guest_complete_worker(
	guest: *const Guest,
	id: u64,
	reply: *mut WorkerReply,
) -> i32 {
	if reply.is_null() {
		return -1;
	}

	// SAFETY: The caller relinquishes the reply on every path.
	let reply = unsafe { Box::from_raw(reply) };
	// SAFETY: The caller lends a live guest.
	unsafe {
		post(
			guest,
			Command::CompleteWorker {
				id: CallId(id),
				reply,
			},
		)
	}
}

/// Takes the oldest transaction, in the binary form `lk_app_render_binary`
/// sends. Apply them in order. An empty buffer means none is waiting.
///
/// # Safety
/// `guest` is null or live. Release the returned buffer once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lk_guest_take_render(guest: *const Guest) -> Buffer {
	// SAFETY: The caller lends a live guest.
	let transaction =
		unsafe { guest.as_ref() }.and_then(|guest| guest.shared.lock().transactions.pop_front());
	Buffer::new(transaction.unwrap_or_default())
}

/// Takes the next platform plugin call: 1 when one was written to `out`, 0
/// when none is waiting. A call for a worker or async Rust plugin comes with
/// its job in `worker` or `job`, otherwise null; run or release it as
/// `lk_app_worker` and `lk_app_async` describe, and release the request's
/// payload as `lk_app_next_request` does.
///
/// # Safety
/// `guest` is null or live; the outputs are writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lk_guest_next_request(
	guest: *const Guest,
	out: *mut NativeRequest,
	worker: *mut *mut RustWorker,
	job: *mut *mut AsyncJob,
) -> i32 {
	// SAFETY: The caller lends a live guest.
	let Some(guest) = (unsafe { guest.as_ref() }) else {
		return -1;
	};

	if out.is_null() || worker.is_null() || job.is_null() {
		return -1;
	}

	let mut state = guest.shared.lock();
	let Some(request) = state.requests.pop_front() else {
		return 0;
	};
	let refill = std::mem::take(&mut state.requests_capped);
	state.refill |= refill;
	drop(state);

	if refill {
		guest.shared.wake_guest();
	}

	let (request, taken_worker, taken_job) = request.into_parts();
	// SAFETY: The caller lends writable storage for each output.
	unsafe {
		out.write(request);
		worker.write(taken_worker);
		job.write(taken_job);
	}
	1
}

/// Takes the next cancelled call's ID, or 0 when none is waiting.
///
/// # Safety
/// `guest` is null or live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lk_guest_next_cancelled(guest: *const Guest) -> i64 {
	// SAFETY: The caller lends a live guest.
	unsafe { guest.as_ref() }
		.and_then(|guest| guest.shared.lock().cancelled.pop_front())
		.map_or(0, |id| i64::try_from(id).unwrap_or(-1))
}

/// Whether the guest owns Rive scenes, including paused ones (1) or not (0).
///
/// # Safety
/// `guest` is null or live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lk_guest_has_rive(guest: *const Guest) -> i32 {
	// SAFETY: The caller lends a live guest.
	unsafe { flag(guest, |shared| &shared.has_rive) }
}

/// Asks the guest to advance its Rive scenes. `visible` lists the Rive views
/// the UI thread can see; frames come back through
/// [`lk_guest_take_rive_frame`]. Returns whether the last tick the guest ran
/// wanted another (1) or not (0), or -1 for invalid input. Flags: bit 0 =
/// active visible window, bit 1 = reduced motion.
///
/// # Safety
/// `guest` is null or live; `visible` addresses `count` IDs, null only
/// when 0.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lk_guest_rive_tick(
	guest: *const Guest,
	elapsed: f64,
	scale: f32,
	flags: u32,
	visible: *const usize,
	count: usize,
) -> i32 {
	// SAFETY: The caller lends a live guest.
	let Some(guest) = (unsafe { guest.as_ref() }) else {
		return -1;
	};

	if !elapsed.is_finite()
		|| elapsed < 0.0
		|| !scale.is_finite()
		|| scale <= 0.0
		|| flags & !3 != 0
		|| (visible.is_null() && count != 0)
	{
		return -1;
	}

	#[cfg(all(feature = "rive", not(target_arch = "wasm32")))]
	{
		let visible = if count == 0 {
			Vec::new()
		} else {
			// SAFETY: The caller lends `count` readable IDs.
			unsafe { std::slice::from_raw_parts(visible, count) }.to_vec()
		};

		guest.shared.post(Command::RiveTick {
			elapsed: Duration::from_secs_f64(elapsed.min(0.1)),
			environment: RiveEnvironment {
				scale,
				active: flags & 1 != 0,
				reduced_motion: flags & 2 != 0,
			},
			visible,
		});
	}
	i32::from(guest.shared.rive_pending.load(Ordering::Acquire))
}

/// Takes the next rendered Rive frame: its RGBA pixels, premultiplied, with
/// the view and size written to the outputs. An empty buffer means none is
/// waiting. Only the newest frame of each view is kept.
///
/// # Safety
/// `guest` is null or live; the outputs are writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lk_guest_take_rive_frame(
	guest: *const Guest,
	node: *mut usize,
	width: *mut u32,
	height: *mut u32,
) -> Buffer {
	// SAFETY: The caller lends a live guest.
	let image = unsafe { guest.as_ref() }.and_then(|guest| guest.shared.lock().rive_images.pop());

	let Some(image) = image.filter(|_| !node.is_null() && !width.is_null() && !height.is_null())
	else {
		return Buffer::new(Bytes::new());
	};
	// SAFETY: The caller lends writable storage for each output.
	unsafe {
		node.write(image.node);
		width.write(image.width);
		height.write(image.height);
	}
	Buffer::new(image.pixels.into())
}

/// Whether the guest has failed (1) or not (0). Read why with
/// [`lk_guest_error`], then stop it.
///
/// # Safety
/// `guest` is null or live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lk_guest_failed(guest: *const Guest) -> i32 {
	// SAFETY: The caller lends a live guest.
	unsafe { flag(guest, |shared| &shared.failed) }
}

/// Copies why the guest failed, or nothing when it has not.
///
/// # Safety
/// `guest` is null or live. Release the returned buffer once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lk_guest_error(guest: *const Guest) -> Buffer {
	// SAFETY: The caller lends a live guest.
	let message = unsafe { guest.as_ref() }.map_or_else(
		|| "invalid guest".to_owned(),
		|guest| guest.shared.lock().error.clone().unwrap_or_default(),
	);
	Buffer::new(message.into())
}

/// # Safety
/// `guest` is null or live.
unsafe fn post(guest: *const Guest, command: Command) -> i32 {
	// SAFETY: The caller lends a live guest.
	match unsafe { guest.as_ref() } {
		Some(guest) => {
			guest.shared.post(command);
			0
		}
		None => -1,
	}
}

/// # Safety
/// `guest` is null or live.
unsafe fn flag(guest: *const Guest, flag: impl FnOnce(&Shared) -> &AtomicBool) -> i32 {
	// SAFETY: The caller lends a live guest.
	unsafe { guest.as_ref() }.map_or(-1, |guest| {
		i32::from(flag(&guest.shared).load(Ordering::Acquire))
	})
}

impl LentApp {
	/// The guest thread's loop: wait for work, run it, post what came of it.
	fn run(self, shared: &Shared) {
		raise_priority();
		// SAFETY: See `LentApp`: the app is this thread's alone until it exits.
		run(unsafe { &mut *self.0 }, shared);
	}
}

fn run(app: &mut App, shared: &Shared) {
	let mut awaiting_reply = false;

	loop {
		if awaiting_reply {
			shared.spin(SPIN);
		}

		let Some((commands, frame)) = shared.next_batch() else {
			break;
		};

		// A failed guest drops what it is sent until it is stopped.
		if shared.failed.load(Ordering::Acquire) {
			awaiting_reply = false;
			continue;
		}

		let outcome =
			std::panic::catch_unwind(AssertUnwindSafe(|| step(app, shared, commands, frame)));

		awaiting_reply = match outcome {
			Ok(Ok(handed_out)) => handed_out,
			Ok(Err(message)) => {
				shared.fail(message);
				false
			}
			Err(panic) => {
				// The panic hook logged where; this says what it stopped.
				let message = format!(
					"the guest thread panicked: {}",
					panic_message(panic.as_ref())
				);
				log::error!(target: leptoskit_log::target::BRIDGE, "{message}");
				shared.fail(message);
				false
			}
		};
	}

	// Rive players must be dropped on the thread that created them.
	#[cfg(all(feature = "rive", not(target_arch = "wasm32")))]
	if let Some(host) = app.host.as_mut() {
		let _ = std::panic::catch_unwind(AssertUnwindSafe(|| host.release_rive_players()));
	}
}

/// What a caught panic said.
fn panic_message(payload: &(dyn std::any::Any + Send)) -> &str {
	payload
		.downcast_ref::<&str>()
		.copied()
		.or_else(|| payload.downcast_ref::<String>().map(String::as_str))
		.unwrap_or("a panic without a message")
}

/// Offers the guest a key press the UI thread waits for, and answers at once:
/// before the step renders what the key changed.
fn hear_key(app: &mut App, shared: &Shared, node: usize, event: &NativeEvent) -> i32 {
	let status = app.offer_event(node, event);
	shared.answer_key(status == 1);

	status
}

struct BatchOutcome {
	rive_images: Vec<RiveImage>,
	rive_pending: Option<bool>,
	system_back: Vec<bool>,
}

/// Applies one drained command batch in order, batching consecutive plugin
/// completion wakeups until a command that depends on settled guest state or
/// the end of the batch.
fn apply_commands(
	app: &mut App,
	shared: &Shared,
	commands: VecDeque<Command>,
) -> Result<BatchOutcome, String> {
	#[cfg(all(feature = "rive", not(target_arch = "wasm32")))]
	let mut rive_images = Vec::new();
	#[cfg(not(all(feature = "rive", not(target_arch = "wasm32"))))]
	let rive_images: Vec<RiveImage> = Vec::new();
	#[cfg(all(feature = "rive", not(target_arch = "wasm32")))]
	let mut rive_pending = None;
	#[cfg(not(all(feature = "rive", not(target_arch = "wasm32"))))]
	let rive_pending: Option<bool> = None;
	let mut system_back = Vec::new();
	let mut completions_pending = false;

	for command in commands {
		if !command.defers_completion_wake() && flush_completions(app, &mut completions_pending) < 0
		{
			return Err(app.error.clone());
		}

		let status = match command {
			Command::Start { width, height } => app.start(width, height),
			Command::Resize {
				width,
				height,
				dark,
			} => app.resize(width, height, dark),
			Command::TextScale(factor) => app.set_text_scale(factor),
			Command::FontsChanged => app.fonts_changed(),
			Command::Event { node, event } => app.dispatch_event(node, &event),
			Command::Key { node, event } => hear_key(app, shared, node, &event),
			Command::Complete { id, reply } => complete(app, id, reply, &mut completions_pending),
			Command::CompleteWorker { id, reply } => {
				complete_worker(app, id, *reply, &mut completions_pending)
			}
			Command::Wake => 0,
			Command::BackgroundWake => {
				app.set_service_wake_reason(super::ServiceWakeReason::Background);
				0
			}
			Command::Lifecycle(state) => app.deliver_lifecycle(state),
			Command::SystemBack => {
				let status = app.system_back();

				if status >= 0 {
					system_back.push(status == 1);
				}

				status
			}
			#[cfg(all(feature = "rive", not(target_arch = "wasm32")))]
			Command::RiveTick {
				elapsed,
				environment,
				visible,
			} => {
				let mut presenter = Snapshot {
					visible: &visible,
					images: &mut rive_images,
				};

				match app
					.host_mut()
					.tick_rive_with(elapsed, environment, &mut presenter)
				{
					Ok(pending) => {
						rive_pending = Some(pending);
						0
					}
					Err(error) => {
						app.fail(format!("Rive: {error}"));
						-1
					}
				}
			}
		};

		if status < 0 {
			return Err(app.error.clone());
		}
	}

	if flush_completions(app, &mut completions_pending) < 0 {
		return Err(app.error.clone());
	}

	Ok(BatchOutcome {
		rive_images,
		rive_pending,
		system_back,
	})
}

/// Runs one batch of commands and the frame, then does what a UI-thread pump
/// does: poll the service, move cancellations and native requests to the
/// outbox, and render. Returns whether it handed the platform a call.
fn step(
	app: &mut App,
	shared: &Shared,
	commands: VecDeque<Command>,
	frame: Option<Frame>,
) -> Result<bool, String> {
	let events = events_in(&commands);

	if app.poll_timers() < 0 {
		return Err(app.error.clone());
	}

	let BatchOutcome {
		rive_images,
		rive_pending,
		system_back,
	} = apply_commands(app, shared, commands)?;

	if let Some(frame) = frame
		&& app.deliver_frame(frame) < 0
	{
		return Err(app.error.clone());
	}

	if app.poll_service().is_err() {
		return Err(app.error.clone());
	}

	let mut cancelled = Vec::new();

	while let Some(id) = app.next_cancelled() {
		cancelled.push(id.0);
	}

	let room = MAX_WAITING_REQUESTS.saturating_sub(shared.lock().requests.len());
	let mut requests = Vec::new();
	let mut capped = false;
	let mut more = false;

	loop {
		if requests.len() == room {
			capped = true;
			break;
		}

		match app.next_platform_request() {
			Err(()) => return Err(app.error.clone()),
			Ok(NextRequest::Idle) => break,
			// Render what the answered Rust calls changed, then run again.
			Ok(NextRequest::Yield) => {
				more = true;
				break;
			}
			Ok(NextRequest::Platform(request)) => requests.push(platform_request(app, request)),
		}
	}

	let transaction = if app.render_pending() {
		let bytes = app
			.encode_render(|root, mutations| {
				binary::encode(root, mutations, MAX_TRANSACTION_BYTES)
					.map_err(|error| error.to_string())
			})
			.ok_or_else(|| app.error.clone())?;
		Some(Bytes::from(bytes))
	} else {
		None
	};

	let frame_wanted = app.wants_frame();
	#[cfg(all(feature = "rive", not(target_arch = "wasm32")))]
	let has_rive = app
		.host
		.as_ref()
		.is_some_and(leptoskit_wasm::WasmHost::has_rive_players);
	#[cfg(not(all(feature = "rive", not(target_arch = "wasm32"))))]
	let has_rive = false;
	let flags_changed = shared.frame_wanted.swap(frame_wanted, Ordering::AcqRel)
		!= frame_wanted
			| (shared.has_rive.swap(has_rive, Ordering::AcqRel) != has_rive)
			| rive_pending.is_some_and(|pending| {
				shared.rive_pending.swap(pending, Ordering::AcqRel) != pending
			});
	let handed_out = !requests.is_empty();
	let posted = transaction.is_some()
		|| handed_out
		|| !cancelled.is_empty()
		|| !rive_images.is_empty()
		|| !system_back.is_empty();

	let mut state = shared.lock();
	state.transactions.extend(transaction);
	state.requests.extend(requests);
	state.requests_capped |= capped;
	state.cancelled.extend(cancelled);
	state.system_back.extend(system_back);

	for image in rive_images {
		state.rive_images.retain(|queued| queued.node != image.node);
		state.rive_images.push(image);
	}

	state.refill |= more;
	let edit_settled = state.unsettled.finish(events);
	drop(state);

	if posted || flags_changed || edit_settled {
		shared.notify();
	}

	Ok(handed_out)
}

fn events_in(commands: &VecDeque<Command>) -> usize {
	commands
		.iter()
		.filter(|command| matches!(command, Command::Event { .. } | Command::Key { .. }))
		.count()
}

/// Completes a platform plugin call without waking the guest yet, so
/// consecutive completions in the same step share one `wake_plugins()` pass.
/// If the bridge's buffered-reply budget is full while earlier completions are
/// pending, wakes the guest first so it can drain them. A call the guest
/// stopped waiting for is ignored, as the UI-thread runtimes ignore it.
fn complete(app: &mut App, id: CallId, reply: Result<Bytes, Error>, pending: &mut bool) -> i32 {
	if *pending
		&& let Ok(bytes) = &reply
		&& app.host_mut().plugins().check_reply(id, bytes.len()) == Err(Error::Busy)
		&& flush_completions(app, pending) < 0
	{
		return -1;
	}

	let bridge = app.host_mut().plugins();
	let reply = reply.and_then(|bytes| bridge.check_reply(id, bytes.len()).map(|()| bytes));
	let completed = bridge.complete(id, reply);
	record_completion(app, completed, pending)
}

fn complete_worker(app: &mut App, id: CallId, reply: WorkerReply, pending: &mut bool) -> i32 {
	if *pending
		&& let Ok(ok_reply) = &reply.0
		&& app
			.host_mut()
			.plugins()
			.check_reply(id, ok_reply.bytes().len())
			== Err(Error::Busy)
		&& flush_completions(app, pending) < 0
	{
		return -1;
	}

	let completed = app.host_mut().plugins().complete_reply(id, reply.0);
	record_completion(app, completed, pending)
}

/// Records one completion so the guest wakes once for the batch.
fn record_completion(app: &mut App, completed: Result<(), Error>, pending: &mut bool) -> i32 {
	match completed {
		Ok(()) => {
			*pending = true;
			0
		}
		Err(Error::InvalidCall) => 0,
		Err(error) => {
			app.fail(format!("complete a platform plugin call: {error:?}"));
			-1
		}
	}
}

/// Lets the guest run once for any completions registered since the last wakeup.
fn flush_completions(app: &mut App, pending: &mut bool) -> i32 {
	if !std::mem::replace(pending, false) {
		return 0;
	}

	let result = app.host_mut().wake_plugins();
	app.record(result)
}

/// Resolves a call for a worker or async Rust plugin into its job here, on
/// the app's thread, so the UI thread can run it without the app.
fn platform_request(app: &mut App, request: leptoskit_bridge::Request) -> PlatformRequest {
	let request = NativeRequest::new(request);
	// SAFETY: The app is this thread's, and the request's payload is live.
	let worker = unsafe { super::lk_app_worker(app, &raw const request) };
	let job = if worker.is_null() {
		// SAFETY: As above.
		unsafe { super::lk_app_async(app, &raw const request) }
	} else {
		ptr::null_mut()
	};

	PlatformRequest {
		request,
		worker,
		job,
	}
}

/// Presents Rive frames into owned copies, for the UI thread to show, and
/// answers visibility from the UI thread's last look.
#[cfg(all(feature = "rive", not(target_arch = "wasm32")))]
struct Snapshot<'a> {
	visible: &'a [usize],
	images: &'a mut Vec<RiveImage>,
}

#[cfg(all(feature = "rive", not(target_arch = "wasm32")))]
impl RivePresenter for Snapshot<'_> {
	fn visible(&mut self, id: NodeId) -> bool {
		self.visible.contains(&id.index())
	}

	fn present(&mut self, id: NodeId, frame: &RiveFrame<'_>) -> Result<(), RiveError> {
		self.images.retain(|image| image.node != id.index());
		self.images.push(RiveImage {
			node: id.index(),
			width: frame.width(),
			height: frame.height(),
			pixels: frame.bytes().to_vec(),
		});
		Ok(())
	}
}

/// Gives the guest thread the scheduling of threads that draw: it builds
/// every frame the UI thread shows. The request is a hint the system may
/// refuse; the guest works the same at any priority.
fn raise_priority() {
	#[cfg(any(target_os = "ios", target_os = "macos"))]
	{
		unsafe extern "C" {
			fn pthread_set_qos_class_self_np(class: u32, relative_priority: i32) -> i32;
		}
		/// `QOS_CLASS_USER_INTERACTIVE`.
		const USER_INTERACTIVE: u32 = 0x21;
		// SAFETY: Changes only the calling thread's quality of service.
		unsafe { pthread_set_qos_class_self_np(USER_INTERACTIVE, 0) };
	}

	#[cfg(target_os = "android")]
	{
		unsafe extern "C" {
			fn setpriority(which: i32, who: u32, priority: i32) -> i32;
		}
		/// `PRIO_PROCESS`: with `who` 0, the calling thread on Linux.
		const PRIO_PROCESS: i32 = 0;
		/// `THREAD_PRIORITY_DISPLAY`.
		const DISPLAY: i32 = -4;
		// SAFETY: Changes only the calling thread's nice value.
		unsafe { setpriority(PRIO_PROCESS, 0, DISPLAY) };
	}
}

#[cfg(test)]
mod routing_tests;

#[cfg(test)]
mod tests {
	use super::*;

	unsafe extern "C" fn ignore(_: *mut c_void) {}

	fn shared() -> Shared {
		Shared::new(Notifier {
			context: 0,
			notify: ignore,
			release: ignore,
		})
	}

	fn scroll(node: usize, offset_y: f32) -> Command {
		Command::Event {
			node,
			event: NativeEvent::Scroll {
				offset_x: 0.0,
				offset_y,
			},
		}
	}

	fn describe(command: &Command) -> String {
		match command {
			Command::Event {
				node,
				event: NativeEvent::Scroll { offset_y, .. },
			} => format!("scroll {node} {offset_y}"),
			Command::Event { node, .. } => format!("event {node}"),
			Command::Wake => "wake".into(),
			Command::BackgroundWake => "background wake".into(),
			_ => "other".into(),
		}
	}

	#[test]
	fn a_scroll_replaces_the_queued_scroll_of_its_view_only() {
		let shared = shared();
		shared.post(scroll(1, 10.0));
		shared.post(scroll(1, 20.0));
		shared.post(scroll(2, 5.0));
		shared.post(scroll(1, 30.0));
		shared.post(Command::Event {
			node: 1,
			event: NativeEvent::Press,
		});
		shared.post(scroll(1, 40.0));
		shared.post(Command::Wake);

		shared.post(Command::Wake);

		let (commands, _) = shared.next_batch().unwrap();
		let commands: Vec<String> = commands.iter().map(describe).collect();
		assert_eq!(
			commands,
			[
				"scroll 1 20",
				"scroll 2 5",
				"scroll 1 30",
				"event 1",
				"scroll 1 40",
				"wake"
			]
		);
	}

	#[test]
	fn the_newest_frame_replaces_one_not_yet_delivered() {
		let shared = shared();

		for timestamp_ns in [1, 2, 3] {
			shared.post_frame(Frame {
				timestamp_ns,
				period_ns: 16,
			});
		}

		let (commands, frame) = shared.next_batch().unwrap();
		assert!(commands.is_empty());
		assert_eq!(frame.map(|frame| frame.timestamp_ns), Some(3));
	}

	#[test]
	fn a_stopped_guest_takes_nothing_more() {
		let shared = shared();
		shared.lock().stop = true;
		shared.post(Command::Wake);
		shared.post_frame(Frame {
			timestamp_ns: 1,
			period_ns: 16,
		});

		assert!(shared.next_batch().is_none());
		assert!(shared.lock().commands.is_empty());
	}

	const COUNT_WAKES_GUEST: &[u8] = br#"(module
	 (import "leptoskit" "node_create" (func $create (param i64 i32)))
	 (import "leptoskit" "commit" (func $commit))
	 (import "leptoskit_plugins_v1" "resolve" (func $resolve (param i32 i32) (result i64)))
	 (import "leptoskit_plugins_v1" "submit" (func $submit (param i32 i32 i32 i32) (result i64)))
	 (memory (export "memory") 1)
	 (data (i32.const 0) "counter")
	 (func (export "leptoskit_main")
	   (call $create (i64.const 1) (i32.const 0))
	   (call $commit))
	 (func (export "leptoskit_event") (param i64 i32 i32 i32) (result i32)
	   (drop (call $submit (i32.wrap_i64 (call $resolve (i32.const 0) (i32.const 7))) (i32.const 1) (i32.const 0) (i32.const 0)))
	   i32.const 1)
	 (func (export "leptoskit_plugins_ready")
	   (drop (call $submit (i32.wrap_i64 (call $resolve (i32.const 0) (i32.const 7))) (i32.const 0) (i32.const 0) (i32.const 0))))
	)"#;

	fn start_running_call(app: &mut App, plugin: leptoskit_bridge::PluginId) -> CallId {
		app.with_host(|host| {
			let bridge = host.plugins();
			let id = bridge
				.submit(plugin, leptoskit_bridge::MethodId(0), Bytes::new())
				.unwrap();
			let request = bridge.next_request().unwrap();
			assert_eq!(request.id, id);
			id
		})
	}

	fn drain_counter_methods(shared: &Shared, counter: leptoskit_bridge::PluginId) -> Vec<u32> {
		shared
			.lock()
			.requests
			.drain(..)
			.filter(|req| req.request.plugin == counter.0)
			.map(|req| req.request.method)
			.collect()
	}

	#[test]
	fn consecutive_completions_batch_wake_plugins_and_preserve_ordering() {
		let mut app = App::new(COUNT_WAKES_GUEST).unwrap();
		let (platform, counter) = app.with_host(|host| {
			let bridge = host.plugins();
			let platform = bridge
				.register("platform", [leptoskit_bridge::MethodId(0)])
				.unwrap();
			bridge
				.grant(platform, leptoskit_bridge::MethodId(0), true)
				.unwrap();
			let counter = bridge
				.register(
					"counter",
					[leptoskit_bridge::MethodId(0), leptoskit_bridge::MethodId(1)],
				)
				.unwrap();
			bridge
				.grant(counter, leptoskit_bridge::MethodId(0), true)
				.unwrap();
			bridge
				.grant(counter, leptoskit_bridge::MethodId(1), true)
				.unwrap();
			(platform, counter)
		});
		let shared = shared();
		shared.post(Command::Start {
			width: 100.0,
			height: 100.0,
		});
		let (commands, frame) = shared.next_batch().unwrap();
		step(&mut app, &shared, commands, frame).unwrap();
		assert_eq!(drain_counter_methods(&shared, counter), Vec::<u32>::new());

		// Three consecutive completions (mixing Complete, Wake, and
		// CompleteWorker) share a single `wake_plugins()` call.
		let c1 = start_running_call(&mut app, platform);
		let c2 = start_running_call(&mut app, platform);
		let c3 = start_running_call(&mut app, platform);
		shared.post(Command::Complete {
			id: c1,
			reply: Ok(Bytes::from_static(b"one")),
		});
		shared.post(Command::Wake);
		shared.post(Command::Complete {
			id: c2,
			reply: Ok(Bytes::from_static(b"two")),
		});
		shared.post(Command::CompleteWorker {
			id: c3,
			reply: Box::new(WorkerReply(Ok(Bytes::from_static(b"three").into()))),
		});
		let (commands, frame) = shared.next_batch().unwrap();
		step(&mut app, &shared, commands, frame).unwrap();
		assert_eq!(drain_counter_methods(&shared, counter), [0]);
		for (id, expected) in [
			(c1, b"one".as_slice()),
			(c2, b"two".as_slice()),
			(c3, b"three".as_slice()),
		] {
			let result = app
				.with_host(|host| host.plugins().take_result(id).unwrap().unwrap())
				.unwrap();
			assert_eq!(result.as_ref(), expected);
		}

		// A UI event between two completions flushes the first batch before
		// dispatching the event, then wakes once more for the trailing batch.
		let c4 = start_running_call(&mut app, platform);
		let c5 = start_running_call(&mut app, platform);
		shared.post(Command::Complete {
			id: c4,
			reply: Ok(Bytes::from_static(b"before")),
		});
		shared.post(Command::Event {
			node: 0,
			event: NativeEvent::Press,
		});
		shared.post(Command::Complete {
			id: c5,
			reply: Ok(Bytes::from_static(b"after")),
		});
		let (commands, frame) = shared.next_batch().unwrap();
		step(&mut app, &shared, commands, frame).unwrap();
		assert_eq!(drain_counter_methods(&shared, counter), [0, 1, 0]);
		app.with_host(|host| {
			assert_eq!(
				host.plugins()
					.take_result(c4)
					.unwrap()
					.unwrap()
					.unwrap()
					.as_ref(),
				b"before"
			);
			assert_eq!(
				host.plugins()
					.take_result(c5)
					.unwrap()
					.unwrap()
					.unwrap()
					.as_ref(),
				b"after"
			);
		});

		// Completing an unknown call never triggers a spurious wakeup.
		shared.post(Command::Complete {
			id: CallId(999_999),
			reply: Ok(Bytes::from_static(b"stale")),
		});
		let (commands, frame) = shared.next_batch().unwrap();
		step(&mut app, &shared, commands, frame).unwrap();
		assert_eq!(drain_counter_methods(&shared, counter), Vec::<u32>::new());
	}
}

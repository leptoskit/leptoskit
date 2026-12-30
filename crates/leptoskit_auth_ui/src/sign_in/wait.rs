//! Waiting out the server after too many attempts: the buttons count down
//! the seconds it asked for, and stay off until then.

use std::time::Duration;

use leptoskit_auth::ErrorResponse;
use leptoskit_query::BoxFuture;
use leptoskit_query::SleepError;
use leptoskit_reactive::Get;
use leptoskit_reactive::GetUntracked;
use leptoskit_reactive::RwSignal;
use leptoskit_reactive::Set;
use leptoskit_reactive::Update;

/// The countdown after a `rate_limited` answer.
#[derive(Clone, Copy)]
pub(super) struct Wait {
	/// Seconds until the server takes another attempt.
	left: RwSignal<u64>,
	/// The host has no timer to count down with, so the screen keeps the
	/// server's message and lets the person try again by hand.
	manual: RwSignal<bool>,
	/// Which countdown is current, so a newer refusal or starting over
	/// stops an older one before it changes anything.
	generation: RwSignal<u64>,
}

impl Wait {
	pub(super) fn new() -> Self {
		Self {
			left: RwSignal::new(0),
			manual: RwSignal::new(false),
			generation: RwSignal::new(0),
		}
	}

	/// Seconds left, or zero when the server takes attempts again.
	pub(super) fn left(&self) -> u64 {
		self.left.get()
	}

	/// Whether the server won't take another attempt yet, read without
	/// tracking, as an event handler does.
	pub(super) fn holding(&self) -> bool {
		self.left.get_untracked() > 0
	}

	/// The label of a button that sends: `idle`, `busy` while it's under
	/// way, or `counting` the seconds left.
	pub(super) fn label(
		&self,
		pending: bool,
		idle: String,
		busy: String,
		counting: impl FnOnce(u64) -> String,
	) -> String {
		match self.left() {
			0 if pending => busy,
			0 => idle,
			seconds => counting(seconds),
		}
	}

	/// Whether the server's refusal still says anything: once the countdown
	/// reached zero it no longer applies. Without a timer the screen can't
	/// count down, so it keeps the message.
	pub(super) fn shows(&self, error: &ErrorResponse) -> bool {
		retry_after(error).is_none() || self.left() > 0 || self.manual.get()
	}

	/// Counts down from the refusal's `retry_after`, when `error` is one.
	pub(super) fn hold_off(&self, error: &ErrorResponse) {
		let Some(seconds) = retry_after(error) else {
			return;
		};
		self.left.set(seconds);
		self.manual.set(false);
		self.generation
			.update(|generation| *generation = generation.wrapping_add(1));
		let generation = self.generation.get_untracked();

		leptoskit_reactive::spawn_local(count_down(*self, generation, leptoskit_query::try_sleep));
	}

	/// Stops counting, such as when the person starts over with another
	/// address. The server still refuses an attempt that's too early, and
	/// its next refusal starts a new countdown.
	pub(super) fn stop(&self) {
		self.left.set(0);
		self.manual.set(false);
		self.generation
			.update(|generation| *generation = generation.wrapping_add(1));
	}
}

#[cfg(test)]
impl Wait {
	pub(super) fn left_untracked(&self) -> u64 {
		self.left.get_untracked()
	}

	pub(super) fn manual_untracked(&self) -> bool {
		self.manual.get_untracked()
	}

	pub(super) fn set_left(&self, seconds: u64) {
		self.left.set(seconds);
	}

	pub(super) fn generation(&self) -> u64 {
		self.generation.get_untracked()
	}
}

/// The countdown itself, apart from spawning it, so it can be tested
/// without an executor. Every second is checked against `generation`.
pub(super) async fn count_down(
	wait: Wait,
	generation: u64,
	sleep: impl Fn(Duration) -> BoxFuture<'static, Result<(), SleepError>>,
) {
	let current = || wait.generation.try_get_untracked() == Some(generation);

	while wait.left.try_get_untracked().is_some_and(|left| left > 0) {
		if !current() {
			return;
		}

		if sleep(Duration::from_secs(1)).await.is_err() {
			// No timer, or the host refused one: stop, keep the server's
			// message, and let the person try again by hand. The server
			// still refuses too early.
			if current() {
				let _ = wait.left.try_set(0);
				let _ = wait.manual.try_set(true);
			}

			return;
		}

		if !current() {
			return;
		}

		wait.left.try_update(|left| *left = left.saturating_sub(1));
	}
}

/// How many seconds to wait before trying again, when the server refused
/// because of too many attempts.
pub(super) fn retry_after(error: &ErrorResponse) -> Option<u64> {
	(error.error == "rate_limited").then(|| error.retry_after.unwrap_or(1).max(1))
}

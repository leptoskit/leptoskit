//! Device calls that outlast their client's patience.
//!
//! The first session on a device can take minutes, and clients drop a call
//! that stays silent: many wait 60 seconds. So a call answers in time either
//! way. When its steps are still going, it says so, and the same call made
//! again picks up their result instead of running them twice.

use std::sync::Arc;
use std::sync::Condvar;
use std::sync::Mutex;
use std::sync::MutexGuard;
use std::sync::PoisonError;
use std::time::Duration;
use std::time::Instant;

use serde_json::Value;

/// How long a call may take before it answers without its result.
const PATIENCE: Duration = Duration::from_secs(50);

/// How long a result waits for someone to ask for it again.
const KEPT: Duration = Duration::from_mins(5);

/// Every run that hasn't handed over its result.
static RUNS: Mutex<Vec<Arc<Run>>> = Mutex::new(Vec::new());

/// One device call's work, going on in its own thread.
pub(super) struct Run {
	/// The tool with its arguments: what the same call made again looks like.
	call: String,
	/// The device it needs for itself.
	device: Option<String>,
	progress: Mutex<Progress>,
	finished: Condvar,
}

#[derive(Default)]
struct Progress {
	/// The result, and when it was there.
	result: Option<(Value, Instant)>,
	/// Whether a caller was sent away to ask again.
	sent_away: bool,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
	mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Run {
	fn new(call: String, device: Option<String>) -> Arc<Self> {
		Arc::new(Self {
			call,
			device,
			progress: Mutex::default(),
			finished: Condvar::new(),
		})
	}

	/// Whether the same call made again belongs to this run. Two equal calls
	/// at once are two calls: tapping twice taps twice.
	fn is_asked_again(&self, call: &str) -> bool {
		self.call == call && lock(&self.progress).sent_away
	}

	fn is_forgotten(&self) -> bool {
		lock(&self.progress)
			.result
			.as_ref()
			.is_some_and(|(_, since)| since.elapsed() > KEPT)
	}

	fn is_finished(&self) -> bool {
		lock(&self.progress).result.is_some()
	}

	fn finish(&self, result: Value) {
		lock(&self.progress).result = Some((result, Instant::now()));
		self.finished.notify_all();
	}

	fn wait_until_finished(&self) {
		let progress = lock(&self.progress);
		drop(
			self.finished
				.wait_while(progress, |progress| progress.result.is_none()),
		);
	}

	/// The result, or in time the word that there is none yet.
	pub(super) fn answer(self: &Arc<Self>) -> Value {
		self.answer_within(PATIENCE)
	}

	fn answer_within(self: &Arc<Self>, patience: Duration) -> Value {
		let progress = lock(&self.progress);
		let (mut progress, _) = self
			.finished
			.wait_timeout_while(progress, patience, |progress| progress.result.is_none())
			.unwrap_or_else(PoisonError::into_inner);

		let Some((result, _)) = progress.result.clone() else {
			progress.sent_away = true;
			return super::text_result(
				"Not done yet: the device is still working on this call. The first call on a \
				 device can take a few minutes. Make exactly the same call again to get its \
				 result; that doesn't run the steps twice.",
			);
		};
		drop(progress);

		lock(&RUNS).retain(|run| !Arc::ptr_eq(run, self));
		result
	}
}

/// Starts `work` for one call, or finds the run a caller was sent away from.
/// Calls that name the same `device` run one after another, in the order they
/// were started.
pub(super) fn start(
	call: String,
	device: Option<String>,
	work: impl FnOnce() -> Value + Send + 'static,
) -> Arc<Run> {
	let mut runs = lock(&RUNS);
	runs.retain(|run| !run.is_forgotten());

	if let Some(run) = runs.iter().find(|run| run.is_asked_again(&call)) {
		return Arc::clone(run);
	}

	let before = runs
		.iter()
		.rev()
		.find(|run| device.is_some() && run.device == device && !run.is_finished())
		.cloned();
	let run = Run::new(call, device);
	runs.push(Arc::clone(&run));
	drop(runs);

	let working = Arc::clone(&run);
	std::thread::spawn(move || {
		if let Some(before) = before {
			before.wait_until_finished();
		}

		let result =
			std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).unwrap_or_else(|_| {
				super::failure("the call stopped unexpectedly; see the server's log")
			});
		working.finish(result);
	});

	run
}

#[cfg(test)]
mod tests {
	use std::sync::mpsc;

	use serde_json::json;

	use super::*;

	const SOON: Duration = Duration::from_millis(20);
	const LONG: Duration = Duration::from_secs(20);

	fn text(answer: &Value) -> &str {
		answer["content"][0]["text"].as_str().unwrap()
	}

	#[test]
	fn a_slow_call_answers_in_time_and_hands_over_its_result_later() {
		let (release, held) = mpsc::channel::<()>();
		let call = "slow".to_owned();
		let run = start(call.clone(), None, move || {
			held.recv().unwrap();
			json!("done once")
		});
		assert!(text(&run.answer_within(SOON)).starts_with("Not done yet"));

		// Asked again while it still works, and again once it finished.
		let again = start(call.clone(), None, || json!("ran twice"));
		assert!(text(&again.answer_within(SOON)).starts_with("Not done yet"));
		release.send(()).unwrap();
		let again = start(call.clone(), None, || json!("ran twice"));
		assert_eq!(again.answer_within(LONG), json!("done once"));

		// The result was handed over, so the next one is a new call.
		let next = start(call, None, || json!("a new run"));
		assert_eq!(next.answer_within(LONG), json!("a new run"));
	}

	#[test]
	fn two_equal_calls_at_once_both_run() {
		let first = start("tap".to_owned(), None, || json!(1));
		let second = start("tap".to_owned(), None, || json!(2));
		assert_eq!(first.answer_within(LONG), json!(1));
		assert_eq!(second.answer_within(LONG), json!(2));
	}

	#[test]
	fn calls_on_one_device_take_turns_and_others_go_on() {
		let (release, held) = mpsc::channel::<()>();
		let (ran, order) = mpsc::channel();
		let device = Some("phone".to_owned());

		let first_ran = ran.clone();
		let first = start("first".to_owned(), device.clone(), move || {
			held.recv().unwrap();
			first_ran.send("first").unwrap();
			json!(null)
		});
		let second_ran = ran.clone();
		let second = start("second".to_owned(), device, move || {
			second_ran.send("second").unwrap();
			json!(null)
		});
		let other = start("other".to_owned(), Some("tablet".to_owned()), move || {
			ran.send("other").unwrap();
			json!(null)
		});

		other.answer_within(LONG);
		release.send(()).unwrap();
		first.answer_within(LONG);
		second.answer_within(LONG);
		assert_eq!(
			order.iter().collect::<Vec<_>>(),
			["other", "first", "second"]
		);
	}

	#[test]
	fn a_call_that_panics_says_so() {
		let run = start("broken".to_owned(), None, || panic!("on purpose"));
		assert_eq!(run.answer_within(LONG)["isError"], true);
	}
}

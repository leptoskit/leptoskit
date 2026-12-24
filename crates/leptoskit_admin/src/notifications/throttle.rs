//! How often one admin may test a draft on their own devices: at most
//! [`TESTS_PER_WINDOW`] tests in any [`TEST_WINDOW`], counted on the
//! admin's server, in memory, per admin. A restart forgets the count; the
//! service's own [`MAX_CAMPAIGN_TESTS`] per campaign still holds.
//!
//! [`MAX_CAMPAIGN_TESTS`]: leptoskit_notifications::campaign::MAX_CAMPAIGN_TESTS

use std::collections::HashMap;
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::PoisonError;
use std::time::Duration;
use std::time::Instant;

/// The most tests one admin sends in [`TEST_WINDOW`].
pub(crate) const TESTS_PER_WINDOW: usize = 10;

/// The window [`TESTS_PER_WINDOW`] counts over: ten minutes.
pub(crate) const TEST_WINDOW: Duration = Duration::from_mins(10);

/// When each admin's recent tests were sent, by admin.
#[derive(Clone, Default)]
pub(crate) struct Tests(Arc<Mutex<HashMap<String, VecDeque<Instant>>>>);

impl Tests {
	/// Takes one test for `admin` at `now`, or answers how long until they
	/// may test again.
	pub(crate) fn take(&self, admin: &str, now: Instant) -> Result<(), Duration> {
		let mut sent = self.0.lock().unwrap_or_else(PoisonError::into_inner);
		let times = sent.entry(admin.to_owned()).or_default();

		while times
			.front()
			.is_some_and(|at| now.saturating_duration_since(*at) >= TEST_WINDOW)
		{
			times.pop_front();
		}

		if times.len() >= TESTS_PER_WINDOW {
			let oldest = times.front().copied().unwrap_or(now);

			return Err(TEST_WINDOW.saturating_sub(now.saturating_duration_since(oldest)));
		}

		times.push_back(now);
		Ok(())
	}
}

/// What a refused test says: `You've sent 10 tests in the last 10 minutes.
/// Test again in 4 min.`
pub(crate) fn refusal(wait: Duration) -> String {
	let minutes = wait.as_secs().div_ceil(60).max(1);
	format!(
		"You've sent {TESTS_PER_WINDOW} tests in the last {} minutes, the most the admin sends \
		 for one person. Test again in {minutes} min.",
		TEST_WINDOW.as_secs() / 60
	)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn each_admin_has_ten_tests_in_any_ten_minutes() {
		let tests = Tests::default();
		let start = Instant::now();

		for minute in 0..10 {
			let at = start + Duration::from_secs(minute * 30);
			assert_eq!(tests.take("ada", at), Ok(()), "test {minute}");
		}

		// The eleventh waits until the first is ten minutes old.
		let eleventh = start + Duration::from_mins(5);
		assert_eq!(tests.take("ada", eleventh), Err(Duration::from_mins(5)));
		// Grace has her own.
		assert_eq!(tests.take("grace", eleventh), Ok(()));
		// Ten minutes after the first, one is free again, and only one.
		let later = start + TEST_WINDOW;
		assert_eq!(tests.take("ada", later), Ok(()));
		assert!(tests.take("ada", later).is_err());

		assert_eq!(
			refusal(Duration::from_secs(61)),
			"You've sent 10 tests in the last 10 minutes, the most the admin sends for one \
			 person. Test again in 2 min."
		);
	}
}

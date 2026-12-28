//! The host drives each reply and checks every submitted method and payload.
use std::future::poll_fn;
use std::task::Poll;

use leptoskit_bridge::guest::rollout::Connectivity::{Offline, Online, StoreAvailable};
use leptoskit_bridge::guest::rollout::Observation::Enabled;
use leptoskit_bridge::guest::rollout::*;

use super::*;

pub(super) async fn run(probe: Client) {
	let start = || begin(Work::InFlight, true, Online);

	if Client::new("leptoskit.rollout").is_err() {
		assert_eq!(start().await, Err(Error::Unavailable));
		assert!(matches!(capture_recovery().await, Err(Error::Unavailable)));
		probe.call(MethodId(0), b"missing").unwrap().await.unwrap();

		return;
	}

	match capture_recovery().await {
		Err(Error::Unavailable) => {
			probe.call(MethodId(0), b"older").unwrap().await.unwrap();

			return;
		}
		Ok(RecoveryCapture::Disabled) => guarded_recovery().await,
		_ => panic!("expected an explicit disabled reply"),
	}

	admission(probe).await;
}

async fn guarded_recovery() {
	assert!(matches!(capture_recovery().await, Err(Error::Native)));
	let RecoveryCapture::Captured(receipt) = capture_recovery().await.unwrap() else {
		panic!("expected a recovery receipt")
	};
	assert_eq!(
		saved_or_recovered_with(receipt, Online).await,
		Ok(Enabled(None))
	);
}

async fn admission(probe: Client) {
	let start = || begin(Work::InFlight, true, Online);
	assert_eq!(start().await, Ok(Admission::Disabled));
	assert_eq!(start().await, Err(Error::Native));
	assert_eq!(start().await, Err(Error::Unavailable));
	assert_eq!(start().await, Err(Error::Native)); // Truncated enabled response.
	assert_eq!(start().await, Err(Error::Native)); // Restricted with a token.
	assert_eq!(
		start().await,
		Ok(Admission::Denied(Decision {
			action: Action::Recovery,
			urgency: Urgency::RestrictNewSensitiveOperations,
			prompt: false,
		}))
	);

	// Cancel after dispatch while the host is waiting on its installer.
	let mut cancelled = Box::pin(start());
	poll_fn(|cx| {
		assert!(cancelled.as_mut().poll(cx).is_pending());
		Poll::Ready(())
	})
	.await;
	probe.call(MethodId(0), b"cancel").unwrap().await.unwrap();
	drop(cancelled);

	settle_edits_and_resume().await;
	assert_eq!(start().await, Err(Error::Cancelled));
	probe.call(MethodId(0), b"passed").unwrap().await.unwrap();
}

async fn settle_edits_and_resume() {
	let Admission::Granted {
		token,
		decision: None,
	} = begin(Work::Unsaved, false, Offline).await.unwrap()
	else {
		panic!("admission")
	};
	assert_eq!(complete(&token, Offline).await, Ok(Enabled(None)));
	assert_eq!(complete(&token, Offline).await, Err(Error::Native));
	assert_eq!(saved_or_recovered(Online).await, Ok(Enabled(None)));
	assert_eq!(snooze_until(4_000_000_000).await, Ok(true));

	// On resume the guest only observes. It never resubmits a cancelled begin.
	assert_eq!(observe(Point::Running, Offline).await, Ok(Enabled(None)));
	assert_eq!(
		observe(Point::SafePoint, StoreAvailable).await,
		Ok(Enabled(Some(Decision {
			action: Action::UpgradeViaStore,
			urgency: Urgency::Grace {
				deadline_unix: 4_000_000_000
			},
			prompt: true,
		})))
	);
}

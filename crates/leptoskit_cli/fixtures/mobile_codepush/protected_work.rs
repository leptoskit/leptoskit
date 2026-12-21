//! Local simulation only. No draft, payment or other effect exists to replay.
#![cfg(target_arch = "wasm32")]

use std::cell::Cell;
use std::cell::RefCell;

use leptoskit::guest;
// The scaffold's native feature re-exports leptoskit_bridge::guest::rollout.
use leptoskit::guest::rollout;
use leptoskit::guest::rollout::Action;
use leptoskit::guest::rollout::Admission;
use leptoskit::guest::rollout::Connectivity::Online;
use leptoskit::guest::rollout::Observation;
use leptoskit::guest::rollout::Point;
use leptoskit::guest::rollout::RecoveryCapture;
use leptoskit::guest::rollout::RecoveryReceipt;
use leptoskit::guest::rollout::Token;
use leptoskit::guest::rollout::Work;
use leptoskit::prelude::*;

enum Phase {
	Idle(&'static str),
	Requesting,
	Cancelling,
	Active(Token),
	Settling,
	Checking,
	NeedsRecovery(RecoveryReceipt),
	Recovering,
	Done(&'static str),
}

thread_local! {
	static PHASE: RefCell<Phase> = const { RefCell::new(Phase::Idle("No work started this run")) };
	static COUNT: Cell<u32> = const { Cell::new(0) };
}

fn show(phase: Phase) {
	PHASE.set(phase);
	guest::render();
}

fn begin() {
	if !PHASE.with_borrow(|phase| matches!(phase, Phase::Idle(_))) {
		return;
	}

	show(Phase::Requesting);
	guest::spawn(async {
		match rollout::begin(Work::InFlight, true, Online).await {
			Ok(Admission::Granted { token, .. }) => {
				if PHASE.with_borrow(|phase| matches!(phase, Phase::Cancelling)) {
					// A late grant still owns a token. Settle it without starting work.
					complete(token, true).await;
				} else {
					show(Phase::Active(token));
				}
			}
			Ok(Admission::Denied(_)) => show(Phase::Idle("Admission denied")),
			Ok(Admission::Disabled) => show(Phase::Done("Protection unavailable")),
			Err(_) => show(Phase::Done("Admission failed. Restart to check.")),
		}
	});
}

fn finish(cancelled: bool) {
	// Take the only token before yielding. Queued taps cannot settle it again.
	match PHASE.replace(Phase::Settling) {
		Phase::Active(token) => guest::spawn(complete(token, cancelled)),

		Phase::Requesting if cancelled => show(Phase::Cancelling),
		other => PHASE.set(other),
	}
}

async fn complete(token: Token, cancelled: bool) {
	show(Phase::Settling);

	let message = match rollout::complete(&token, Online).await {
		Ok(Observation::Enabled(_)) if cancelled => "Cancelled. Hold remains.",
		Ok(Observation::Enabled(_)) => "Settled once. Hold remains.",
		_ => "Settlement failed. Restart to check.",
	};

	show(Phase::Done(message));
}

fn check_hold() {
	if !PHASE.with_borrow(|phase| matches!(phase, Phase::Idle(_))) {
		return;
	}

	show(Phase::Checking);
	guest::spawn(async {
		// Capture before checking the hold so intervening work invalidates confirmation.
		let receipt = match rollout::capture_recovery().await {
			Ok(RecoveryCapture::Captured(receipt)) => receipt,
			Ok(RecoveryCapture::Disabled) => return show(Phase::Done("Protection unavailable")),
			Err(_) => return show(Phase::Done("Recovery failed. Restart to check.")),
		};

		let phase = match rollout::observe(Point::SafePoint, Online).await {
			Ok(Observation::Enabled(Some(d))) if d.action == Action::SaveOrRecover => {
				Phase::NeedsRecovery(receipt)
			}

			Ok(Observation::Enabled(_)) => Phase::Idle("No staged update needs recovery"),
			Ok(Observation::Disabled) => Phase::Done("Protection unavailable"),
			Err(_) => Phase::Idle("Check failed. Try again."),
		};

		show(phase);
	});
}

fn recover() {
	// Take the receipt before yielding so a queued tap cannot reuse it.
	let receipt = match PHASE.replace(Phase::Recovering) {
		Phase::NeedsRecovery(receipt) => receipt,
		other => return PHASE.set(other),
	};

	// Only a deliberate acknowledgement can clear an earlier process's hold.
	// This fixture has no outstanding effects or unsaved data to reconcile.
	guest::render();
	guest::spawn(async {
		let phase = match rollout::saved_or_recovered_with(receipt, Online).await {
			Ok(Observation::Enabled(Some(d))) if d.action == Action::Activate => {
				Phase::Done("Recovered. Ready on next launch.")
			}

			Ok(Observation::Enabled(_)) => Phase::Done("Recovered. Update deferred."),
			_ => Phase::Done("Recovery failed. Restart to check."),
		};

		show(phase);
	});
}

fn button(label: &'static str, enabled: bool, press: fn()) -> Element {
	Button(label)
		.accessibility_label(label)
		.class("h-12 w-full")
		.enabled(enabled)
		.on_press(press)
}

fn screen() -> Element {
	PHASE.with_borrow(|phase| {
		let status = match phase {
			Phase::Idle(message) | Phase::Done(message) => *message,
			Phase::Requesting => "Waiting for admission",
			Phase::Cancelling => "Cancelling request",
			Phase::Active(_) => "Protected work admitted",
			Phase::Settling => "Settling token",
			Phase::Checking => "Checking hold",
			Phase::NeedsRecovery(_) => "Update held. Recovery required.",
			Phase::Recovering => "Acknowledging recovery",
		};

		let idle = matches!(phase, Phase::Idle(_));
		let active = matches!(phase, Phase::Active(_));
		View()
			.class("flex-col gap-2 px-5 pt-16 w-full")
			.child(Text("Counter 1.0.0").class("text-xl font-bold"))
			.child(Text(format!("Count: {}", COUNT.get())))
			.child(button("Increment", true, || COUNT.set(COUNT.get() + 1)))
			.child(Text(status).accessibility_label(status).class("h-12"))
			.child(button("Begin protected work", idle, begin))
			.child(button("Settle once", active, || finish(false)))
			.child(button(
				"Cancel work",
				active || matches!(phase, Phase::Requesting),
				|| finish(true),
			))
			.child(button("Check hold", idle, check_hold))
			.child(button(
				"Confirm recovery",
				matches!(phase, Phase::NeedsRecovery(_)),
				recover,
			))
	})
}

#[unsafe(no_mangle)]
pub extern "C" fn leptoskit_main() {
	guest::mount(screen);
}

#[unsafe(no_mangle)]
pub extern "C" fn leptoskit_event(node: i64, kind: i32, ptr: i32, len: i32) -> i32 {
	guest::dispatch(node, kind, ptr, len)
}

#[unsafe(no_mangle)]
pub extern "C" fn leptoskit_poll() {
	guest::poll();
}

#[unsafe(no_mangle)]
pub extern "C" fn leptoskit_flush() {
	guest::flush();
}

#[unsafe(no_mangle)]
pub extern "C" fn leptoskit_alloc(len: i32) -> i32 {
	guest::alloc(len)
}

#[unsafe(no_mangle)]
pub extern "C" fn leptoskit_abi_version() -> i32 {
	guest::ABI_VERSION as i32
}

//! Asynchronous rollout checks for a mobile Wasm guest.
//!
//! Wait for admission before side effects. Only an explicit disabled reply
//! authorizes the legacy path. A missing plugin, cancellation or any other
//! error cannot authorize new sensitive work. Reading, saving and reconciling
//! existing work never require admission. Dropping a call stops waiting but
//! cannot undo a durable hold. No call here retries, navigates or runs an effect.

use super::{Client, Error, MethodId};

const NAME: &str = "leptoskit.rollout";
const OBSERVE: MethodId = MethodId(0);
const BEGIN: MethodId = MethodId(1);
const COMPLETE: MethodId = MethodId(2);
const SAVED: MethodId = MethodId(3);
const SNOOZE: MethodId = MethodId(4);
const CAPTURE_RECOVERY: MethodId = MethodId(5);
const ACKNOWLEDGE_RECOVERY: MethodId = MethodId(6);

/// Current reachability. Use `StoreAvailable` only for a confirmed suitable build.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Connectivity {
	Offline = 0,
	Online = 1,
	StoreAvailable = 2,
}

/// `Running` is a passive check. `SafePoint` allows a one-time invitation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Point {
	Running = 0,
	SafePoint = 1,
}

/// Edits or an operation with outstanding side effects.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Work {
	Unsaved = 0,
	InFlight = 1,
}

/// The next allowed step. Activate only means eligible at a later cold start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
	StageSilently,
	Defer,
	WithdrawStaged,
	SaveOrRecover,
	Activate,
	UpgradeViaStore,
	Recovery,
}

/// Only new sensitive operations may be restricted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Urgency {
	Optional,
	Grace { deadline_unix: u64 },
	RestrictNewSensitiveOperations,
}

/// A fresh observation. Never cache it as permission for a later operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Decision {
	pub action: Action,
	pub urgency: Urgency,
	/// A one-time invitation. Keep store navigation user initiated.
	pub prompt: bool,
}

/// An enabled installer records work even before its first signed offer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Observation {
	Disabled,
	Enabled(Option<Decision>),
}

/// One admitted operation. Kept opaque and scoped to this host process.
/// Dropping a token never acknowledges persistence.
#[derive(Debug, PartialEq, Eq)]
pub struct Token(Vec<u8>);

/// A single-use checkpoint for an app-wide save. It never admits new work.
pub struct RecoveryReceipt(Vec<u8>);

/// Only a captured receipt can acknowledge a guarded recovery.
#[must_use]
pub enum RecoveryCapture {
	Disabled,
	Captured(RecoveryReceipt),
}

/// Only Granted carries a token. A disabled host explicitly opts out.
#[derive(Debug, PartialEq, Eq)]
#[must_use]
pub enum Admission {
	Disabled,
	Granted {
		token: Token,
		decision: Option<Decision>,
	},
	Denied(Decision),
}

// The two mobile dispatchers share this v1 layout. Disabled is exactly [0].
// Enabled replies carry a 12-byte header and an optional opaque UTF-8 token.
// No decision is encoded by eleven zero bytes after the enabled tag.
async fn request(method: MethodId, payload: &[u8]) -> Result<(Observation, Option<Token>), Error> {
	let reply = Client::new(NAME)?.call(method, payload)?.await?;

	if reply.as_ref() == [0] {
		return Ok((Observation::Disabled, None));
	}

	let [1, action, urgency, prompt @ 0..=1, rest @ ..] = reply.as_ref() else {
		return Err(Error::Native);
	};
	let (deadline, token) = rest.split_first_chunk::<8>().ok_or(Error::Native)?;
	let deadline_unix = u64::from_le_bytes(*deadline);

	let decision = match action {
		0 if *urgency == 0 && *prompt == 0 && deadline_unix == 0 => None,
		_ => Some(Decision {
			action: match action {
				1 => Action::StageSilently,
				2 => Action::Defer,
				3 => Action::WithdrawStaged,
				4 => Action::SaveOrRecover,
				5 => Action::Activate,
				6 => Action::UpgradeViaStore,
				7 => Action::Recovery,
				_ => return Err(Error::Native),
			},
			urgency: match urgency {
				0 if deadline_unix == 0 => Urgency::Optional,
				1 => Urgency::Grace { deadline_unix },
				2 if deadline_unix == 0 => Urgency::RestrictNewSensitiveOperations,
				_ => return Err(Error::Native),
			},

			prompt: *prompt != 0,
		}),
	};
	let token = if token.is_empty() {
		None
	} else if matches!(method, BEGIN | CAPTURE_RECOVERY)
		&& token.len() <= 512
		&& std::str::from_utf8(token).is_ok()
	{
		Some(Token(token.to_vec()))
	} else {
		return Err(Error::Native);
	};

	Ok((Observation::Enabled(decision), token))
}

/// Check again at a natural break or on resume. Never starts or repeats work.
pub async fn observe(point: Point, connectivity: Connectivity) -> Result<Observation, Error> {
	Ok(request(OBSERVE, &[connectivity as u8, point as u8])
		.await?
		.0)
}

/// Record a hold before acting. Recheck that the user still wants this operation
/// when the answer arrives, since it can wait behind a download.
pub async fn begin(
	work: Work,
	sensitive: bool,
	connectivity: Connectivity,
) -> Result<Admission, Error> {
	let result = request(
		BEGIN,
		&[connectivity as u8, work as u8, u8::from(sensitive)],
	)
	.await?;

	match result {
		(Observation::Disabled, None) => Ok(Admission::Disabled),
		(Observation::Enabled(Some(decision)), None)
			if sensitive && decision.urgency == Urgency::RestrictNewSensitiveOperations =>
		{
			Ok(Admission::Denied(decision))
		}
		(Observation::Enabled(decision), Some(token))
			if !sensitive
				|| !decision
					.is_some_and(|d| d.urgency == Urgency::RestrictNewSensitiveOperations) =>
		{
			Ok(Admission::Granted { token, decision })
		}
		_ => Err(Error::Native),
	}
}

/// Settle this token once. Duplicate or expired tokens fail. This does not
/// clear the durable hold. Keep the token if settlement still needs recovery.
pub async fn complete(token: &Token, connectivity: Connectivity) -> Result<Observation, Error> {
	let mut payload = vec![connectivity as u8];
	payload.extend_from_slice(&token.0);
	Ok(request(COMPLETE, &payload).await?.0)
}

/// Acknowledge only after every operation has settled and every edit, including
/// work interrupted in an earlier run, has been durably saved or recovered.
/// Use only with a single owner that excludes new grants throughout the save
/// and acknowledgement. Otherwise start with [`capture_recovery`].
pub async fn saved_or_recovered(connectivity: Connectivity) -> Result<Observation, Error> {
	Ok(request(SAVED, &[connectivity as u8]).await?.0)
}

/// Capture immediately before saving or reconciling *all* scenes. A new capture,
/// grant, acknowledgement or launch invalidates the previous receipt. Capture
/// never blocks saving itself. On an error (including an older host), leave the
/// hold in place. Never fall back to [`saved_or_recovered`].
pub async fn capture_recovery() -> Result<RecoveryCapture, Error> {
	match request(CAPTURE_RECOVERY, &[Connectivity::Offline as u8]).await? {
		(Observation::Disabled, None) => Ok(RecoveryCapture::Disabled),
		(Observation::Enabled(None), Some(Token(bytes)))
			if bytes.len() == 32
				&& bytes.iter().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) =>
		{
			Ok(RecoveryCapture::Captured(RecoveryReceipt(bytes)))
		}
		_ => Err(Error::Native),
	}
}

/// Consume the receipt only after durable app-wide recovery. A stale receipt
/// requires a fresh capture and reconciliation, even if newer work has settled.
/// Only an enabled reply confirms the acknowledgement.
pub async fn saved_or_recovered_with(
	receipt: RecoveryReceipt,
	connectivity: Connectivity,
) -> Result<Observation, Error> {
	let mut payload = vec![connectivity as u8];
	payload.extend_from_slice(&receipt.0);
	Ok(request(ACKNOWLEDGE_RECOVERY, &payload).await?.0)
}

/// Snooze optional interruptions until a Unix second. Zero cancels a snooze.
/// Returns false only when the host explicitly disables rollout support.
pub async fn snooze_until(unix_seconds: u64) -> Result<bool, Error> {
	let until = i64::try_from(unix_seconds).map_err(|_| Error::InvalidArgument)?;

	match Client::new(NAME)?
		.call(SNOOZE, &until.to_le_bytes())?
		.await?
		.as_ref()
	{
		[0] => Ok(false),
		[1] => Ok(true),
		_ => Err(Error::Native),
	}
}

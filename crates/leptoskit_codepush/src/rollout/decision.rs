use serde::Deserialize;
use serde::Serialize;

use super::ReleaseVersion;
use super::Requirement;
use super::Rollout;
use super::SignedRollout;
use super::Status;
use super::Track;
use super::invalid;
use crate::CodePushError;
use crate::UpdateOffer;

/// Host observation at the instant of the decision. Never persist a safe
/// point across launches or reuse it after the user starts new work.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Work {
	/// An active session without an interruption point.
	Running,
	/// Unsaved edits or another protected flow.
	Unsaved,
	/// An operation with outstanding side effects. Wait for settlement.
	InFlight,
	/// A natural interruption point with no protected work.
	SafePoint,
	/// A safe point after all side effects settled and the host durably
	/// checkpointed or recovered the previously protected work.
	SavedOrRecovered,
}

/// Can the device reach an upgrade that actually meets the native minimum?
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Connectivity {
	/// No network. A verified local candidate may still be usable.
	Offline,
	/// Online, with no confirmed suitable store build for this installation.
	Online,
	/// Online and the required store build is available to this installation.
	StoreAvailable,
}

/// Fresh host observations. Supply trusted Unix time in seconds.
#[derive(Debug, Clone, Copy)]
pub struct Host<'a> {
	/// Local random identifier persisted once per installation.
	pub installation: &'a [u8; 16],
	/// Running guest, which can differ from the floor during recovery.
	pub active: &'a ReleaseVersion,
	/// Highest confirmed release or embedded baseline, whichever is newer.
	pub floor: &'a ReleaseVersion,
	/// Installed native shell.
	pub native: &'a ReleaseVersion,
	/// Hash of the independently verified staged candidate, if any.
	pub staged_hash: Option<&'a str>,
	/// Whether work can be interrupted now.
	pub work: Work,
	/// Reachability and store availability.
	pub connectivity: Connectivity,
	/// Current Unix time in seconds.
	pub now: u64,
}

/// One host step. Re-evaluate before each subsequent step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
	/// Download, verify and stage without interrupting the current session.
	StageSilently,
	/// Keep running. No interaction or activation is authorized.
	Defer,
	/// Remove the staged candidate only, preserving the confirmed release.
	WithdrawStaged,
	/// Offer a checkpoint or recovery path. Wait for explicit acknowledgement.
	SaveOrRecover,
	/// Try the verified candidate using the normal launch and health checks.
	Activate,
	/// Offer a user-initiated store upgrade. Never force navigation.
	UpgradeViaStore,
	/// No usable upgrade path right now. Keep recovery and retry available.
	Recovery,
}

/// Only an unmet security minimum can limit new operations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Urgency {
	/// No minimum is outstanding.
	Optional,
	/// All operations remain available until this Unix second.
	Grace {
		/// First restricted second.
		deadline_unix: u64,
	},
	/// Block starting new sensitive operations only. Always allow finishing
	/// or reconciling existing operations, reading, saving, exporting,
	/// recovering data, retrying and upgrading, including offline.
	RestrictNewSensitiveOperations,
}

/// Interpret the restriction independently of the next update action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Decision {
	/// Next allowed step.
	pub action: Action,
	/// Scope of enforcement, including while busy or offline.
	pub urgency: Urgency,
	/// A one-time, non-blocking invitation. When false, keep any relevant
	/// action accessible passively without reopening a dialog or the store.
	pub prompt: bool,
}

#[derive(Clone, Copy)]
pub(crate) enum Purpose {
	AuthorizeUpdate,
	ObserveWork,
}

/// Persist atomically per installed track before acting, including on defer.
/// Protect against local rollback like the confirmed floor. Never replace
/// corrupt or missing previously initialized state with a fresh default.
#[derive(Debug, Clone, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RolloutState {
	accepted: Option<SignedRollout>,
	needs_checkpoint: bool,
	snooze_until: u64,
	prompted: bool,
}

impl RolloutState {
	/// Compare with a fetched control to distinguish unchanged content from a
	/// new submission. Always call [`Self::decide`] before acting on a match.
	pub fn control(&self) -> Option<&SignedRollout> {
		self.accepted.as_ref()
	}

	/// Accept a newly fetched revision. Equal revisions (including conflicting
	/// statements) and older revisions are rejected. Use [`Self::decide`] to
	/// re-evaluate the accepted document without accepting it a second time.
	/// Keep the previous signing key pinned through renewal. Its signature
	/// authenticates the stored revision even after the control expires.
	pub fn accept(
		&mut self,
		track: Track<'_>,
		offer: &UpdateOffer,
		control: &SignedRollout,
		now: u64,
	) -> Result<Rollout, CodePushError> {
		let next = control.authenticate(track, offer)?;
		next.rollout.check_expiry(now)?;

		if let Some(previous) = &self.accepted {
			let old = previous.verify_statement(track)?;

			if next.rollout.revision <= old.rollout.revision {
				return Err(invalid("replayed or conflicting revision"));
			}

			if next.bundle_hash != old.bundle_hash {
				self.prompted = false;
				self.snooze_until = 0;
			}
		}

		self.accepted = Some(control.clone());
		Ok(next.rollout)
	}

	/// Defer interruption, including store suggestions, until this Unix second.
	/// Staging can continue. A security deadline ends the snooze.
	pub fn snooze_until(&mut self, until: u64) {
		self.snooze_until = until;
	}

	/// Persist protected work even before an offer arrives or during expiry.
	pub(crate) fn observe_work(&mut self, work: Work) {
		match work {
			Work::Unsaved | Work::InFlight => self.needs_checkpoint = true,
			Work::SavedOrRecovered => self.needs_checkpoint = false,
			Work::Running | Work::SafePoint => {}
		}
	}

	/// Reverify both signatures, track, hash and expiry on every decision,
	/// including after a restart. On error keep running the confirmed bundle
	/// and retry fetching a valid control. Never fall back to ungoverned activation.
	pub fn decide(
		&mut self,
		track: Track<'_>,
		offer: &UpdateOffer,
		host: &Host<'_>,
	) -> Result<Decision, CodePushError> {
		self.decide_for(track, offer, host, Purpose::AuthorizeUpdate)
	}

	pub(crate) fn decide_for(
		&mut self,
		track: Track<'_>,
		offer: &UpdateOffer,
		host: &Host<'_>,
		purpose: Purpose,
	) -> Result<Decision, CodePushError> {
		let statement = self
			.control()
			.ok_or_else(|| invalid("missing control"))?
			.authenticate(track, offer)?;
		let policy = &statement.rollout;

		if matches!(purpose, Purpose::AuthorizeUpdate) {
			policy.check_expiry(host.now)?;
		}

		self.observe_work(host.work);
		let admitted = policy.status == Status::Running
			&& track.bucket(host.installation) < policy.basis_points;
		let (urgency, needs_store) = if admitted {
			policy.requirement.evaluate(host)
		} else {
			(Urgency::Optional, false)
		};

		// Expiry ends update authority. Work can still settle, and a signed
		// security deadline still applies to admitted clients below its minimum.
		if policy.expired(host.now) {
			return Ok(Decision {
				action: Action::Recovery,
				urgency,
				prompt: false,
			});
		}

		let action = if host
			.staged_hash
			.is_some_and(|hash| hash != statement.bundle_hash || policy.status == Status::Withdrawn)
		{
			Action::WithdrawStaged
		} else if !admitted {
			Action::Defer
		} else {
			self.next_step(
				host,
				&ReleaseVersion::from(&offer.manifest),
				urgency,
				needs_store,
			)
		};
		let prompt =
			!self.prompted && matches!(action, Action::SaveOrRecover | Action::UpgradeViaStore);
		self.prompted |= prompt;
		Ok(Decision {
			action,
			urgency,
			prompt,
		})
	}

	fn next_step(
		&self,
		host: &Host<'_>,
		candidate: &ReleaseVersion,
		urgency: Urgency,
		needs_store: bool,
	) -> Action {
		if needs_store {
			if host.connectivity != Connectivity::StoreAvailable {
				return Action::Recovery;
			}
		} else {
			if candidate <= host.floor || candidate <= host.active {
				return if host.staged_hash.is_some() {
					Action::WithdrawStaged
				} else if urgency == Urgency::Optional {
					Action::Defer
				} else {
					Action::Recovery
				};
			}

			if host.staged_hash.is_none() {
				return if host.connectivity == Connectivity::Offline {
					Action::Recovery
				} else {
					Action::StageSilently
				};
			}
		}

		if host.now < self.snooze_until && urgency != Urgency::RestrictNewSensitiveOperations {
			return Action::Defer;
		}

		match host.work {
			Work::Running | Work::InFlight => Action::Defer,
			Work::Unsaved => Action::SaveOrRecover,

			Work::SafePoint if self.needs_checkpoint => Action::SaveOrRecover,
			Work::SafePoint | Work::SavedOrRecovered => {
				if needs_store {
					Action::UpgradeViaStore
				} else {
					Action::Activate
				}
			}
		}
	}
}

impl Requirement {
	fn evaluate(&self, host: &Host<'_>) -> (Urgency, bool) {
		let Self::Security {
			minimum_native,
			minimum_bundle,
			deadline_unix,
		} = self
		else {
			return (Urgency::Optional, false);
		};
		let native = minimum_native.as_ref().is_some_and(|min| host.native < min);
		let bundle = minimum_bundle.as_ref().is_some_and(|min| host.active < min);
		let urgency = if !native && !bundle {
			Urgency::Optional
		} else if host.now < *deadline_unix {
			Urgency::Grace {
				deadline_unix: *deadline_unix,
			}
		} else {
			Urgency::RestrictNewSensitiveOperations
		};

		(urgency, native)
	}
}

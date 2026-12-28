//! One session per installer. The installer owns the durable checkpoint bit.
//! Tokens only pair operations in this process, across all its scenes.

use std::collections::BTreeMap;

use leptoskit_codepush::installed::InstalledBundles;
use leptoskit_codepush::rollout::{Action, Connectivity, Decision, Urgency, Work};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Default)]
pub(super) struct ProtectedWork {
	strict: bool,
	launch: Option<String>,
	next: u64,
	active: BTreeMap<String, Work>,
	// Exactly one generation is current. Never persist or derive it from work tokens.
	recovery: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request<'a> {
	work: &'a str,
	connectivity: &'a str,
	sensitive: Option<bool>,
	token: Option<&'a str>,
}

fn decision_json(decision: Decision) -> Value {
	let action = match decision.action {
		Action::StageSilently => "stage_silently",
		Action::Defer => "defer",
		Action::WithdrawStaged => "withdraw_staged",
		Action::SaveOrRecover => "save_or_recover",
		Action::Activate => "activate",
		Action::UpgradeViaStore => "upgrade_via_store",
		Action::Recovery => "recovery",
	};

	let urgency = match decision.urgency {
		Urgency::Optional => "optional",
		Urgency::Grace { .. } => "grace",
		Urgency::RestrictNewSensitiveOperations => "restrict_new_sensitive_operations",
	};

	let mut value = json!({"action":action, "urgency":urgency, "prompt":decision.prompt});

	if let Urgency::Grace { deadline_unix } = decision.urgency {
		value["deadline_unix"] = Value::from(deadline_unix);
	}

	value
}

fn report(decision: Option<Decision>, token: Option<&str>) -> Vec<u8> {
	let mut response = json!({"decision": decision.map(decision_json)});

	if let Some(token) = token {
		response["token"] = Value::from(token);
	}

	response.to_string().into_bytes()
}

fn restricted(decision: Option<Decision>) -> bool {
	decision.is_some_and(|d| d.urgency == Urgency::RestrictNewSensitiveOperations)
}

impl ProtectedWork {
	pub(super) fn new(strict: bool) -> Self {
		Self {
			strict,
			..Self::default()
		}
	}

	pub(super) fn end_launch(&mut self) {
		self.launch = None;
		self.recovery = None;
	}

	pub(super) fn launched(&mut self, receipt: &str) {
		self.launch = Some(receipt.to_owned());
	}

	// This never observes policy, writes the store or consumes a prompt.
	fn capture_recovery(&mut self) -> Result<Vec<u8>, String> {
		if !self.strict || self.launch.is_none() || !self.active.is_empty() {
			return Err("recovery requires a quiet, launched rollout session".into());
		}

		#[cfg(not(target_arch = "wasm32"))]
		let nonce = leptoskit_codepush::dev::fresh_token();
		#[cfg(target_arch = "wasm32")]
		let nonce: Option<String> = None;
		let receipt = nonce.ok_or("recovery receipt unavailable")?;
		self.recovery = Some(receipt);
		Ok(report(None, self.recovery.as_deref()))
	}

	fn acknowledge(&mut self, receipt: Option<&str>) -> Result<Work, String> {
		if !self.active.is_empty() {
			return Err("protected work is still outstanding".into());
		}

		if let Some(receipt) = receipt
			&& !self
				.recovery
				.as_deref()
				.is_some_and(|current| leptoskit_codepush::dev::token_matches(receipt, current))
		{
			return Err("unknown or expired recovery receipt".into());
		}
		// The exclusive worker consumes the receipt before attempting the durable write.
		self.recovery = None;
		Ok(Work::SavedOrRecovered)
	}

	// Keep in-flight operations non-interruptible even while another scene edits.
	fn effective_work(&self, work: Work) -> Work {
		if self.active.values().any(|active| *active == Work::InFlight) {
			Work::InFlight
		} else if work == Work::SafePoint && !self.active.is_empty() {
			Work::Unsaved
		} else {
			work
		}
	}

	// Invalidate the snapshot as part of granting work, never on settlement.
	fn begin(
		&mut self,
		work: Work,
		sensitive: bool,
		mut observe: impl FnMut(Work) -> Result<Option<Decision>, String>,
	) -> Result<Vec<u8>, String> {
		let launch = self.launch.as_ref().ok_or("begin requires a launch")?;

		// A denied request should not manufacture outstanding work.
		if sensitive {
			let current = observe(Work::Running)?;

			if restricted(current) {
				return Ok(report(current, None));
			}
		}

		let decision = observe(self.effective_work(work))?;

		// The deadline may have passed during the durable write.
		if sensitive && restricted(decision) {
			return Ok(report(decision, None));
		}

		self.next = self.next.checked_add(1).ok_or("work token exhausted")?;
		let token = format!("{launch}:{}", self.next);
		self.recovery = None;
		self.active.insert(token.clone(), work);
		Ok(report(decision, Some(&token)))
	}

	// Both passive queries skip policy observation, including one-time guest prompts.
	fn passive(
		&mut self,
		bundles: &InstalledBundles,
		request: &Request<'_>,
	) -> Result<Vec<u8>, String> {
		if request.connectivity != "offline"
			|| request.sensitive.is_some()
			|| request.token.is_some()
		{
			return Err("invalid passive rollout request".into());
		}

		if request.work == "capture_recovery" {
			return self.capture_recovery();
		}

		let eligible = if self.active.is_empty() {
			bundles
				.eligible_staged_release()
				.map_err(|e| e.to_string())?
		} else {
			None
		};
		Ok(json!({"eligible":eligible}).to_string().into_bytes())
	}

	pub(super) fn observe(
		&mut self,
		bundles: &mut InstalledBundles,
		bytes: &[u8],
	) -> Result<Vec<u8>, String> {
		let request: Request<'_> = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;

		if matches!(request.work, "notice" | "capture_recovery") {
			return self.passive(bundles, &request);
		}

		let connectivity = match request.connectivity {
			"offline" => Connectivity::Offline,
			"online" => Connectivity::Online,
			"store_available" => Connectivity::StoreAvailable,
			_ => return Err("invalid rollout connectivity".into()),
		};

		let mut observe = |work| {
			bundles
				.observe_rollout(work, connectivity)
				.map_err(|e| e.to_string())
		};

		let work = match (request.work, request.sensitive, request.token) {
			("running", None, None) => Work::Running,
			("safe_point", None, None) => self.effective_work(Work::SafePoint),
			("acknowledge_recovery", None, Some(receipt)) => self.acknowledge(Some(receipt))?,
			("saved_or_recovered", None, None) => self.acknowledge(None)?,
			("completed", None, Some(token)) => {
				if !self.active.contains_key(token) {
					return Err("unknown or already completed work token".into());
				}

				// A single settlement cannot vouch for earlier sessions or other edits.
				let decision = observe(Work::Running)?;
				self.active.remove(token);
				return Ok(report(decision, None));
			}
			("unsaved", Some(sensitive), None) => {
				return self.begin(Work::Unsaved, sensitive, observe);
			}
			("in_flight", Some(sensitive), None) => {
				return self.begin(Work::InFlight, sensitive, observe);
			}
			_ => return Err("invalid rollout work or arguments".into()),
		};

		Ok(report(observe(work)?, None))
	}
}

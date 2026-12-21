//! One session per installer. The installer owns the durable checkpoint bit.
//! Tokens only pair operations in this process, across all its scenes.

use std::collections::BTreeMap;

use leptoskit_codepush::installed::InstalledBundles;
use leptoskit_codepush::rollout::{Action, Connectivity, Decision, Urgency, Work};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Default)]
pub(super) struct ProtectedWork {
	launch: Option<String>,
	next: u64,
	active: BTreeMap<String, Work>,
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
	pub(super) fn launched(&mut self, receipt: &str) {
		self.launch = Some(receipt.to_owned());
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

	pub(super) fn observe(
		&mut self,
		bundles: &mut InstalledBundles,
		bytes: &[u8],
	) -> Result<Vec<u8>, String> {
		let request: Request<'_> = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;

		if request.work == "notice" {
			if request.connectivity != "offline"
				|| request.sensitive.is_some()
				|| request.token.is_some()
			{
				return Err("invalid passive notice request".into());
			}
			let eligible = if self.active.is_empty() {
				bundles
					.eligible_staged_release()
					.map_err(|e| e.to_string())?
			} else {
				None
			};

			return Ok(json!({"eligible":eligible}).to_string().into_bytes());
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
			("saved_or_recovered", None, None) => {
				if !self.active.is_empty() {
					return Err("protected work is still outstanding".into());
				}

				Work::SavedOrRecovered
			}
			("completed", None, Some(token)) => {
				if !self.active.contains_key(token) {
					return Err("unknown or already completed work token".into());
				}

				// A single settlement cannot vouch for earlier sessions or other edits.
				let decision = observe(Work::Running)?;
				self.active.remove(token);
				return Ok(report(decision, None));
			}
			("unsaved" | "in_flight", Some(sensitive), None) => {
				let launch = self.launch.as_ref().ok_or("begin requires a launch")?;
				// A denied request should not manufacture outstanding work.
				if sensitive {
					let current = observe(Work::Running)?;

					if restricted(current) {
						return Ok(report(current, None));
					}
				}
				let work = if request.work == "in_flight" {
					Work::InFlight
				} else {
					Work::Unsaved
				};

				let decision = observe(self.effective_work(work))?;
				// The deadline may have passed during the durable write.
				if sensitive && restricted(decision) {
					return Ok(report(decision, None));
				}

				self.next = self.next.checked_add(1).ok_or("work token exhausted")?;
				let token = format!("{launch}:{}", self.next);
				self.active.insert(token.clone(), work);
				return Ok(report(decision, Some(&token)));
			}
			_ => return Err("invalid rollout work or arguments".into()),
		};

		Ok(report(observe(work)?, None))
	}
}

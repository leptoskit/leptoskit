//! Cards 3 and 4 on the admin's server: a test on the admin's own devices,
//! the whole count before sending, the launch with its safeguards, and
//! cancelling a scheduled send.
//!
//! The admin's route has already checked the session, an admin role, and
//! the capability each operation needs (`Compose` to test and count, `Send`
//! to launch and cancel). What a launch checks here, in order, before the
//! service is asked to send anything:
//!
//! 1. the draft is still the revision the person reviewed;
//! 2. it has an audience, and a schedule that hasn't passed;
//! 3. the whole audience, counted again now as the send would count it;
//! 4. for a broadcast (everyone, everyone except some, or more people than
//!    the threshold): the broadcast role, a sign-in at the main site within
//!    [`FRESH_SIGN_IN`](crate::FRESH_SIGN_IN), and the count typed as the
//!    review showed it;
//! 5. an audience that grew by more than a tenth since the review is sent back
//!    to be reviewed again.
//!
//! The service makes one send per revision, so pressing twice sends once.

use chrono::Utc;
use leptoskit_admin_pages::components::Tone;
use leptoskit_admin_pages::model::notifications::Checked;
use leptoskit_admin_pages::model::notifications::Device;
use leptoskit_admin_pages::model::notifications::Devices;
use leptoskit_admin_pages::model::notifications::Launched;
use leptoskit_admin_pages::model::notifications::TestOutcome;
use leptoskit_notifications::SendResult;
use leptoskit_notifications::SendState;
use leptoskit_notifications::SendTarget;
use leptoskit_notifications::TestSendOutcome;
use leptoskit_notifications::campaign::CampaignState;
use leptoskit_notifications::campaign::SavedCampaign;
use leptoskit_notifications::push::DeliveryState;
use leptoskit_notifications::push::EndpointSummary;
use leptoskit_notifications::push::PushPlatform;
use leptoskit_rpc as rpc;
use leptoskit_rpc::FnError;

use super::Connection;
use super::compose::Composing;
use super::compose::FRESH_SIGN_IN;
use super::compose::edit_href;
use crate::NotificationCapability;
use crate::SendAudience;

/// A device's platform, as the person holding it knows it.
fn device_label(platform: PushPlatform) -> &'static str {
	match platform {
		PushPlatform::Apns => "iOS or macOS",
		PushPlatform::Fcm => "Android",
		PushPlatform::WebPush => "A browser",
	}
}

/// What one test push came to, in words.
fn outcome_of(outcome: &TestSendOutcome, devices: &[EndpointSummary]) -> TestOutcome {
	let platform = devices
		.iter()
		.find(|device| device.id == outcome.endpoint)
		.map_or(outcome.platform, |device| device.platform);
	let provider = super::platform(platform);
	let reason = outcome
		.reason
		.map(|reason| super::results::reason_words(reason).0);

	let (tone, word, words) = match outcome.state {
		DeliveryState::Accepted => (
			Tone::Good,
			"Accepted",
			format!(
				"{provider} took it, and should show it on the device in a moment. Accepted \
					 means the provider has it, not that anyone saw it."
			),
		),
		DeliveryState::Rejected => (
			Tone::Bad,
			"Rejected",
			reason.map_or_else(
				|| format!("{provider} didn't take it this time. Test again to retry."),
				str::to_owned,
			),
		),
		DeliveryState::Skipped => (
			Tone::Warn,
			"Skipped",
			reason.map_or_else(|| "It wasn't pushed.".to_owned(), str::to_owned),
		),
		DeliveryState::Enqueued | DeliveryState::Retrying => (
			Tone::Info,
			"Waiting",
			"It's waiting to be pushed.".to_owned(),
		),
	};

	TestOutcome {
		device: device_label(platform).to_owned(),
		tone,
		word: word.to_owned(),
		words,
	}
}

/// What a device says about itself, joined: `en-GB · Europe/London · app
/// 2.4.1`.
fn device_detail(device: &EndpointSummary) -> String {
	let mut parts: Vec<String> = [
		device.device.locale.clone(),
		device.device.time_zone.clone(),
		device
			.device
			.app_version
			.clone()
			.map(|version| format!("app {version}")),
	]
	.into_iter()
	.flatten()
	.collect();

	if device.imported {
		parts.push("imported by your server".to_owned());
	}

	if device.invalidated_at.is_some() {
		parts.push(format!(
			"{} said it's gone",
			super::platform(device.platform)
		));
	}

	if parts.is_empty() {
		"Says nothing about itself".to_owned()
	} else {
		parts.join(" · ")
	}
}

/// What sending to `target`, counted as `result`, is: a broadcast or not.
/// Everyone except some people is everyone, whatever it counts to.
fn audience_of(target: &SendTarget, people: u32) -> SendAudience {
	if target.is_broadcast() {
		SendAudience::Everyone
	} else {
		SendAudience::People(u64::from(people))
	}
}

/// Who `target` is, in a refusal's words: `everyone`, `everyone except
/// some people`, or `48,213 people`.
fn whom(target: Option<&SendTarget>, people: u32) -> String {
	match target {
		Some(SendTarget::Everyone) => "everyone".to_owned(),
		Some(SendTarget::EveryoneExcept(_)) => "everyone except some people".to_owned(),
		_ => super::people(u64::from(people)),
	}
}

/// `4`, `48,213`, or what was typed, as a number.
fn typed_number(text: &str) -> Option<u32> {
	let digits: String = text
		.chars()
		.filter(|character| !matches!(character, ',' | '.' | '_' | ' ' | '\u{a0}' | '\u{202f}'))
		.collect();

	(!digits.is_empty() && digits.chars().all(|digit| digit.is_ascii_digit()))
		.then(|| digits.parse().ok())
		.flatten()
}

/// `person`'s endpoints, the signed-in admin's own, or why there are none.
async fn endpoints(
	connection: &Connection,
	person: Option<uuid::Uuid>,
) -> rpc::Result<Result<Vec<EndpointSummary>, String>> {
	let Some(person) = person else {
		return Ok(Err("The admin can't tell who you are in the \
		               notifications service, so a test has nowhere to go. \
		               The admin's owner maps admins to people with \
		               `notification_person`."
			.to_owned()));
	};
	let page = connection
		.call(leptoskit_notifications::push::PersonEndpoints {
			person,
			page: rpc::PageArgs::first(
				u32::try_from(leptoskit_notifications::push::MAX_ENDPOINTS * 2).unwrap_or(20),
			),
		})
		.await
		.map_err(|error| rpc::Error::server(connection.explain(&error).0))?;

	if page.items.is_empty() {
		return Ok(Err("You have no devices enrolled in the notifications \
		               service. Sign in to your app on a phone, or in a \
		               browser that allows notifications, and a test can \
		               reach it."
			.to_owned()));
	}

	Ok(Ok(page.items))
}

/// `person`'s devices, the signed-in admin's own, as the delivery card
/// lists them.
pub(crate) async fn own_devices(
	connection: &Connection,
	person: Option<uuid::Uuid>,
) -> rpc::Result<Devices> {
	Ok(match endpoints(connection, person).await? {
		Err(note) => Devices {
			devices: Vec::new(),
			note: Some(note),
		},
		Ok(endpoints) => {
			let live = endpoints
				.iter()
				.filter(|device| device.invalidated_at.is_none())
				.count();

			Devices {
				devices: endpoints
					.iter()
					.map(|device| Device {
						id: device.id.to_string(),
						label: device_label(device.platform).to_owned(),
						detail: device_detail(device),
						live: device.invalidated_at.is_none(),
					})
					.collect(),
				note: (live == 0).then(|| {
					"Every device of yours was said to be gone by its provider. Sign in to your \
					 app again to enrol it afresh."
						.to_owned()
				}),
			}
		}
	})
}

impl Composing {
	/// The admin's own devices, as the delivery card lists them.
	pub(super) async fn own_devices(&self) -> rpc::Result<Devices> {
		own_devices(&self.connection, self.person).await
	}

	/// Pushes draft `id` to the admin's own devices, or to `device`, one of
	/// them, and says how each push ended.
	pub(super) async fn test_on_own(
		&self,
		id: uuid::Uuid,
		device: Option<String>,
	) -> rpc::Result<Vec<TestOutcome>> {
		// Counted per admin before the service is asked anything.
		self.connection
			.tests()
			.take(&self.account, std::time::Instant::now())
			.map_err(|wait| rpc::Error::too_many(super::throttle::refusal(wait)))?;
		let endpoints = endpoints(&self.connection, self.person)
			.await?
			.map_err(rpc::Error::invalid)?;
		let person = self
			.person
			.ok_or_else(|| rpc::Error::invalid("nobody to test on"))?;

		let endpoint = match device {
			None => None,
			Some(device) => {
				let found = device.parse::<uuid::Uuid>().ok().filter(|id| {
					endpoints
						.iter()
						.any(|endpoint| endpoint.id == *id && endpoint.invalidated_at.is_none())
				});

				Some(found.ok_or_else(|| {
					rpc::Error::invalid(
						"That isn't one of your devices, or its provider said it's gone. Pick one \
						 from the list.",
					)
				})?)
			}
		};

		let outcomes = self
			.connection
			.call(leptoskit_notifications::campaign::TestCampaign {
				id,
				person,
				endpoint,
				by: self.who.clone(),
			})
			.await
			.map_err(|error| match error {
				FnError::Network(_) => self.failed(&error),
				error => {
					rpc::Error::invalid(format!("It can't be tested yet: {}", error.message()))
				}
			})?;

		Ok(outcomes
			.iter()
			.map(|outcome| outcome_of(outcome, &endpoints))
			.collect())
	}

	/// Campaign `id`, still a draft at `revision` when one is named, with an
	/// audience and a schedule that hasn't passed.
	async fn sendable(
		&self,
		id: uuid::Uuid,
		revision: Option<u32>,
	) -> rpc::Result<(SavedCampaign, SendTarget)> {
		let campaign = self.read(id).await?;

		if let Some(revision) = revision
			&& let Some(leptoskit_admin_pages::model::notifications::Saved::Conflict {
				by,
				when,
				did,
			}) = super::compose::conflict(&campaign, revision, Utc::now())
		{
			let did = did.unwrap_or_else(|| "saved".to_owned());
			return Err(rpc::Error::conflict(format!(
				"{by} {did} this campaign {when}, after you reviewed it. Nothing was sent: read \
				 it again and review it."
			)));
		}

		let Some(target) = campaign.draft.target.clone() else {
			return Err(rpc::Error::invalid(
				"Choose who it goes to before sending it.",
			));
		};

		if let Some(passed) = super::delivery::passed(&campaign.draft.spec, &self.zone, Utc::now())
		{
			return Err(rpc::Error::invalid(passed));
		}

		Ok((campaign, target))
	}

	/// The whole audience of `campaign` now, counted as sending it would.
	async fn count(&self, campaign: &SavedCampaign, target: SendTarget) -> rpc::Result<SendResult> {
		self.connection
			.call(leptoskit_notifications::Send {
				idempotency_key: leptoskit_notifications::campaign::launch_key(
					campaign.id,
					campaign.revision,
				),
				spec: campaign.draft.spec.clone(),
				target,
				validate_only: true,
			})
			.await
			.map_err(|error| match error {
				FnError::Network(_) => self.failed(&error),
				error => rpc::Error::invalid(format!("It can't be sent yet: {}", error.message())),
			})
	}

	/// Whether sending to `target`, reaching `people`, is a broadcast.
	fn broadcast(&self, target: &SendTarget, people: u32) -> bool {
		self.roles.needed_to_send(audience_of(target, people)) == NotificationCapability::Broadcast
	}

	/// Counts draft `id`'s whole audience, and says what sending it asks.
	pub(super) async fn count_whole(&self, id: uuid::Uuid) -> rpc::Result<Checked> {
		let (campaign, target) = self.sendable(id, None).await?;
		let counted = self.count(&campaign, target.clone()).await?;
		let people = super::people(u64::from(counted.targeted));
		let spec = &campaign.draft.spec;
		let scheduled = spec.visible_at.is_some() || spec.local_time.is_some();
		let when = super::delivery::words(spec, &self.zone);
		let mut sentence = if scheduled {
			format!("You're about to schedule it for {people}, on {when}.")
		} else {
			format!("You're about to notify {people} now.")
		};

		if counted.skipped_opted_out > 0 {
			sentence = format!(
				"{sentence} {} opted out of {} and won't get it.",
				super::people(u64::from(counted.skipped_opted_out)),
				spec.category
			);
		}

		let broadcast = self.broadcast(&target, counted.targeted);

		Ok(Checked {
			people: counted.targeted,
			sentence,
			button: if scheduled {
				format!("Schedule for {people}")
			} else {
				format!("Send to {people}")
			},

			broadcast,
			confirm: broadcast.then(|| super::thousands(u64::from(counted.targeted))),
		})
	}

	/// Sends or schedules draft `id` at `revision`, which the person
	/// reviewed as reaching `counted` people and, for a broadcast,
	/// confirmed by typing `confirmation`.
	pub(super) async fn send_it(
		&self,
		id: uuid::Uuid,
		revision: u32,
		counted: u32,
		confirmation: &str,
	) -> rpc::Result<Launched> {
		let campaign = self.read(id).await?;
		let key = leptoskit_notifications::campaign::launch_key(id, revision);

		// A second press, or a retry: this revision was launched, and the
		// service answers the send it made, making none.
		if campaign.state == CampaignState::Launched && campaign.send_key.as_deref() == Some(&key) {
			let target = campaign.draft.target.as_ref();
			let whole = target.is_some_and(SendTarget::is_broadcast);

			if whole && !self.broadcasting.may {
				return Err(self.needs_broadcast(target, 0));
			}

			return self.launch(&campaign, revision, whole).await;
		}

		let (campaign, target) = self.sendable(id, Some(revision)).await?;
		let now = self.count(&campaign, target.clone()).await?.targeted;
		let whole = target.is_broadcast();

		if self.broadcast(&target, now) {
			if !self.broadcasting.may {
				return Err(self.needs_broadcast(Some(&target), now));
			}

			if !self.fresh {
				let sign_in = crate::fresh::path(&edit_href(id))
					.ok_or_else(|| rpc::Error::server("the draft's address isn't the admin's"))?;
				return Err(rpc::Error::Refused {
					code: FRESH_SIGN_IN.to_owned(),
					message: sign_in,
					status: 403,
				});
			}

			if typed_number(confirmation) != Some(counted) {
				return Err(rpc::Error::invalid(format!(
					"To send to {}, type {}, the number of people the review counted, to confirm.",
					whom(Some(&target), counted),
					super::thousands(u64::from(counted))
				)));
			}
		}

		if u64::from(now) * 10 > u64::from(counted) * 11 {
			return Err(rpc::Error::conflict(format!(
				"The audience grew from {} to {} since you reviewed it, more than a tenth. \
				 Nothing was sent: Review it again.",
				super::people(u64::from(counted)),
				super::people(u64::from(now))
			)));
		}

		self.launch(&campaign, revision, whole).await
	}

	/// Why someone without the broadcast role can't send to `target`.
	fn needs_broadcast(&self, target: Option<&SendTarget>, people: u32) -> rpc::Error {
		let to = if target.is_some_and(SendTarget::is_broadcast) {
			whom(target, people)
		} else {
			format!(
				"{}, more than {}",
				super::people(u64::from(people)),
				super::thousands(self.broadcasting.over)
			)
		};

		rpc::Error::forbidden(format!(
			"Sending to {to} needs {}, which your account doesn't have. The main site gives it.",
			self.broadcasting.role()
		))
	}

	/// Asks the service to launch `campaign` at `revision`.
	async fn launch(
		&self,
		campaign: &SavedCampaign,
		revision: u32,
		broadcast: bool,
	) -> rpc::Result<Launched> {
		let launched = self
			.connection
			.call(leptoskit_notifications::campaign::LaunchCampaign {
				id: campaign.id,
				revision,
				by: self.who.clone(),
				broadcast,
			})
			.await
			.map_err(|error| match error {
				FnError::Network(_) => self.failed(&error),
				error => rpc::Error::conflict(format!("It wasn't sent: {}", error.message())),
			})?;

		let spec = &launched.campaign.draft.spec;
		let scheduled = super::first_shows(spec.visible_at, spec.local_time.as_ref())
			.is_some_and(|at| at > Utc::now());
		let send = &launched.send;
		let words = if scheduled {
			format!(
				"Scheduled for {}.",
				super::delivery::words(spec, &self.zone)
			)
		} else if send.state == SendState::Complete {
			format!("Sent to {}.", super::people(u64::from(send.delivered)))
		} else {
			format!(
				"Sending to {}: the service is working through the audience.",
				super::people(u64::from(send.targeted))
			)
		};

		Ok(Launched {
			href: super::results_href(campaign.id),
			words,
			duplicate: send.duplicate,
		})
	}

	/// Cancels campaign `id`'s scheduled send, and answers its results.
	pub(super) async fn stop(&self, id: uuid::Uuid) -> rpc::Result<String> {
		self.connection
			.call(leptoskit_notifications::campaign::CancelCampaign {
				id,
				by: self.who.clone(),
			})
			.await
			.map_err(|error| match error {
				FnError::Network(_) => self.failed(&error),
				FnError::Server(message) if message.ends_with(" exists") => {
					rpc::Error::not_found("This campaign no longer exists.")
				}

				error => rpc::Error::conflict(format!("It wasn't cancelled: {}", error.message())),
			})?;

		Ok(super::results_href(id))
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn everyone_except_is_a_broadcast_whatever_it_counts() {
		assert_eq!(
			audience_of(&SendTarget::EveryoneExcept("user.plan == 'pro'".into()), 3),
			SendAudience::Everyone
		);
		assert_eq!(
			audience_of(&SendTarget::Condition("user.plan == 'pro'".into()), 3),
			SendAudience::People(3)
		);
	}

	#[test]
	fn a_typed_count_may_carry_separators() {
		assert_eq!(typed_number("48,213"), Some(48_213));
		assert_eq!(typed_number(" 48 213 "), Some(48_213));
		assert_eq!(typed_number("4"), Some(4));
		assert_eq!(typed_number(""), None);
		assert_eq!(typed_number("four"), None);
		assert_eq!(typed_number("-4"), None);
	}
}

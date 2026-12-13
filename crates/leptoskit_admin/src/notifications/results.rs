//! A send's results: the header, the message as written, the fanout, a
//! ledger in people and in devices, reads over time, and for a campaign
//! the trail of what was done to it.
//!
//! The ledger has two units, and keeps them apart. People: matched, given
//! an inbox row (opt-outs are the loss between), read, opened. Devices:
//! the pushes each platform's provider took or refused, with every reason
//! in plain words. "Accepted" means the provider took the push, not that
//! anyone saw it.
//!
//! The service has no live updates for any of this, so the page is read
//! when it's asked for, and **Refresh** asks again.

use std::fmt::Write as _;

use chrono::DateTime;
use chrono::Timelike as _;
use chrono::Utc;
use leptoskit_admin_pages::components::Tone;
use leptoskit_admin_pages::model::notifications::Event;
use leptoskit_admin_pages::model::notifications::Fanout;
use leptoskit_admin_pages::model::notifications::Ledger;
use leptoskit_admin_pages::model::notifications::Message;
use leptoskit_admin_pages::model::notifications::Platform;
use leptoskit_admin_pages::model::notifications::Reason;
use leptoskit_admin_pages::model::notifications::Sent;
use leptoskit_admin_pages::model::notifications::Step;
use leptoskit_admin_pages::model::notifications::Tab;
use leptoskit_admin_pages::send_workings;
use leptoskit_admin_pages::send_workings::Bench;
use leptoskit_admin_pages::send_workings::Counts;
use leptoskit_admin_pages::send_workings::Deliver;
use leptoskit_admin_pages::workings::Drawer;
use leptoskit_notifications::MessageKind;
use leptoskit_notifications::SendSpec;
use leptoskit_notifications::SendState;
use leptoskit_notifications::SendSummary;
use leptoskit_notifications::SendTarget;
use leptoskit_notifications::TargetKind;
use leptoskit_notifications::TargetSummary;
use leptoskit_notifications::campaign::CampaignEventKind;
use leptoskit_notifications::campaign::CampaignState;
use leptoskit_notifications::campaign::MAX_CAMPAIGN_EVENTS_PAGE;
use leptoskit_notifications::campaign::SavedCampaign;
use leptoskit_notifications::history::MAX_REPORT_HOURS;
use leptoskit_notifications::push::DeliveryReason;
use leptoskit_rpc::PageArgs;

use super::Connection;
use super::Failure;
use super::client::Found;
use crate::BASE;

/// A campaign's results page: its title, and its ledger.
pub(crate) async fn campaign(
	connection: &Connection,
	id: uuid::Uuid,
	now: DateTime<Utc>,
) -> Result<Found<(String, Ledger, Vec<Drawer>)>, Failure> {
	let campaign = match connection.campaign(id).await? {
		Found::Here(campaign) => campaign,
		Found::Missing(message) => return Ok(Found::Missing(message)),
	};

	let events = connection.campaign_events(id, PageArgs::first(MAX_CAMPAIGN_EVENTS_PAGE));
	let report = async {
		match &campaign.send_key {
			Some(key) => connection.report(key.clone()).await.map(Some),
			None => Ok(None),
		}
	};
	let (events, report) = futures::try_join!(events, report)?;

	let report = match report {
		Some(Found::Here(report)) => Some(report),
		// A launched campaign whose send retention has since pruned.
		Some(Found::Missing(_)) | None => None,
	};

	let refresh = format!("{BASE}/notifications/campaigns/{id}");
	let target = campaign.draft.target.as_ref().map(target_summary);
	let shows = super::first_shows(
		campaign.draft.spec.visible_at,
		campaign.draft.spec.local_time.as_ref(),
	);
	let scheduled = shows.is_some_and(|at| at > now);

	let (status, byline) = match campaign.state {
		CampaignState::Draft => (
			(Tone::Info, "Draft".to_owned()),
			format!(
				"Saved {} by {}",
				super::ago(campaign.updated_at, now),
				campaign.updated_by
			),
		),
		CampaignState::Archived => (
			(Tone::Info, "Archived".to_owned()),
			format!(
				"Archived; last changed {} by {}",
				super::ago(campaign.updated_at, now),
				campaign.updated_by
			),
		),
		CampaignState::Cancelled => (
			(Tone::Warn, "Cancelled".to_owned()),
			format!(
				"Cancelled {} by {}",
				super::ago(campaign.cancelled_at.unwrap_or(campaign.updated_at), now),
				campaign.cancelled_by.as_deref().unwrap_or("someone")
			),
		),
		CampaignState::Launched => {
			let status = report.as_ref().map_or_else(
				|| (Tone::Good, "Sent".to_owned()),
				|report| super::list::send_status(report.progress.state, shows, now),
			);
			let mut byline = format!(
				"Launched {} by {}",
				super::ago(campaign.launched_at.unwrap_or(campaign.updated_at), now),
				campaign.launched_by.as_deref().unwrap_or("someone")
			);

			if let Some(at) = shows.filter(|_| scheduled) {
				let _ = write!(byline, "; goes out {}", super::ahead(at, now));
			}

			(status, byline)
		}
	};
	let back = super::list::tab_href(match campaign.state {
		CampaignState::Draft => Tab::Drafts,
		CampaignState::Launched if scheduled => Tab::Scheduled,
		_ => Tab::Sent,
	});

	let message = message(&campaign.draft.spec, target.as_ref(), now);

	let sent = match &report {
		Some(report) => Some(sent(connection, report).await?),
		None => None,
	};

	let pending = sent.is_none().then(|| pending(&campaign));
	// A launched send nobody can see yet can still be stopped.
	let cancel = (campaign.state == CampaignState::Launched && scheduled).then(|| id.to_string());
	let events = events
		.items
		.iter()
		.map(|event| event_of(event, now))
		.collect();
	// What was sent, once it was: the spec the service stored with the
	// send, or the launched draft's when retention pruned it.
	let drawers = match &campaign.send_key {
		Some(key) if campaign.state != CampaignState::Draft => {
			let spec = report
				.as_ref()
				.and_then(|report| report.spec.clone())
				.unwrap_or_else(|| campaign.draft.spec.clone());
			vec![workings(
				key,
				&spec,
				campaign.draft.target.as_ref(),
				sent.as_ref(),
				pending.as_deref(),
				&message.schedule,
			)]
		}

		_ => Vec::new(),
	};

	Ok(Found::Here((
		campaign.draft.name.clone(),
		Ledger {
			status,
			byline,
			key: campaign.send_key.clone(),
			refresh,
			back,
			message,
			sent,
			pending,
			events,
			cancel,
		},
		drawers,
	)))
}

/// The Workings of a send that was made, filled with what it was and what
/// it came to.
fn workings(
	key: &str,
	spec: &SendSpec,
	target: Option<&SendTarget>,
	sent: Option<&Sent>,
	pending: Option<&str>,
	when: &str,
) -> Drawer {
	send_workings::drawer(&Bench {
		key,
		spec,
		target,
		proofs: None,
		counts: match (sent, pending) {
			(Some(sent), _) => Counts::Sent(sent),
			(None, why) => Counts::Uncounted(why.unwrap_or("nothing was counted")),
		},

		deliver: Deliver::Sent { when },
	})
}

/// What a campaign with nothing to count says instead.
fn pending(campaign: &SavedCampaign) -> String {
	match (campaign.state, &campaign.send_key) {
		(CampaignState::Draft, _) => {
			"It hasn't been launched, so nothing was sent and there's nothing to count yet. Send \
			 it from its composer's review."
				.to_owned()
		}
		(_, Some(_)) => {
			"Its send is no longer stored: retention pruned it, and its counts with it.".to_owned()
		}
		(_, None) => "It was put away before it was ever launched.".to_owned(),
	}
}

/// A send the app's server made: its title, and its ledger.
pub(crate) async fn send(
	connection: &Connection,
	key: String,
	now: DateTime<Utc>,
) -> Result<Found<(String, Ledger, Vec<Drawer>)>, Failure> {
	let report = match connection.report(key.clone()).await? {
		Found::Here(report) => report,
		Found::Missing(message) => return Ok(Found::Missing(message)),
	};

	let spec = report.spec.clone().unwrap_or_default();
	let shows = super::first_shows(spec.visible_at, spec.local_time.as_ref());
	let status = super::list::send_status(report.progress.state, shows, now);
	let mut byline = format!("Sent by your server {}", super::ago(report.created_at, now));

	if let Some(at) = shows.filter(|at| *at > now) {
		byline = format!(
			"Made by your server {}; goes out {}",
			super::ago(report.created_at, now),
			super::ahead(at, now)
		);
	}

	let message = message(&spec, Some(&report.target), now);
	let sent = sent(connection, &report).await?;
	let target = estimate_target(&report.target);
	let drawer = workings(
		&key,
		&spec,
		target.as_ref(),
		Some(&sent),
		None,
		&message.schedule,
	);

	Ok(Found::Here((
		key.clone(),
		Ledger {
			status,
			byline,
			key: Some(key.clone()),
			refresh: format!("{BASE}/notifications/sends/{}", super::encode(&key)),
			back: super::list::tab_href(Tab::Server),
			message,
			sent: Some(sent),
			pending: None,
			events: Vec::new(),
			cancel: None,
		},
		vec![drawer],
	)))
}

/// What a draft's target is, without naming anyone.
fn target_summary(target: &SendTarget) -> TargetSummary {
	let mut summary = TargetSummary::default();

	match target {
		SendTarget::Recipients(people) => {
			summary.kind = TargetKind::Recipients;
			summary.recipients = u32::try_from(people.len()).unwrap_or(u32::MAX);
		}
		SendTarget::Topic(topic) => {
			summary.kind = TargetKind::Topic;
			summary.text = Some(topic.clone());
		}
		SendTarget::Condition(condition) => {
			summary.kind = TargetKind::Condition;
			summary.text = Some(condition.clone());
		}
		SendTarget::Everyone => summary.kind = TargetKind::Everyone,
		SendTarget::EveryoneExcept(condition) => {
			summary.kind = TargetKind::EveryoneExcept;
			summary.text = Some(condition.clone());
		}
	}

	summary
}

/// The message as it was written.
fn message(spec: &SendSpec, target: Option<&TargetSummary>, now: DateTime<Utc>) -> Message {
	let schedule = match (&spec.visible_at, &spec.local_time) {
		(Some(at), _) if *at > now => format!("Shows {}", super::ahead(*at, now)),
		(Some(at), _) => format!("Showed {}", super::ago(*at, now)),
		(None, Some(local)) => {
			format!(
				"At {} in each person's own time zone",
				local.at.replace('T', " ")
			)
		}
		(None, None) => "At once".to_owned(),
	};

	Message {
		title: spec.title.clone(),
		body: spec.body.clone(),
		category: spec.category.clone(),

		kind: match spec.options.kind {
			MessageKind::Notification => "Notification",
			MessageKind::Data => "Silent data message",
		}
		.to_owned(),
		audience: super::audience(target),
		schedule,
	}
}

/// What became of a send: its fanout, its people, its devices, and when
/// it was read.
async fn sent(connection: &Connection, report: &SendSummary) -> Result<Sent, Failure> {
	let progress = &report.progress;
	let done = u64::from(progress.delivered) + u64::from(progress.skipped_opted_out);
	let targeted = u64::from(progress.targeted).max(done);

	let fanout = match progress.state {
		SendState::FanningOut => {
			let estimate = match estimate_target(&report.target) {
				Some(target) => Some(connection.estimate(target).await?),
				None => None,
			};

			let (total, about) = estimate.map_or((targeted, true), |estimate| {
				(
					u64::from(estimate.targeted).max(done),
					!estimate.exact || u64::from(estimate.targeted) < done,
				)
			});
			Fanout {
				done: as_f64(done),
				total: as_f64(total),
				text: format!(
					"{} of {}{}",
					super::thousands(done),
					if about { "about " } else { "" },
					super::people(total)
				),
				detail: "Still fanning out: each batch writes the next people's rows. The total \
				         is the audience as it stands now. Refresh to see how far it got."
					.to_owned(),
			}
		}
		SendState::Cancelled => Fanout {
			done: as_f64(done),
			total: as_f64(targeted),
			text: format!("{} of {}", super::thousands(done), super::people(targeted)),
			detail: "Cancelled: whatever nobody had seen yet was stopped.".to_owned(),
		},
		SendState::Complete => Fanout {
			done: as_f64(done),
			total: as_f64(targeted),
			text: format!("{} of {}", super::thousands(done), super::people(targeted)),
			detail: "Complete: everyone the audience matched got an inbox row, or was skipped \
				         for opting out."
				.to_owned(),
		},
	};

	let people = vec![
		Step {
			name: "Matched".to_owned(),
			count: targeted,
		},
		Step {
			name: "Inbox row".to_owned(),
			count: u64::from(progress.delivered),
		},
		Step {
			name: "Read".to_owned(),
			count: u64::from(report.inbox.read),
		},
		Step {
			name: "Opened".to_owned(),
			count: u64::from(report.inbox.opened),
		},
	];
	let category = report
		.spec
		.as_ref()
		.map_or("its category", |spec| spec.category.as_str());

	let opted_out = match progress.skipped_opted_out {
		0 => format!("Nobody it matched had opted out of `{category}`."),
		1 => {
			format!(
				"1 person had opted out of `{category}` and got nothing: the hatched part before \
				 the inbox."
			)
		}
		count => {
			format!(
				"{} had opted out of `{category}` and got nothing: the hatched part before the \
				 inbox.",
				super::people(u64::from(count))
			)
		}
	};

	let people_note = format!(
		"{opted_out} Read and opened count the {} rows still stored; opened is a tap on the push \
		 or one of its buttons.",
		super::thousands(u64::from(report.inbox.rows))
	);

	let devices = report
		.push
		.iter()
		.map(|counts| {
			let mut states = Vec::new();

			for (count, tone, word) in [
				(counts.accepted, Tone::Good, "accepted"),
				(counts.enqueued, Tone::Info, "waiting"),
				(counts.retrying, Tone::Warn, "retrying"),
				(counts.rejected, Tone::Bad, "rejected"),
				(counts.skipped, Tone::Info, "skipped"),
			] {
				if count > 0 {
					states.push((
						tone,
						format!("{} {word}", super::thousands(u64::from(count))),
					));
				}
			}

			Platform {
				name: super::platform(counts.platform).to_owned(),
				states,
				reasons: counts
					.reasons
					.iter()
					.map(|reason| {
						let (words, todo) = reason_words(reason.reason);
						Reason {
							count: super::thousands(u64::from(reason.count)),
							code: reason.reason.as_str().to_owned(),
							words: words.to_owned(),
							todo: todo.to_owned(),
						}
					})
					.collect(),
			}
		})
		.collect();
	let (reads, read_hours) = reads(report);

	Ok(Sent {
		fanout,
		people,
		people_note,
		devices,
		reads,
		read_hours,
	})
}

/// The target a fanout walks, to estimate how many it will reach: only a
/// topic, condition, everyone, or everyone-except send fans out as a job.
fn estimate_target(target: &TargetSummary) -> Option<SendTarget> {
	match target.kind {
		TargetKind::Topic => target.text.clone().map(SendTarget::Topic),
		TargetKind::Condition => target.text.clone().map(SendTarget::Condition),
		TargetKind::Everyone => Some(SendTarget::Everyone),
		TargetKind::EveryoneExcept => target.text.clone().map(SendTarget::EveryoneExcept),
		TargetKind::Recipients => None,
	}
}

#[expect(clippy::cast_precision_loss, reason = "a count, drawn as a share")]
fn as_f64(value: u64) -> f64 {
	value as f64
}

/// Reads in each hour after the send was made, from the hour it was made
/// in to the last hour anyone read it, and the first and last hours'
/// labels. Empty when nobody has read it.
fn reads(report: &SendSummary) -> (Vec<u64>, (String, String)) {
	let Some(first) = report
		.created_at
		.with_minute(0)
		.and_then(|at| at.with_second(0))
		.and_then(|at| at.with_nanosecond(0))
	else {
		return (Vec::new(), (String::new(), String::new()));
	};
	let mut hours: Vec<u64> = Vec::new();

	for hour in &report.reads_by_hour {
		let Ok(index) = usize::try_from((hour.hour - first).num_hours()) else {
			continue;
		};

		if index >= MAX_REPORT_HOURS {
			continue;
		}

		if hours.len() <= index {
			hours.resize(index + 1, 0);
		}

		hours[index] += u64::from(hour.read);
	}

	let last = hours.len().saturating_sub(1);
	(hours, ("0 h".to_owned(), format!("{last} h")))
}

/// What a reason code means, and what to do about it.
pub(crate) fn reason_words(reason: DeliveryReason) -> (&'static str, &'static str) {
	match reason {
		DeliveryReason::EndpointRevoked => (
			"The device was signed out or removed before the push went.",
			"Nothing: the person will get it in their inbox.",
		),
		DeliveryReason::EndpointUnavailable => (
			"The device was already marked gone by an earlier push.",
			"Nothing: it stops being counted once its app enrolls again.",
		),
		DeliveryReason::Expired => (
			"The message expired before it could be pushed.",
			"Give it a later expiry, or send sooner.",
		),
		DeliveryReason::Cancelled => ("The send was cancelled first.", "Nothing."),
		DeliveryReason::OptedOut => (
			"The person opted out of the category after it was queued.",
			"Nothing: their choice wins.",
		),
		DeliveryReason::TransportUnavailable => (
			"This server has no credentials for the platform.",
			"Configure the platform's push credentials on the service.",
		),
		DeliveryReason::Paused => (
			"Pushes were paused when it was due.",
			"Check the service's push allowance, then send again.",
		),
		DeliveryReason::Oversized => (
			"The message is too large for the provider, even trimmed.",
			"Shorten the title, body, or data.",
		),
		DeliveryReason::Unregistered => (
			"The provider says the device token no longer exists.",
			"Nothing: the device was marked gone and won't be pushed again.",
		),
		DeliveryReason::ProviderRejected => (
			"The provider refused the message as malformed.",
			"Check the message's options against the platform's limits.",
		),
		DeliveryReason::AttemptsExhausted => (
			"Every attempt failed before the provider took it.",
			"Check the provider's status; the person still has it in their inbox.",
		),
		DeliveryReason::HorizonExceeded => (
			"The push's delivery window ended before it went.",
			"Give the push a longer lifetime, or send sooner.",
		),
		DeliveryReason::RetryOverflow => (
			"The next retry's time couldn't be worked out.",
			"Report it: this is a bug in the service.",
		),
		DeliveryReason::OperatorConfiguration => (
			"The provider refused this server's credentials or project for the device.",
			"Check the key, topic, environment, or project the platform is configured with.",
		),
		DeliveryReason::SubscriptionUnusable => (
			"The browser's subscription can't be encrypted to.",
			"Nothing: the browser needs to subscribe again.",
		),
		DeliveryReason::PlatformUnsupported => (
			"The platform can't take this kind of message: a silent one to a browser.",
			"Send browsers a visible notification instead.",
		),
	}
}

/// One thing done to a campaign.
fn event_of(event: &leptoskit_notifications::campaign::CampaignEvent, now: DateTime<Utc>) -> Event {
	let word = match event.kind {
		CampaignEventKind::Created => "Created",
		CampaignEventKind::Tested => "Tested",
		CampaignEventKind::Launched => "Launched",
		CampaignEventKind::Cancelled => "Cancelled",
		CampaignEventKind::Archived => "Archived",
	};

	let mut detail = format!("revision {}", event.revision);

	if let Some(more) = &event.detail {
		detail.push_str(": ");
		detail.push_str(more);
	}

	Event {
		word: word.to_owned(),
		by: event.by.clone(),
		when: super::ago(event.at, now),
		detail,
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn every_reason_says_what_happened_and_what_to_do() {
		for reason in [
			"endpoint_revoked",
			"endpoint_unavailable",
			"expired",
			"cancelled",
			"opted_out",
			"transport_unavailable",
			"paused",
			"oversized",
			"unregistered",
			"provider_rejected",
			"attempts_exhausted",
			"horizon_exceeded",
			"retry_overflow",
			"operator_configuration",
			"subscription_unusable",
			"platform_unsupported",
		] {
			let (words, todo) = reason_words(DeliveryReason::from_str_value(reason).unwrap());
			assert!(words.ends_with('.') && todo.ends_with('.'), "{reason}");
		}
	}
}

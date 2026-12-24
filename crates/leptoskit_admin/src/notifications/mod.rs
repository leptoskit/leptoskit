//! The Messaging area: the main site's notifications service, read through
//! its app-only operations.
//!
//! The pages read real numbers. When the admin isn't connected to the
//! service they say which variables to set; when the service doesn't
//! answer they say so, and show nothing they would have to guess.

pub(crate) mod addressing;
pub(crate) mod audiences;
pub(crate) mod client;
pub(crate) mod compose;
pub(crate) mod delivery;
pub(crate) mod launch;
pub(crate) mod learn;
pub(crate) mod list;

pub(crate) mod results;
pub(crate) mod routes;
pub(crate) mod throttle;

use std::fmt::Write as _;

use chrono::DateTime;
use chrono::Utc;
pub(crate) use client::Connection;
pub(crate) use client::Failure;
use leptoskit_admin_pages::model::notifications::Audience;
use leptoskit_admin_pages::model::notifications::Figure;
use leptoskit_admin_pages::model::notifications::Figures;
use leptoskit_admin_pages::model::notifications::Part;
use leptoskit_notifications::LocalTime;
use leptoskit_notifications::MessageKind;
use leptoskit_notifications::SendEntry;
use leptoskit_notifications::SendFilter;
use leptoskit_notifications::TargetKind;
use leptoskit_notifications::TargetSummary;
use leptoskit_notifications::catalogue::Count;
use leptoskit_notifications::condition::Condition;
use leptoskit_notifications::condition::Test;
use leptoskit_notifications::history::MAX_COUNTED_SENDS;
use leptoskit_notifications::history::MAX_SENDS_PAGE;
use leptoskit_notifications::push::PushPlatform;
use leptoskit_rpc::PageArgs;

use crate::BASE;

/// The most pages of the send history the figures read: 500 sends.
const HISTORY_PAGES: usize = 5;

/// The sends of the last 30 days, newest first, as far as the history was
/// read.
struct Recent {
	sends: Vec<SendEntry>,
	/// Whether every send of the 30 days was read: the history ran out or
	/// reached an older send before [`HISTORY_PAGES`] pages.
	complete: bool,
}

/// The four figures over the send list, read from the service as the app.
pub(crate) async fn figures(
	connection: &Connection,
	now: DateTime<Utc>,
) -> Result<Figures, Failure> {
	// Both are read at once. When neither answers, the overview names the
	// failure, whichever request came back first.
	let (overview, recent) = futures::join!(
		connection.overview(),
		recent(connection, now - chrono::Duration::days(30)),
	);
	let overview = overview?;
	let recent = recent?;

	let reach = Figure {
		label: "People you can reach".to_owned(),
		value: count(overview.people_known),
		parts: Vec::new(),
		detail: "Everyone the service knows, which is who a send to everyone reaches: someone \
		         your app gave an attribute, a topic, a preference, or a device."
			.to_owned(),
	};

	let push = Figure {
		label: "People with push".to_owned(),
		value: String::new(),
		parts: overview
			.people_with_push
			.iter()
			.map(|reach| Part {
				label: platform(reach.platform).to_owned(),
				value: count(reach.people),
				note: (!reach.configured).then(|| "not configured".to_owned()),
			})
			.collect(),
		detail: "People with a live device on each. One person can be on several, so these don't \
		         add up."
			.to_owned(),
	};

	let week_ago = now - chrono::Duration::days(7);
	let this_week: Vec<&SendEntry> = recent
		.sends
		.iter()
		.filter(|send| send.created_at >= week_ago)
		.collect();
	// The history is read newest first, so the week is whole when it was
	// read to the end, or past it.
	let week_whole = recent.complete || this_week.len() < recent.sends.len();
	let rows: u64 = this_week.iter().map(|send| u64::from(send.delivered)).sum();
	let sent_this_week = Figure {
		label: "Sent this week".to_owned(),
		value: format!(
			"{}{}",
			thousands(this_week.len() as u64),
			if week_whole { "" } else { "+" }
		),
		parts: Vec::new(),
		detail: match this_week.len() {
			0 => "Nothing in the last 7 days.".to_owned(),
			1 => format!("One send in the last 7 days, {}.", rows_written(rows)),
			sends => format!("{sends} sends in the last 7 days, {}.", rows_written(rows)),
		},
	};

	let read_rate = read_rate(connection, &recent).await?;

	Ok(Figures {
		reach,
		push,
		sent_this_week,
		read_rate,
	})
}

/// The send history back to `since`, newest first, at most
/// [`HISTORY_PAGES`] pages of it.
async fn recent(connection: &Connection, since: DateTime<Utc>) -> Result<Recent, Failure> {
	let mut sends = Vec::new();
	let mut end = None;

	for _ in 0..HISTORY_PAGES {
		let page = connection
			.sends(
				PageArgs::after(end.take(), MAX_SENDS_PAGE),
				SendFilter::all(),
			)
			.await?;
		let older = page.items.iter().any(|send| send.created_at < since);
		sends.extend(
			page.items
				.into_iter()
				.filter(|send| send.created_at >= since),
		);

		if older || !page.has_more {
			return Ok(Recent {
				sends,
				complete: true,
			});
		}

		end = page.end;
	}

	Ok(Recent {
		sends,
		complete: false,
	})
}

/// How many of the inbox rows the last 30 days' sends wrote were read,
/// over the newest [`MAX_COUNTED_SENDS`] of them, counted in one call. A
/// silent data send writes no inbox row, so it isn't asked about.
async fn read_rate(connection: &Connection, recent: &Recent) -> Result<Figure, Failure> {
	let visible: Vec<&SendEntry> = recent
		.sends
		.iter()
		.filter(|send| send.kind == MessageKind::Notification)
		.collect();
	let asked: Vec<String> = visible
		.iter()
		.take(MAX_COUNTED_SENDS)
		.map(|send| send.key.clone())
		.collect();
	let counted = connection.counts(asked.clone()).await?;
	let (rows, read) = counted.iter().fold((0_u64, 0_u64), |(rows, read), send| {
		(
			rows + u64::from(send.inbox.rows),
			read + u64::from(send.inbox.read),
		)
	});
	let over = if visible.len() > asked.len() || !recent.complete {
		format!("over the newest {} sends of the last 30 days", asked.len())
	} else if asked.len() == 1 {
		"over the one send of the last 30 days".to_owned()
	} else {
		format!("over the {} sends of the last 30 days", asked.len())
	};

	Ok(if rows == 0 {
		Figure {
			label: "Inbox read rate".to_owned(),
			value: "—".to_owned(),
			parts: Vec::new(),
			detail: "No inbox rows from the last 30 days to read yet.".to_owned(),
		}
	} else {
		Figure {
			label: "Inbox read rate".to_owned(),
			value: share(read, rows),
			parts: Vec::new(),
			detail: format!(
				"{} of {} inbox {} read, {over}: in the inbox, by opening the push, or by \
				 dismissing it.",
				thousands(read),
				thousands(rows),
				if rows == 1 { "row" } else { "rows" },
			),
		}
	})
}

/// `12 inbox rows written`.
fn rows_written(rows: u64) -> String {
	match rows {
		1 => "1 inbox row written".to_owned(),
		rows => format!("{} inbox rows written", thousands(rows)),
	}
}

/// `41.7%`: `part` of `whole`, to one decimal.
pub(crate) fn share(part: u64, whole: u64) -> String {
	if whole == 0 {
		return "—".to_owned();
	}

	#[expect(clippy::cast_precision_loss, reason = "a share, shown to one decimal")]
	let share = part as f64 / whole as f64 * 100.0;
	format!("{share:.1}%")
}

/// A capped count as it reads: `1,204`, or `100,000+` past its cap.
pub(crate) fn count(count: Count) -> String {
	let number = thousands(u64::from(count.count));

	if count.exact {
		number
	} else {
		format!("{number}+")
	}
}

/// A campaign's results.
pub(crate) fn results_href(id: uuid::Uuid) -> String {
	format!("{BASE}/notifications/campaigns/{id}")
}

/// `1204` as `1,204`.
pub(crate) fn thousands(value: u64) -> String {
	let digits = value.to_string();
	let mut out = String::with_capacity(digits.len() + digits.len() / 3);

	for (index, digit) in digits.chars().enumerate() {
		if index > 0 && (digits.len() - index).is_multiple_of(3) {
			out.push(',');
		}

		out.push(digit);
	}

	out
}

/// `1 person`, `1,204 people`.
pub(crate) fn people(count: u64) -> String {
	if count == 1 {
		"1 person".to_owned()
	} else {
		format!("{} people", thousands(count))
	}
}

/// A platform's push service, named as the code names it.
pub(crate) fn platform(platform: PushPlatform) -> &'static str {
	match platform {
		PushPlatform::Apns => "APNs",
		PushPlatform::Fcm => "FCM",
		PushPlatform::WebPush => "Web Push",
	}
}

/// `just now`, `4 min ago`, `3 h ago`, `2 days ago`.
pub(crate) fn ago(at: DateTime<Utc>, now: DateTime<Utc>) -> String {
	let unix = |at: DateTime<Utc>| u64::try_from(at.timestamp()).unwrap_or_default();
	crate::infra::ago(unix(at), unix(now))
}

/// `in under a minute`, `in 4 min`, `in 3 h`, `in 2 days`.
pub(crate) fn ahead(at: DateTime<Utc>, now: DateTime<Utc>) -> String {
	let seconds = (at - now).num_seconds().max(0);

	match seconds {
		0..60 => "in under a minute".to_owned(),
		60..3600 => format!("in {} min", seconds / 60),
		3600..86_400 => format!("in {} h", seconds / 3600),
		_ => {
			let days = seconds / 86_400;
			format!("in {days} day{}", if days == 1 { "" } else { "s" })
		}
	}
}

/// The latest offset any time zone has from UTC: a wall-clock time arrives
/// first where the clocks are 14 hours ahead.
const EARLIEST_OFFSET_HOURS: i64 = 14;

/// The first instant a send scheduled this way shows to anyone: its
/// `visible_at`, or where its local time arrives first. `None` for a send
/// that shows at once.
pub(crate) fn first_shows(
	visible_at: Option<DateTime<Utc>>,
	local_time: Option<&LocalTime>,
) -> Option<DateTime<Utc>> {
	visible_at.or_else(|| {
		let wall = local_time?.wall_clock().ok()?;
		Some(wall.and_utc() - chrono::Duration::hours(EARLIEST_OFFSET_HOURS))
	})
}

/// Who a send was for, in words: `Topic` and `news.sports`, `Everyone`,
/// `pro plan in GB`, `Everyone except pro plan`, `3 people`, or a
/// condition's own text.
pub(crate) fn audience(target: Option<&TargetSummary>) -> Audience {
	let Some(target) = target else {
		return Audience {
			words: "No audience yet".to_owned(),
			code: None,
		};
	};
	let text = target.text.clone().unwrap_or_default();

	match target.kind {
		TargetKind::Everyone => Audience {
			words: "Everyone".to_owned(),
			code: None,
		},
		TargetKind::Topic => Audience {
			words: "Topic".to_owned(),
			code: Some(text),
		},

		TargetKind::Condition => match condition_words(&text) {
			Some(words) => Audience { words, code: None },
			None => Audience {
				words: "Condition".to_owned(),
				code: Some(text),
			},
		},

		TargetKind::EveryoneExcept => match condition_words(&text) {
			Some(words) => Audience {
				words: format!("Everyone except {words}"),
				code: None,
			},
			None => Audience {
				words: "Everyone except".to_owned(),
				code: Some(text),
			},
		},

		TargetKind::Recipients => Audience {
			words: if target.recipients == 0 {
				"Named people".to_owned()
			} else {
				people(u64::from(target.recipients))
			},

			code: None,
		},
	}
}

/// A condition that only asks for attributes to equal values, said as
/// words: `user.plan == 'pro' && user.country == 'GB'` is `pro plan in GB`.
/// Anything else is shown as the condition's own text.
fn condition_words(text: &str) -> Option<String> {
	fn leaves<'a>(condition: &'a Condition, into: &mut Vec<(&'a str, &'a str)>) -> bool {
		match condition {
			Condition::And(left, right) => leaves(left, into) && leaves(right, into),
			Condition::Attribute {
				key,
				test: Test::Equals(value),
			} => {
				into.push((key, value));
				true
			}
			_ => false,
		}
	}

	let condition = Condition::parse(text).ok()?;
	let mut pairs = Vec::new();

	if !leaves(&condition, &mut pairs) {
		return None;
	}

	let mut out = pairs
		.iter()
		.filter(|(key, _)| *key != "country")
		.map(|(key, value)| format!("{value} {}", key.replace('_', " ")))
		.collect::<Vec<_>>()
		.join(", ");

	for (_, value) in pairs.iter().filter(|(key, _)| *key == "country") {
		if !out.is_empty() {
			out.push(' ');
		}

		let _ = write!(out, "in {value}");
	}

	(!out.is_empty()).then_some(out)
}

/// `value` as one segment of a path or one value of a query string.
pub(crate) fn encode(value: &str) -> String {
	let mut encoded = String::with_capacity(value.len());

	for byte in value.bytes() {
		if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
			encoded.push(char::from(byte));
		} else {
			let _ = write!(encoded, "%{byte:02X}");
		}
	}

	encoded
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn counts_read_with_separators_and_say_when_they_stopped() {
		assert_eq!(thousands(0), "0");
		assert_eq!(thousands(999), "999");
		assert_eq!(thousands(1_204), "1,204");
		assert_eq!(thousands(1_000_000), "1,000,000");
		assert_eq!(
			count(Count {
				count: 100_000,
				exact: false
			}),
			"100,000+"
		);
		assert_eq!(
			count(Count {
				count: 12,
				exact: true
			}),
			"12"
		);
		assert_eq!(share(1, 3), "33.3%");
		assert_eq!(share(0, 0), "—");
	}

	#[test]
	fn everyone_except_reads_as_who_it_leaves_out() {
		let except = |text: &str| {
			let mut summary = TargetSummary::default();
			summary.kind = TargetKind::EveryoneExcept;
			summary.text = Some(text.to_owned());
			audience(Some(&summary))
		};

		assert_eq!(
			except("user.plan == 'pro'"),
			Audience {
				words: "Everyone except pro plan".to_owned(),
				code: None,
			}
		);
		assert_eq!(
			except("'news.muted' in topics"),
			Audience {
				words: "Everyone except".to_owned(),
				code: Some("'news.muted' in topics".to_owned()),
			}
		);
	}

	#[test]
	fn simple_conditions_read_as_words_and_the_rest_as_their_text() {
		assert_eq!(
			condition_words("user.plan == 'pro' && user.country == 'GB'").as_deref(),
			Some("pro plan in GB")
		);
		assert_eq!(
			condition_words("user.plan == 'pro'").as_deref(),
			Some("pro plan")
		);
		assert_eq!(
			condition_words("user.app_tier == 'gold'").as_deref(),
			Some("gold app tier")
		);
		assert_eq!(
			condition_words("user.country == 'GB'").as_deref(),
			Some("in GB")
		);
		for text in [
			"user.plan == 'pro' || user.plan == 'team'",
			"'news' in topics && user.plan == 'pro'",
			"user.plan != 'pro'",
			"not a condition",
		] {
			assert_eq!(condition_words(text), None, "{text}");
		}
	}

	#[test]
	fn times_read_in_words_both_ways() {
		let now = DateTime::parse_from_rfc3339("2026-12-02T12:00:00Z")
			.unwrap()
			.with_timezone(&Utc);
		assert_eq!(ago(now - chrono::Duration::hours(3), now), "3 h ago");
		assert_eq!(
			ahead(
				now + chrono::Duration::days(3) + chrono::Duration::hours(1),
				now
			),
			"in 3 days"
		);
		assert_eq!(ahead(now, now), "in under a minute");
		let local = LocalTime {
			at: "2026-12-03T09:00".into(),
			default_time_zone: None,
		};
		assert_eq!(
			first_shows(None, Some(&local)).map(|at| at.to_rfc3339()),
			Some("2026-12-02T19:00:00+00:00".to_owned()),
			"nine in the morning arrives first fourteen hours ahead of UTC"
		);
	}

	#[test]
	fn keys_are_encoded_for_an_address() {
		assert_eq!(encode("invoice-paid"), "invoice-paid");
		assert_eq!(encode("a/b c?d"), "a%2Fb%20c%3Fd");
	}
}

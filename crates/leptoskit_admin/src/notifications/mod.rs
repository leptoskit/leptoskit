//! The Messaging area: the main site's notifications service, read through
//! its app-only operations.
//!
//! The page reads real numbers. When the admin isn't connected to the
//! service it says which variables to set; when the service doesn't answer
//! it says so, and shows nothing it would have to guess.

pub(crate) mod client;
pub(crate) mod routes;

use chrono::DateTime;
use chrono::Utc;
pub(crate) use client::Connection;
pub(crate) use client::Failure;
use leptoskit_admin_pages::model::notifications::Figure;
use leptoskit_admin_pages::model::notifications::Figures;
use leptoskit_admin_pages::model::notifications::Part;
use leptoskit_notifications::MessageKind;
use leptoskit_notifications::SendEntry;
use leptoskit_notifications::catalogue::Count;
use leptoskit_notifications::history::MAX_SENDS_PAGE;
use leptoskit_notifications::push::PushPlatform;
use leptoskit_rpc::PageArgs;

/// The most pages of the send history the figures read: 500 sends.
const HISTORY_PAGES: usize = 5;

/// The most sends whose reports the read rate adds up. Each report is
/// three reads over one send's own rows, so this bounds what one view of
/// the page costs the service.
const REPORTS: usize = 20;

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
	let (overview, recent) = futures::try_join!(
		connection.overview(),
		recent(connection, now - chrono::Duration::days(30)),
	)?;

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
			.map(|reach| {
				Part {
					label: platform(reach.platform).to_owned(),
					value: count(reach.people),
					note: (!reach.configured).then(|| "not configured".to_owned()),
				}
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
			.sends(PageArgs::after(end.take(), MAX_SENDS_PAGE))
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
/// over the newest [`REPORTS`] of them. A silent data send writes no inbox
/// row, so it isn't asked about.
async fn read_rate(connection: &Connection, recent: &Recent) -> Result<Figure, Failure> {
	let visible: Vec<&SendEntry> = recent
		.sends
		.iter()
		.filter(|send| send.kind == MessageKind::Notification)
		.collect();
	let asked: Vec<&SendEntry> = visible.iter().copied().take(REPORTS).collect();
	let reports =
		futures::future::try_join_all(asked.iter().map(|send| connection.report(send.key.clone())))
			.await?;
	let (rows, read) = reports.iter().fold((0_u64, 0_u64), |(rows, read), report| {
		(
			rows + u64::from(report.inbox.rows),
			read + u64::from(report.inbox.read),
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
		#[expect(clippy::cast_precision_loss, reason = "a share, shown to one decimal")]
		let share = read as f64 / rows as f64 * 100.0;
		Figure {
			label: "Inbox read rate".to_owned(),
			value: format!("{share:.1}%"),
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

/// A capped count as it reads: `1,204`, or `100,000+` past its cap.
fn count(count: Count) -> String {
	let number = thousands(u64::from(count.count));

	if count.exact {
		number
	} else {
		format!("{number}+")
	}
}

/// `1204` as `1,204`.
fn thousands(value: u64) -> String {
	let digits = value.to_string();
	let mut out = String::with_capacity(digits.len() + digits.len() / 3);

	for (index, digit) in digits.chars().enumerate() {
		if index > 0 && (digits.len() - index) % 3 == 0 {
			out.push(',');
		}

		out.push(digit);
	}

	out
}

/// A platform's push service, named as the code names it.
fn platform(platform: PushPlatform) -> &'static str {
	match platform {
		PushPlatform::Apns => "APNs",
		PushPlatform::Fcm => "FCM",
		PushPlatform::WebPush => "Web Push",
	}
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
	}
}

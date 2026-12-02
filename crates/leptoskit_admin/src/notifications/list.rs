//! The send list: the four figures, then the tabs Drafts · Scheduled ·
//! Sent · From your server, each a page of rows.
//!
//! The campaign tabs are read from the campaigns themselves, newest first,
//! at most [`WALK_PAGES`] pages of them, and sorted into their tab by
//! where each stands: a draft, launched for a time still ahead, or out.
//! The service keeps no column a schedule could be filtered on, and
//! campaigns are written by people, so a few hundred go back a long way.
//! The server's tab is a page of the service's own history, filtered to
//! the sends no campaign made, and counted by the service.
//!
//! Every row's delivered and read numbers come from one `send_counts`
//! call for the page, never a report per row.

use chrono::DateTime;
use chrono::Utc;
use leptoskit_admin_pages::components::Tone;
use leptoskit_admin_pages::model::notifications::SendList;
use leptoskit_admin_pages::model::notifications::SendRow;
use leptoskit_admin_pages::model::notifications::Source;
use leptoskit_admin_pages::model::notifications::Tab;
use leptoskit_admin_pages::model::notifications::TabLink;
use leptoskit_notifications::CountedSend;
use leptoskit_notifications::SendEntry;
use leptoskit_notifications::SendFilter;
use leptoskit_notifications::SendOrigin;
use leptoskit_notifications::SendState;
use leptoskit_notifications::campaign::CampaignEntry;
use leptoskit_notifications::campaign::CampaignFilter;
use leptoskit_notifications::campaign::CampaignState;
use leptoskit_notifications::campaign::MAX_CAMPAIGNS_PAGE;
use leptoskit_rpc::PageArgs;

use super::Connection;
use super::Failure;
use crate::BASE;

/// Rows on one page of a tab.
pub(crate) const PAGE_ROWS: u32 = 25;

/// The most pages of campaigns the campaign tabs read: 500 campaigns.
const WALK_PAGES: usize = 10;

/// The campaigns, newest first, as far as they were read.
pub(crate) struct Walk {
	pub campaigns: Vec<CampaignEntry>,
	/// Whether every campaign was read.
	pub complete: bool,
}

/// Every campaign, newest first, at most [`WALK_PAGES`] pages of them.
pub(crate) async fn walk(connection: &Connection) -> Result<Walk, Failure> {
	let mut campaigns = Vec::new();
	let mut end = None;

	for _ in 0..WALK_PAGES {
		let page = connection
			.campaigns(
				PageArgs::after(end.take(), MAX_CAMPAIGNS_PAGE),
				CampaignFilter::all(),
			)
			.await?;
		campaigns.extend(page.items);

		if !page.has_more {
			return Ok(Walk {
				campaigns,
				complete: true,
			});
		}

		end = page.end;
	}

	Ok(Walk {
		campaigns,
		complete: false,
	})
}

/// The tab a campaign belongs on, or `None` for one put away before it
/// was ever launched.
pub(crate) fn tab_of(campaign: &CampaignEntry, now: DateTime<Utc>) -> Option<Tab> {
	match campaign.state {
		CampaignState::Draft => Some(Tab::Drafts),
		CampaignState::Launched if ahead(campaign, now) => Some(Tab::Scheduled),
		CampaignState::Launched | CampaignState::Cancelled => Some(Tab::Sent),
		CampaignState::Archived => campaign.send_key.as_ref().map(|_| Tab::Sent),
	}
}

/// Whether a campaign's time is still ahead: nobody has it yet.
fn ahead(campaign: &CampaignEntry, now: DateTime<Utc>) -> bool {
	super::first_shows(campaign.visible_at, campaign.local_time.as_ref()).is_some_and(|at| at > now)
}

/// The list's address on `tab`.
pub(crate) fn tab_href(tab: Tab) -> String {
	href(tab, None)
}

/// The list's address for `tab`, and for the page after `after`.
fn href(tab: Tab, after: Option<&str>) -> String {
	match after {
		Some(after) => {
			format!(
				"{BASE}/notifications?tab={}&after={}",
				tab.param(),
				super::encode(after)
			)
		}
		None => format!("{BASE}/notifications?tab={}", tab.param()),
	}
}

/// The send list on `tab` (or the tab that has something to show), from
/// the page after `after`.
pub(crate) async fn list(
	connection: &Connection,
	now: DateTime<Utc>,
	tab: Option<Tab>,
	after: Option<String>,
	compose: bool,
) -> Result<SendList, Failure> {
	// All three are read at once. When more than one doesn't answer, the
	// figures name the failure first, so the page says the same thing
	// whichever request came back first.
	let (figures, walk, server) = futures::join!(
		super::figures(connection, now),
		walk(connection),
		connection.count_sends(SendFilter::all().from_origin(SendOrigin::Server)),
	);
	let figures = figures?;
	let walk = walk?;
	let server = server?;
	let in_tab = |wanted: Tab| -> Vec<&CampaignEntry> {
		walk.campaigns
			.iter()
			.filter(|campaign| tab_of(campaign, now) == Some(wanted))
			.collect()
	};
	let tab = tab.unwrap_or_else(|| {
		if !in_tab(Tab::Sent).is_empty() || !in_tab(Tab::Scheduled).is_empty() {
			Tab::Sent
		} else if !in_tab(Tab::Drafts).is_empty() {
			Tab::Drafts
		} else {
			Tab::Server
		}
	});
	let more = if walk.complete { "" } else { "+" };
	let tabs = [Tab::Drafts, Tab::Scheduled, Tab::Sent, Tab::Server]
		.into_iter()
		.map(|each| {
			TabLink {
				tab: each,
				href: href(each, None),
				count: Some(match each {
					Tab::Server => super::count(server),
					_ => format!("{}{more}", super::thousands(in_tab(each).len() as u64)),
				}),
			}
		})
		.collect();

	let (rows, older) = if tab == Tab::Server {
		server_rows(connection, now, after.clone()).await?
	} else {
		campaign_rows(connection, now, tab, &in_tab(tab), after.as_deref()).await?
	};
	let note = (!walk.complete && tab != Tab::Server).then(|| {
		format!(
			"Drafts, Scheduled and Sent look through the newest {} campaigns.",
			walk.campaigns.len()
		)
	});

	Ok(SendList {
		figures,
		tab,
		tabs,
		rows,
		older,
		newest: after.map(|_| href(tab, None)),
		note,
		compose,
	})
}

/// A page of the campaigns on `tab`: the ones after the campaign `after`
/// names, and the next page's address.
async fn campaign_rows(
	connection: &Connection,
	now: DateTime<Utc>,
	tab: Tab,
	campaigns: &[&CampaignEntry],
	after: Option<&str>,
) -> Result<(Vec<SendRow>, Option<String>), Failure> {
	let start = after
		.and_then(|after| {
			campaigns
				.iter()
				.position(|campaign| campaign.id.to_string() == after)
		})
		.map_or(0, |index| index + 1);
	let page: Vec<&CampaignEntry> = campaigns
		.iter()
		.skip(start)
		.take(PAGE_ROWS as usize)
		.copied()
		.collect();
	let older = (start + page.len() < campaigns.len())
		.then(|| {
			page.last()
				.map(|last| href(tab, Some(&last.id.to_string())))
		})
		.flatten();
	let counted = connection
		.counts(
			page.iter()
				.filter_map(|campaign| campaign.send_key.clone())
				.collect(),
		)
		.await?;
	let rows = page
		.iter()
		.map(|campaign| {
			let counts = campaign
				.send_key
				.as_ref()
				.and_then(|key| counted.iter().find(|counted| counted.key == *key));
			campaign_row(campaign, counts, now)
		})
		.collect();

	Ok((rows, older))
}

/// Where a campaign stands, as a word.
fn campaign_status(
	campaign: &CampaignEntry,
	counts: Option<&CountedSend>,
	now: DateTime<Utc>,
) -> (Tone, String) {
	let word = |tone, word: &str| (tone, word.to_owned());

	match campaign.state {
		CampaignState::Draft => word(Tone::Info, "Draft"),
		CampaignState::Cancelled => word(Tone::Warn, "Cancelled"),
		CampaignState::Archived => word(Tone::Info, "Archived"),
		CampaignState::Launched if ahead(campaign, now) => word(Tone::Info, "Scheduled"),
		CampaignState::Launched => {
			match counts.map(|counts| counts.progress.state) {
				Some(SendState::FanningOut) => word(Tone::Info, "Sending"),
				Some(SendState::Cancelled) => word(Tone::Warn, "Cancelled"),
				_ => word(Tone::Good, "Sent"),
			}
		}
	}
}

fn campaign_row(
	campaign: &CampaignEntry,
	counts: Option<&CountedSend>,
	now: DateTime<Utc>,
) -> SendRow {
	let shows = super::first_shows(campaign.visible_at, campaign.local_time.as_ref());
	let when = match (campaign.state, shows) {
		(CampaignState::Draft, _) => format!("saved {}", super::ago(campaign.updated_at, now)),
		(CampaignState::Cancelled, _) => "cancelled".to_owned(),
		(_, Some(at)) if at > now => format!("goes out {}", super::ahead(at, now)),
		(_, Some(at)) => format!("went out {}", super::ago(at, now)),
		(_, None) => {
			format!(
				"sent {}",
				super::ago(campaign.launched_at.unwrap_or(campaign.updated_at), now)
			)
		}
	};
	let by = match campaign.state {
		CampaignState::Draft => campaign.updated_by.clone(),
		_ => {
			campaign
				.launched_by
				.clone()
				.unwrap_or_else(|| campaign.updated_by.clone())
		}
	};
	let (delivered, read) = numbers(counts, shows.is_some_and(|at| at > now));

	SendRow {
		status: campaign_status(campaign, counts, now),
		name: campaign.name.clone(),
		key: false,
		title: campaign.title.clone(),
		audience: super::audience(campaign.target.as_ref()),
		when,
		delivered,
		read,
		by,
		// A draft opens in the composer; anything launched, at its results.
		href: if campaign.state == CampaignState::Draft {
			super::compose::edit_href(campaign.id)
		} else {
			format!("{BASE}/notifications/campaigns/{}", campaign.id)
		},
		source: Source::Campaign {
			id: campaign.id.to_string(),
			revision: campaign.revision,
			draft: campaign.state == CampaignState::Draft,
		},
	}
}

/// A page of the server's own sends after the cursor `after`, and the
/// next page's address.
async fn server_rows(
	connection: &Connection,
	now: DateTime<Utc>,
	after: Option<String>,
) -> Result<(Vec<SendRow>, Option<String>), Failure> {
	let page = connection
		.sends(
			PageArgs::after(after, PAGE_ROWS),
			SendFilter::all().from_origin(SendOrigin::Server),
		)
		.await?;
	let counted = connection
		.counts(page.items.iter().map(|send| send.key.clone()).collect())
		.await?;
	let rows = page
		.items
		.iter()
		.map(|send| {
			server_row(
				send,
				counted.iter().find(|counted| counted.key == send.key),
				now,
			)
		})
		.collect();
	let older = page
		.has_more
		.then(|| page.end.as_deref().map(|end| href(Tab::Server, Some(end))))
		.flatten();

	Ok((rows, older))
}

/// Where a send stands, as a word.
pub(crate) fn send_status(
	state: SendState,
	shows: Option<DateTime<Utc>>,
	now: DateTime<Utc>,
) -> (Tone, String) {
	match state {
		SendState::Cancelled => (Tone::Warn, "Cancelled".to_owned()),
		SendState::FanningOut => (Tone::Info, "Sending".to_owned()),
		SendState::Complete if shows.is_some_and(|at| at > now) => {
			(Tone::Info, "Scheduled".to_owned())
		}
		SendState::Complete => (Tone::Good, "Sent".to_owned()),
	}
}

fn server_row(send: &SendEntry, counts: Option<&CountedSend>, now: DateTime<Utc>) -> SendRow {
	let shows = super::first_shows(send.visible_at, send.local_time.as_ref());
	let when = match shows {
		Some(at) if at > now => format!("goes out {}", super::ahead(at, now)),
		_ => super::ago(send.created_at, now),
	};
	let (delivered, read) = numbers(counts, shows.is_some_and(|at| at > now));

	SendRow {
		status: send_status(send.state, shows, now),
		name: send.key.clone(),
		key: true,
		title: send.title.clone(),
		audience: super::audience(Some(&send.target)),
		when,
		delivered,
		read,
		by: "your server".to_owned(),
		href: format!("{BASE}/notifications/sends/{}", super::encode(&send.key)),
		source: Source::Send {
			key: send.key.clone(),
		},
	}
}

/// A row's delivered and read numbers, or dashes before there's a send.
/// A send that doesn't show until later has rows waiting, not delivered,
/// and nobody can have read them.
fn numbers(counts: Option<&CountedSend>, waiting: bool) -> (String, String) {
	let Some(counts) = counts else {
		return ("—".to_owned(), "—".to_owned());
	};
	let delivered = super::thousands(u64::from(counts.progress.delivered));

	if waiting {
		return (format!("{delivered} waiting"), "—".to_owned());
	}

	let delivered = format!("{delivered} delivered");
	let read = if counts.inbox.rows == 0 {
		"—".to_owned()
	} else {
		format!(
			"{} read",
			super::share(u64::from(counts.inbox.read), u64::from(counts.inbox.rows))
		)
	};

	(delivered, read)
}

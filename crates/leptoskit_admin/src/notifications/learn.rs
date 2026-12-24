//! What the Notifications track's lessons are checked against: the
//! campaigns the service holds and their trails, read as the app for one
//! signed-in admin.
//!
//! The facts cost one page of campaigns and the trails of at most
//! [`TRAILS_READ`] of them, and are kept for [`FACTS_FOR`] per admin, so a
//! run of pages asks once. Anything the admin does through the composer
//! forgets them, so the next page shows it.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::PoisonError;
use std::time::Duration;
use std::time::Instant;

use chrono::DateTime;
use chrono::Utc;
use leptoskit_notifications::campaign::CampaignEntry;
use leptoskit_notifications::campaign::CampaignEventKind;
use leptoskit_notifications::campaign::CampaignFilter;
use leptoskit_notifications::campaign::CampaignState;
use leptoskit_notifications::campaign::MAX_CAMPAIGNS_PAGE;
use leptoskit_rpc::PageArgs;

use super::Connection;
use super::Failure;

/// How long [`Facts`] are reused before they're read again.
const FACTS_FOR: Duration = Duration::from_secs(5);

/// The newest campaigns whose trails are read for a test.
const TRAILS_READ: usize = 10;

/// One campaign, as a lesson names it.
#[derive(Clone, Debug)]
pub(crate) struct Named {
	pub id: uuid::Uuid,
	/// Its name, or its title while it is still the untitled one.
	pub name: String,
}

/// What one admin has done with notifications, as the service holds it.
#[derive(Clone, Debug, Default)]
pub(crate) struct Facts {
	/// A campaign of theirs with a title.
	pub drafted: Option<Named>,
	/// A campaign of theirs with an audience, and the audience in words.
	pub addressed: Option<(Named, String)>,
	/// A campaign they tested on their own devices, and when.
	pub tested: Option<(Named, DateTime<Utc>)>,
	/// A campaign they launched, when, and whether it shows later.
	pub launched: Option<(Named, DateTime<Utc>, bool)>,
	/// Their newest draft, which the composer's lessons open.
	pub draft: Option<uuid::Uuid>,
}

/// The facts kept per admin, with when they were read.
#[derive(Clone, Default)]
pub(crate) struct Kept(Arc<Mutex<HashMap<String, (Instant, Facts)>>>);

impl Kept {
	fn get(&self, who: &str) -> Option<Facts> {
		self.0
			.lock()
			.unwrap_or_else(PoisonError::into_inner)
			.get(who)
			.filter(|(at, _)| at.elapsed() < FACTS_FOR)
			.map(|(_, facts)| facts.clone())
	}

	fn put(&self, who: &str, facts: Facts) {
		self.0
			.lock()
			.unwrap_or_else(PoisonError::into_inner)
			.insert(who.to_owned(), (Instant::now(), facts));
	}

	/// Forgets `who`'s facts, after they changed something.
	pub(crate) fn forget(&self, who: &str) {
		self.0
			.lock()
			.unwrap_or_else(PoisonError::into_inner)
			.remove(who);
	}
}

fn named(entry: &CampaignEntry) -> Named {
	Named {
		id: entry.id,

		name: if entry.name == super::compose::UNTITLED && !entry.title.is_empty() {
			entry.title.clone()
		} else {
			entry.name.clone()
		},
	}
}

impl Connection {
	/// What `who`, as the service records them, has done with
	/// notifications.
	pub(crate) async fn learn_facts(&self, who: &str) -> Result<Facts, Failure> {
		if let Some(facts) = self.kept().get(who) {
			return Ok(facts);
		}

		let page = self
			.campaigns(PageArgs::first(MAX_CAMPAIGNS_PAGE), CampaignFilter::all())
			.await?;
		let theirs = |entry: &&CampaignEntry| {
			entry.updated_by == who || entry.launched_by.as_deref() == Some(who)
		};
		let mine: Vec<&CampaignEntry> = page.items.iter().filter(theirs).collect();
		let mut facts = Facts {
			drafted: mine
				.iter()
				.find(|entry| !entry.title.trim().is_empty())
				.map(|entry| named(entry)),
			addressed: mine.iter().find_map(|entry| {
				let target = entry.target.as_ref()?;
				let audience = super::audience(Some(target));
				Some((
					named(entry),
					match audience.code {
						Some(code) => format!("{} {code}", audience.words.to_lowercase()),
						None => audience.words,
					},
				))
			}),

			launched: page.items.iter().find_map(|entry| {
				(entry.launched_by.as_deref() == Some(who)).then_some(())?;
				let at = entry.launched_at?;
				let later = super::first_shows(entry.visible_at, entry.local_time.as_ref())
					.is_some_and(|shows| shows > at);
				Some((named(entry), at, later))
			}),
			draft: mine
				.iter()
				.find(|entry| entry.state == CampaignState::Draft)
				.map(|entry| entry.id),
			tested: None,
		};

		for entry in page.items.iter().take(TRAILS_READ) {
			let trail = self
				.campaign_events(
					entry.id,
					PageArgs::first(leptoskit_notifications::campaign::MAX_CAMPAIGN_EVENTS_PAGE),
				)
				.await?;

			if let Some(event) = trail
				.items
				.iter()
				.rev()
				.find(|event| event.kind == CampaignEventKind::Tested && event.by == who)
			{
				facts.tested = Some((named(entry), event.at));
				break;
			}
		}

		self.kept().put(who, facts.clone());
		Ok(facts)
	}
}

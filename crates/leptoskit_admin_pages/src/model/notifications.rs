//! The Messaging area: the send list with its four figures, the results of
//! one send, and the audiences a send can be addressed to.
//!
//! Every number is read from the notifications service by the admin's
//! server, as the app. The pages carry words and numbers already
//! formatted, and never the service's token.

use serde::Deserialize;
use serde::Serialize;

use crate::components::Tone;

/// What a Messaging page can show.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum State<T> {
	/// The admin has no notifications service to read.
	NotConfigured,
	/// The service didn't answer, and what went wrong.
	Unreachable(String),
	/// The service answered that what the address names doesn't exist.
	Missing(String),
	/// The service answered.
	Connected(Box<T>),
}

/// The Notifications page: the four figures over the send list, and the
/// list on one of its tabs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Notifications {
	pub state: State<SendList>,
}

/// The four figures, the tabs, and the showing tab's rows.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SendList {
	pub figures: Figures,
	/// The showing tab.
	pub tab: Tab,
	/// Every tab, in order, with how many it holds.
	pub tabs: Vec<TabLink>,
	/// The showing tab's rows, a page of them.
	pub rows: Vec<SendRow>,
	/// The next page's address, when there is one.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub older: Option<String>,
	/// The first page's address, on any later page.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub newest: Option<String>,
	/// A line under the rows, when the list stopped short of the whole
	/// history.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub note: Option<String>,
}

/// The send list's tabs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Tab {
	/// Campaigns still being written.
	Drafts,
	/// Launched campaigns that nobody has yet.
	Scheduled,
	/// Launched campaigns that went out, or were cancelled.
	Sent,
	/// What the app's server sent itself.
	Server,
}

impl Tab {
	/// The tab's name in its address: `?tab=server`.
	#[must_use]
	pub fn param(self) -> &'static str {
		match self {
			Self::Drafts => "drafts",
			Self::Scheduled => "scheduled",
			Self::Sent => "sent",
			Self::Server => "server",
		}
	}

	/// The tab an address names.
	#[must_use]
	pub fn from_param(param: &str) -> Option<Self> {
		match param {
			"drafts" => Some(Self::Drafts),
			"scheduled" => Some(Self::Scheduled),
			"sent" => Some(Self::Sent),
			"server" => Some(Self::Server),
			_ => None,
		}
	}

	/// The tab's label.
	#[must_use]
	pub fn label(self) -> &'static str {
		match self {
			Self::Drafts => "Drafts",
			Self::Scheduled => "Scheduled",
			Self::Sent => "Sent",
			Self::Server => "From your server",
		}
	}
}

/// One tab: its label, its address, and how many it holds.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TabLink {
	pub tab: Tab,
	pub href: String,
	/// `3`, `10,000+`.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub count: Option<String>,
}

/// One send or campaign in the list.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SendRow {
	/// Where it stands, as a word with its icon: `✓ Sent`.
	pub status: (Tone, String),
	/// The campaign's name, or the send's idempotency key.
	pub name: String,
	/// Whether [`SendRow::name`] is an idempotency key, set in mono.
	pub key: bool,
	/// The message's title.
	pub title: String,
	/// Who it was for.
	pub audience: Audience,
	/// When: `sent 3 h ago`, `goes out in 2 days`, `saved just now`.
	pub when: String,
	/// `12 delivered`, or `—` before anything was.
	pub delivered: String,
	/// `41.7% read`, or `—`.
	pub read: String,
	/// Who sent it: a person, or `your server`.
	pub by: String,
	/// Its results page.
	pub href: String,
}

/// An audience in words: `Topic` and `news.sports` set in mono,
/// `Everyone`, `pro plan in GB`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Audience {
	pub words: String,
	/// A topic's name or a condition's text, set in mono after the words.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub code: Option<String>,
}

/// The four figures over the send list, in the order they show.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Figures {
	/// People the service knows: who **Everyone** reaches.
	pub reach: Figure,
	/// People with a live device, on each platform.
	pub push: Figure,
	/// Sends made in the last seven days.
	pub sent_this_week: Figure,
	/// How many of the inbox rows sent in the last 30 days were read.
	pub read_rate: Figure,
}

/// One figure: a label, its number, and a line that says what it counts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Figure {
	/// `People you can reach`.
	pub label: String,
	/// The number as it reads: `1,204`, `100,000+`, `41.2%`, or `—`.
	/// Empty when [`Figure::parts`] carries the numbers instead.
	pub value: String,
	/// A figure that splits into parts, such as one count per platform.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub parts: Vec<Part>,
	/// What it counts, in one sentence.
	pub detail: String,
}

/// One part of a [`Figure`]: `APNs 1`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Part {
	pub label: String,
	pub value: String,
	/// A word beside it: `not configured`.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub note: Option<String>,
}

/// The results of one send: a launched campaign's, or one the app's
/// server made.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Results {
	/// The page's title: the campaign's name, or the send's key.
	pub title: String,
	pub state: State<Ledger>,
}

/// What one send said, and what became of it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Ledger {
	/// Where it stands: `✓ Sent`.
	pub status: (Tone, String),
	/// `Launched 3 h ago by ada@example.com`.
	pub byline: String,
	/// The send's idempotency key, once there is a send.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub key: Option<String>,
	/// This page's address, to read it again.
	pub refresh: String,
	/// The send list's tab it belongs to.
	pub back: String,
	/// What it says, and to whom.
	pub message: Message,
	/// What became of it, once it was sent.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub sent: Option<Sent>,
	/// Why there is nothing to count yet, before it was sent.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub pending: Option<String>,
	/// What was done to a campaign and by whom, oldest first. Empty for a
	/// send the server made.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub events: Vec<Event>,
}

/// The message as it was written.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Message {
	pub title: String,
	pub body: String,
	pub category: String,
	/// `Notification` or `Silent data message`.
	pub kind: String,
	pub audience: Audience,
	/// When it shows: `At once`, `In 2 days`, `09:00 in each person's
	/// time zone`.
	pub schedule: String,
}

/// What became of a send.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Sent {
	/// How far the fanout got.
	pub fanout: Fanout,
	/// The people it matched, and how far each step got.
	pub people: Vec<Step>,
	/// A line under the people: who opted out, and that the counts are of
	/// the rows still stored.
	pub people_note: String,
	/// Push deliveries, one per platform.
	pub devices: Vec<Platform>,
	/// Reads in each hour after the send was made, from its first hour.
	pub reads: Vec<u64>,
	/// The first hour's label and the last's: `0 h`, `5 h`.
	pub read_hours: (String, String),
}

/// How far a send's fanout got, as a meter.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Fanout {
	/// People the fanout has written a row for or counted skipped.
	pub done: f64,
	/// People it will reach in all: the matched count once complete, an
	/// estimate before.
	pub total: f64,
	/// `3 of 3 people`, `1,500 of about 4,000 people`.
	pub text: String,
	/// What the meter says about it.
	pub detail: String,
}

/// One step of the people ledger.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Step {
	pub name: String,
	pub count: u64,
}

/// One platform's push deliveries.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Platform {
	/// `APNs`.
	pub name: String,
	/// Each state with deliveries, as a word: `✓ 3 accepted`.
	pub states: Vec<(Tone, String)>,
	/// Why the ones that ended without being taken ended.
	pub reasons: Vec<Reason>,
}

/// Why some deliveries ended, in plain words.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reason {
	/// `2`.
	pub count: String,
	/// The code, as the service names it: `unregistered`.
	pub code: String,
	/// What happened.
	pub words: String,
	/// What to do about it.
	pub todo: String,
}

/// One thing done to a campaign.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
	/// `Launched`.
	pub word: String,
	pub by: String,
	pub when: String,
	/// `revision 2`, and what the service said about it.
	pub detail: String,
}

/// The Audiences page.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Audiences {
	pub state: State<Catalogue>,
}

/// What an audience can be built from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Catalogue {
	/// How many people the registry holds: `8`.
	pub people: String,
	/// The topic patterns people may subscribe themselves to.
	pub open_topics: Vec<String>,
	pub topics: Listing<TopicRow>,
	pub attributes: Listing<AttributeRow>,
	pub categories: Listing<CategoryRow>,
}

/// A page of one list, and where the next one is.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Listing<T> {
	pub rows: Vec<T>,
	/// The next page's address.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub more: Option<String>,
	/// The first page's address, on a later page.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub first: Option<String>,
}

/// One topic.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TopicRow {
	pub topic: String,
	/// `3`, `100,000+`.
	pub subscribers: String,
	/// Whether people may subscribe themselves.
	pub open: bool,
}

/// One attribute key.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttributeRow {
	pub key: String,
	/// People holding a value for it.
	pub people: String,
	/// The values most people hold, with how many: `pro 3`.
	pub values: Vec<(String, String)>,
	/// Said after the values when they are of the first few only.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub values_note: Option<String>,
}

/// One category.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CategoryRow {
	pub category: String,
	/// People who opted out of it.
	pub opted_out: String,
	/// `last sent 3 h ago`, or `nothing sent in it`.
	pub last_sent: String,
}

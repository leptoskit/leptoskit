//! The Messaging area: the send list with its four figures, the results of
//! one send, and the audiences a send can be addressed to.
//!
//! Every number is read from the notifications service by the admin's
//! server, as the app. The pages carry words and numbers already
//! formatted, and never the service's token.

use schemars::JsonSchema;
use serde::Deserialize;
use serde::Serialize;

use crate::components::Tone;
use crate::workings::Drawer;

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
	/// Whether the viewer may write: start a draft, duplicate, and archive.
	#[serde(default)]
	pub compose: bool,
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
	/// Its results page, or for a draft, its composer.
	pub href: String,
	/// What it is, for the row's actions.
	pub source: Source,
}

/// What a row is: a campaign, or a send the app's server made.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum Source {
	/// A campaign, at the revision the list read.
	Campaign {
		id: String,
		revision: u32,
		/// Whether it is still a draft, which only can be archived.
		draft: bool,
	},
	/// A send, by its idempotency key.
	Send { key: String },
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
	/// The Workings of what was sent, where the service still holds it.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub drawers: Vec<Drawer>,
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
	/// The campaign's id, when its send can still be cancelled and the
	/// viewer may: it is scheduled, and nobody has seen it yet.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub cancel: Option<String>,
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
	/// Whether the viewer may write: each topic and value then offers a
	/// draft addressed to it.
	#[serde(default)]
	pub compose: bool,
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

/// The composer: one draft, written in place and saved as it changes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Composer {
	/// The page's title: the draft's name.
	pub title: String,
	pub state: State<Draft>,
	/// The draft's Workings, as the page was drawn. The page draws them
	/// again from each save.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub drawers: Vec<Drawer>,
}

/// A draft as the composer holds it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Draft {
	/// The campaign's id.
	pub id: String,
	/// The revision the page was read at. Every save names the one it was
	/// made from.
	pub revision: u32,
	/// Whether the viewer may change it. Someone who may only read sees it
	/// as it is.
	pub editable: bool,
	/// `Saved 3 min ago by ada@example.com`.
	pub saved: String,
	/// What the fields hold.
	pub message: MessageFields,
	/// The service's limits, which the counters count against.
	pub limits: Limits,
	/// The app's name, as the proofs show it.
	pub app: String,
	/// The app's own host, which a link that goes elsewhere is warned about:
	/// `notes.example`.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub app_host: Option<String>,
	/// This page's address, to read the draft again.
	pub edit: String,
	/// The Drafts tab.
	pub back: String,
	/// What each provider would be sent, as the page was made.
	pub proofs: Proofs,
	/// Who it goes to, as the audience card holds it.
	pub audience: AudienceFields,
	/// What the audience pickers offer before anyone types.
	pub offered: Offered,
	/// How many people the draft's audience reaches, as the page was made.
	pub estimate: Estimate,
	/// The most people the service takes as named recipients.
	pub most_people: usize,
	/// When it goes, and the viewer's own devices to test it on.
	pub delivery: Delivery,
	/// Who may send it.
	pub sending: Sending,
	/// The draft as the admin's server saved it: what launching sends.
	pub held: Held,
	/// Who launching it records: the signed-in admin.
	pub by: String,
}

/// A draft's send as the admin's server last saved it, which the Workings
/// and **Copy as Rust** are written from.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Held {
	pub spec: leptoskit_notifications::SendSpec,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub target: Option<leptoskit_notifications::SendTarget>,
}

/// When a draft goes, as the delivery card holds it. The admin's server
/// turns it into the service's schedule.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DeliveryFields {
	pub when: When,
	/// The date and time on the wall, `2026-12-24T09:00`, for
	/// [`When::At`] and [`When::Local`].
	#[serde(default)]
	pub at: String,
	/// The IANA time zone `at` and `expires` are on the wall of, such as
	/// `Europe/London`. For [`When::Local`], also where people the service
	/// knows no time zone for are taken to be.
	#[serde(default)]
	pub zone: String,
	/// When it stops being shown, on the same wall, or empty for never.
	#[serde(default)]
	pub expires: String,
}

/// When a draft goes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum When {
	/// As soon as it is sent.
	#[default]
	Now,
	/// At one moment, the same for everyone.
	At,
	/// At a time on each person's own wall clock.
	Local,
}

/// The delivery card, as the page was drawn.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Delivery {
	pub fields: DeliveryFields,
	/// The IANA time zones to choose from.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub zones: Vec<String>,
	/// Now, on the wall of `fields.zone`: the earliest time a picker offers.
	pub now: String,
	/// What's wrong with the delivery the draft holds: `Tue 1 Dec at 09:00
	/// in Europe/London has passed.`
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub problem: Option<String>,
	/// When it goes, in words: `Now`, `Thu 24 Dec 2026 at 09:00
	/// (Europe/London)`.
	pub words: String,
	/// Whether the zone is one the admin chose, rather than the default.
	#[serde(default)]
	pub zone_chosen: bool,
	/// The viewer's own devices, to test it on.
	pub devices: Devices,
}

/// The devices a test goes to: the signed-in admin's own.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Devices {
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub devices: Vec<Device>,
	/// Why there are none, or none that a test reaches.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub note: Option<String>,
}

/// One of the admin's own devices, without its credential.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Device {
	/// The endpoint's opaque id.
	pub id: String,
	/// `iOS or macOS`.
	pub label: String,
	/// `en-GB · Europe/London · app 2.4.1 · imported by your server`.
	pub detail: String,
	/// Whether a test reaches it: its provider hasn't said it's gone.
	pub live: bool,
}

/// What a test came to on one device.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TestOutcome {
	/// The device, as [`Device::label`] names it.
	pub device: String,
	pub tone: Tone,
	/// `Accepted`.
	pub word: String,
	/// What that means, in a sentence.
	pub words: String,
}

/// Who may send a draft, as the review card says it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sending {
	/// Whether the viewer may send and schedule.
	pub may_send: bool,
	/// Whether they may also send to everyone, or to a large audience.
	pub may_broadcast: bool,
	/// Who may, in words.
	pub words: String,
}

/// The whole count, just before sending: what the review's sheet asks.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Checked {
	/// How many people it reaches now, counted whole.
	pub people: u32,
	/// What will happen: `You're about to notify 3 people now.`
	pub sentence: String,
	/// The button's words: `Send to 3 people`.
	pub button: String,
	/// Whether it is a broadcast, which needs the broadcast role, a fresh
	/// sign-in, and the count typed.
	pub broadcast: bool,
	/// What to type to confirm a broadcast: the count, `48,213`.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub confirm: Option<String>,
}

/// What a launch came to.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Launched {
	/// The campaign's results.
	pub href: String,
	/// `Sent to 3 people.` or `Scheduled for Thu 24 Dec 2026 at 09:00.`
	pub words: String,
	/// Whether this repeats a launch that was already made, and sent
	/// nothing more.
	pub duplicate: bool,
}

/// Who a draft goes to, as the composer holds it: the choice, and what
/// each choice needs. Only the chosen one is saved; the others keep what
/// was typed in them while the page is open.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudienceFields {
	/// The choice, once someone made one.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub kind: Option<AudienceKind>,
	/// The topic, for [`AudienceKind::Topic`].
	#[serde(default)]
	pub topic: String,
	/// The sentence, for [`AudienceKind::Matching`] built from parts.
	#[serde(default)]
	pub sentence: Sentence,
	/// Whether the condition is written by hand instead.
	#[serde(default)]
	pub by_hand: bool,
	/// The condition as written by hand.
	#[serde(default)]
	pub text: String,
	/// The people's ids as pasted, for [`AudienceKind::People`].
	#[serde(default)]
	pub people: String,
}

/// The four audiences, in the words the card offers them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AudienceKind {
	/// Every person the service knows.
	Everyone,
	/// A topic's subscribers.
	Topic,
	/// People a condition matches.
	Matching,
	/// People named by their ids.
	People,
}

/// "People who match…" as a sentence: parts joined by one word, each part
/// a clause or a group of clauses in brackets joined by the other word,
/// then the clauses that rule people out, joined by "or".
///
/// `subscribed to news.sports and whose plan is pro or team, unless …`
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sentence {
	/// The word between the parts. A group's clauses take the other.
	#[serde(default)]
	pub join: Join,
	/// The parts, each one clause or a group of several.
	#[serde(default)]
	pub parts: Vec<Vec<Clause>>,
	/// "unless …": the clauses that rule people out, joined by "or".
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub unless: Vec<Clause>,
}

/// The word that joins a sentence's parts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Join {
	/// `&&`: every part holds.
	#[default]
	And,
	/// `||`: any part holds.
	Or,
}

impl Join {
	/// The other word.
	#[must_use]
	pub fn other(self) -> Self {
		match self {
			Self::And => Self::Or,
			Self::Or => Self::And,
		}
	}

	/// The word: `and`.
	#[must_use]
	pub fn word(self) -> &'static str {
		match self {
			Self::And => "and",
			Self::Or => "or",
		}
	}
}

/// One clause of a sentence.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Clause {
	pub subject: Subject,
	/// The topic, the attribute's key, or the device detail's name. Empty
	/// until picked.
	#[serde(default)]
	pub key: String,
	/// What the attribute or device detail is compared with. A topic has
	/// none.
	#[serde(default)]
	pub op: Op,
	/// The values compared with: one, or several for [`Op::OneOf`], and
	/// none for [`Op::Has`]. Empty until picked.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub values: Vec<String>,
}

impl Clause {
	/// A clause about `subject`, with nothing picked yet.
	#[must_use]
	pub fn new(subject: Subject) -> Self {
		Self {
			subject,
			key: String::new(),
			op: Op::Is,
			values: Vec::new(),
		}
	}
}

/// What a clause asks about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Subject {
	/// "subscribed to `news.sports`": `'news.sports' in topics`.
	Topic,
	/// "whose `plan` is `pro`": `user.plan == 'pro'`.
	Attribute,
	/// "with a device whose `platform` is `apns`": `device.platform ==
	/// 'apns'`.
	Device,
}

/// How an attribute or device detail is compared: every operator the
/// condition grammar has.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Op {
	/// `==`.
	#[default]
	Is,
	/// `!=`.
	IsNot,
	/// `in [...]`.
	OneOf,
	/// `has(...)`.
	Has,
	/// `<`: numbers, or versions for `device.app_version`.
	Less,
	/// `<=`.
	AtMost,
	/// `>`.
	More,
	/// `>=`.
	AtLeast,
}

impl Op {
	/// Every operator, in the order a picker offers them.
	pub const ALL: [Self; 8] = [
		Self::Is,
		Self::IsNot,
		Self::OneOf,
		Self::Has,
		Self::Less,
		Self::AtMost,
		Self::More,
		Self::AtLeast,
	];

	/// The operator in words: `is one of`.
	#[must_use]
	pub fn words(self) -> &'static str {
		match self {
			Self::Is => "is",
			Self::IsNot => "isn't",
			Self::OneOf => "is one of",
			Self::Has => "is set",
			Self::Less => "is less than",
			Self::AtMost => "is at most",
			Self::More => "is more than",
			Self::AtLeast => "is at least",
		}
	}

	/// Whether it compares with one value, several, or none.
	#[must_use]
	pub fn values(self) -> usize {
		match self {
			Self::Has => 0,
			Self::OneOf => usize::MAX,
			_ => 1,
		}
	}
}

/// What the audience pickers offer before anyone types: the first page of
/// topics and of attribute keys, each with how many people it stands for.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Offered {
	pub topics: Vec<Choice>,
	pub keys: Vec<Choice>,
}

/// One option of an audience picker.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Choice {
	/// The topic, key, or value.
	pub label: String,
	/// How many people: `3 subscribers`, `1,204 people`.
	pub detail: String,
	/// Whether a condition can name it. One that can't is shown, and can't
	/// be picked.
	pub targetable: bool,
}

/// Which list an audience picker asks the service for.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum ChoicesOf {
	/// The topics with subscribers.
	Topics,
	/// The values people hold for an attribute key.
	Values { key: String },
}

/// How many people an audience reaches, or why it isn't counted.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum Estimate {
	/// The service counted it.
	Counted(Reach),
	/// It isn't counted, and why: `Pick a topic to count it.`
	Uncounted(String),
}

/// The audience meter: how many people, after opt-outs, and with a device
/// on each platform, as the service counted them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Reach {
	/// `About 48,213 people`, or `At least 5,000 people` when the count
	/// stopped short.
	pub people: String,
	/// How many people it matched, as a number: the fanout's batches are
	/// worked out from it.
	#[serde(default)]
	pub matched: u32,
	/// `46,900 after opt-outs from news`, when the message has a category.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub after_opt_outs: Option<String>,
	/// `41,002 with a device`, when anyone has one.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub devices: Option<String>,
	/// Each platform push reaches, with how many: `iOS and macOS 12,040`.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub platforms: Vec<(String, String)>,
	/// Whether the service walked the whole audience. When not, every
	/// number is "at least".
	pub exact: bool,
	/// What sending to it will need, when it is a broadcast.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub broadcast: Option<String>,
}

/// The service's limits on what a message holds, in bytes unless named
/// otherwise.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Limits {
	pub name: usize,
	pub category: usize,
	pub title: usize,
	pub body: usize,
	pub data: usize,
	pub url: usize,
	pub sound: usize,
	pub collapse_key: usize,
	pub channel: usize,
	/// The longest push lifetime, in seconds.
	pub push_ttl: u32,
}

/// What the composer's fields hold: the parts of a campaign's draft it
/// writes. Everything else in the draft is kept as it is.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MessageFields {
	/// What the people working on it call it. Never sent.
	pub name: String,
	pub category: String,
	pub title: String,
	pub body: String,
	/// An `https` image, or empty.
	pub image: String,
	/// Where a tap goes: an `https` address or a path, or empty.
	pub link: String,
	pub sound: Sound,
	/// The sound's name, when [`Sound::Named`].
	pub sound_name: String,
	pub badge: Badge,
	/// The badge's number as typed, when [`Badge::Number`].
	pub badge_number: String,
	pub priority: Priority,
	/// A silent data message: nothing shown, the app's code gets `data`.
	pub silent: bool,
	/// The send's `data`, a JSON object as typed, or empty.
	pub data: String,
	pub collapse_key: String,
	/// How long a provider may hold the push, in seconds as typed, or empty.
	pub push_ttl: String,
	/// The Android notification channel, or empty.
	pub channel: String,
}

/// The sound a notification plays.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum Sound {
	/// The platform and the person's settings decide.
	#[default]
	Platform,
	/// The platform's default sound.
	Default,
	/// No sound.
	Silent,
	/// A sound of the app's own, by name.
	Named,
}

/// What the notification sets the app's badge to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum Badge {
	/// Leaves it alone.
	#[default]
	Leave,
	/// A number.
	Number,
	/// Each person's unread count, worked out as their push goes.
	Unread,
}

/// How urgently a push wakes the device.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum Priority {
	/// Each platform's own default.
	#[default]
	Platform,
	High,
	Normal,
}

/// The providers a proof is measured against.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum Provider {
	Apns,
	Fcm,
	WebPush,
}

impl Provider {
	/// The provider's name: `APNs`.
	#[must_use]
	pub fn name(self) -> &'static str {
		match self {
			Self::Apns => "APNs",
			Self::Fcm => "FCM",
			Self::WebPush => "Web Push",
		}
	}
}

/// What each provider would be sent, measured by the service.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Proofs {
	/// One meter per provider, in the service's order.
	pub meters: Vec<Meter>,
	/// Why the service couldn't measure it yet: `a title is 1 to 200
	/// bytes`.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub unmeasured: Option<String>,
}

impl Proofs {
	/// The meter of `provider`, once measured.
	#[must_use]
	pub fn meter(&self, provider: Provider) -> Option<&Meter> {
		self.meters.iter().find(|meter| meter.provider == provider)
	}
}

/// One provider's request, measured: its bytes against its limit, and what
/// was trimmed to fit.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Meter {
	pub provider: Provider,
	pub bytes: u32,
	pub limit: u32,
	/// What was dropped to fit, in order, in words.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub trimmed: Vec<String>,
	/// Whether it fits once trimmed. When not, nothing goes to this
	/// provider.
	pub fits: bool,
	/// Why this provider is never sent it, when it isn't.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub skipped: Option<String>,
}

/// What a save came to.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub enum Saved {
	/// Saved, now at this revision.
	Saved {
		revision: u32,
		/// What it saved, for the Workings.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		held: Option<Box<Held>>,
	},
	/// Someone changed the draft since the revision the page holds, so
	/// nothing was saved.
	Conflict {
		/// Who: `grace@example.com`.
		by: String,
		/// `2 min ago`.
		when: String,
		/// What they did, when it was more than a save: `launched`.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		did: Option<String>,
	},
	/// The service refused it, and why: `a campaign's name is 1 to 120
	/// bytes`.
	Refused(String),
}

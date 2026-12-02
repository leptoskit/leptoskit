//! The Messaging area's Notifications page: the four figures over the send
//! list, or why the admin can't show them.
//!
//! Every figure is read from the notifications service by the admin's
//! server, as the app. The page carries the figures as words and numbers
//! already formatted, and never the service's token.

use serde::Deserialize;
use serde::Serialize;

/// The Notifications page.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Notifications {
	pub state: State,
}

/// What the page can show.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum State {
	/// The admin has no notifications service to read.
	NotConfigured,
	/// The service didn't answer, and what went wrong.
	Unreachable(String),
	/// The service answered: the four figures over the send list.
	Connected(Box<Figures>),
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

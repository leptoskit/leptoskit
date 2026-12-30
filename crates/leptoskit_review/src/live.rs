//! What is going on right now: who is connected, what they see, and what is
//! different there. Unlike the [`Room`]'s log, nothing here is kept.

use leptoskit_devtools_protocol::Platform;
use leptoskit_devtools_protocol::SessionId;
use serde::Deserialize;
use serde::Serialize;

use crate::compare::Difference;
use crate::review::Side;
use crate::room::Action;
use crate::room::Entry;
use crate::room::Pin;
use crate::room::Room;

/// Everything a page needs when it opens a review.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Opening {
	/// The review so far.
	pub room: Room,
	/// What is going on right now.
	pub live: Live,
	/// How to reach it from somewhere else.
	pub links: Links,
}

/// Addresses to open, or to scan with a phone.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Links {
	/// The review's own page.
	pub guide: String,
	/// The app without the change, by itself.
	pub before: String,
	/// The app with the change, by itself.
	pub after: String,
	/// The review for the LeptosKit app on a phone, when there is a build for
	/// one.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub phone: Option<String>,
	/// A link that opens [`phone`](Self::phone) in the LeptosKit app, for a
	/// browser on the same phone.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub app: Option<String>,
	/// Whether other devices on the network can open these.
	pub shared: bool,
	/// Where the page loads each version. It depends on the address the page
	/// itself is at, so each page gets its own.
	#[serde(default)]
	pub frames: Frames,
}

/// Where a page loads each version. Each has an origin of its own. A route of
/// the app after one of these, such as `/settings`, opens that screen.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Frames {
	/// The version without the change.
	pub before: String,
	/// The version with the change.
	pub after: String,
}

impl Frames {
	/// Where one version is.
	#[must_use]
	pub fn of(&self, side: Side) -> &str {
		match side {
			Side::Before => &self.before,
			Side::After => &self.after,
		}
	}
}

/// What is going on right now.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Live {
	/// Every running copy of the app that reports what it shows.
	pub devices: Vec<Device>,
	/// What is different on the screen both versions show.
	pub screen: Option<Screen>,
	/// Whether the differences are outlined in the app.
	pub outline: bool,
	/// Whether the other version follows when you open a screen in one.
	pub in_step: bool,
	/// Whether the next tap in the app picks an element instead of using it.
	pub pointing: bool,
	/// The element picked last, until it is used or let go.
	pub picked: Option<Pin>,
}

/// One running copy of the app.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Device {
	/// Its `DevTools` session.
	pub session: SessionId,
	/// The version it runs.
	pub side: Side,
	/// What it runs on.
	pub platform: Platform,
	/// The phone's or simulator's name.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub name: Option<String>,
	/// The screen it is on.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub route: Option<String>,
	/// Whether it opens a screen when asked.
	pub navigates: bool,
}

/// What is different on one screen.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Screen {
	/// The screen, such as `/settings`.
	pub route: Option<String>,
	/// The differences, in reading order.
	pub differences: Vec<Difference>,
}

/// What a page asks of the review besides an [`Action`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "ask", rename_all = "snake_case")]
pub enum Ask {
	/// Do something in the room.
	Act {
		/// What to do.
		action: Action,
	},
	/// Pick the next element tapped in the app, or stop waiting for one.
	Point {
		/// Whether to wait for one.
		on: bool,
	},
	/// Let go of the picked element.
	Unpick,
	/// Outline what is different in the app, or stop.
	Outline {
		/// Whether to outline.
		on: bool,
	},
	/// Keep both versions on the same screen, or let them go their own way.
	InStep {
		/// Whether to keep them together.
		on: bool,
	},
	/// Point at one difference in the app, by its place in the list.
	PointAt {
		/// Its place, or nothing to go back to all of them.
		difference: Option<usize>,
	},
}

/// What the review sends to every page that follows it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "update", rename_all = "snake_case")]
pub enum Update {
	/// Something happened in the room.
	Entry {
		/// What happened.
		entry: Box<Entry>,
	},
	/// What is going on changed.
	Live {
		/// All of it.
		live: Box<Live>,
	},
}

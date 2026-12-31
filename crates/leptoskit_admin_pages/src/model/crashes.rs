//! Crashes: what went wrong for the people who use the app and on its
//! server, and one crash with its newest reports.

use serde::Deserialize;
use serde::Serialize;

use crate::workings::Drawer;

/// What the team decided about a crash.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
	Open,
	Resolved,
	Ignored,
}

impl Status {
	/// Every status, in the order the list's tabs show them.
	pub const ALL: [Self; 3] = [Self::Open, Self::Resolved, Self::Ignored];

	#[must_use]
	pub const fn slug(self) -> &'static str {
		match self {
			Self::Open => "open",
			Self::Resolved => "resolved",
			Self::Ignored => "ignored",
		}
	}

	#[must_use]
	pub const fn title(self) -> &'static str {
		match self {
			Self::Open => "Open",
			Self::Resolved => "Resolved",
			Self::Ignored => "Ignored",
		}
	}
}

/// The crashes with one status.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Crashes {
	pub status: Status,
	/// This page of crashes, the one that happened last first.
	pub rows: Vec<CrashRow>,
	/// The page before this one, and the page after.
	pub previous: Option<String>,
	pub next: Option<String>,
}

/// A crash as a row in the list.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CrashRow {
	/// The function or the line to look at first, or the kind of error when
	/// no report says.
	pub title: String,
	/// `panic · web · last in 1.4.0`.
	pub detail: String,
	/// Whether it came back after it was resolved.
	pub reopened: bool,
	/// `12 visits`.
	pub visits: String,
	/// `3 hours ago`.
	pub last_seen: String,
	/// Its page.
	pub href: String,
}

/// One crash, with its newest reports.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Crash {
	pub id: String,
	pub title: String,
	/// `panic · web · 12 visits · 31 times`.
	pub summary: String,
	pub status: Status,
	/// What is known about it: each fact and its value.
	pub facts: Vec<(String, String)>,
	/// The functions that were running in the newest report, innermost
	/// first.
	pub frames: Vec<Frame>,
	pub reports: Vec<Report>,
	/// The Workings: where it's kept and the operations.
	pub drawer: Drawer,
}

/// One function on the stack.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Frame {
	/// `app::budget::save`, or `function 812` when the build has no names.
	pub name: String,
	/// `src/budget.rs:12`, when the report says.
	pub place: String,
}

/// One report: when it happened, and where the app was running.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Report {
	/// `Oct 3 14:05`.
	pub when: String,
	/// `1.4.0 · web · /budgets/:budget`.
	pub line: String,
	/// How often it happened in that visit, when more than once.
	pub times: Option<String>,
}

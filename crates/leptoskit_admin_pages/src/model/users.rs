//! Users: the main site's accounts, searched, and one account whole, with
//! what support can do to it.

use serde::Deserialize;
use serde::Serialize;

use crate::components::Tone;
use crate::workings::Drawer;

/// What the main site answered, or why the admin has nothing to show.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Reach<T> {
	/// The main site answered.
	Read(T),
	/// The admin doesn't ask the main site for the `operate` scope.
	NotConfigured,
	/// The admin holds no token for the main site that still works:
	/// signing in there again gets one. The address starts that sign-in.
	SignInAgain(String),
	/// The main site says the signed-in admin isn't one of its operators.
	NotOperator,
	/// The main site didn't answer, or answered something else.
	Unreachable(String),
}

/// The Users list, with what it was searched by.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Users {
	/// The search, as it was typed.
	pub search: String,
	/// The accounts it found, newest first.
	pub rows: Reach<Vec<UserRow>>,
	/// Whether the margin note about what support sees shows.
	pub note: bool,
	/// The Workings of the search.
	pub drawer: Drawer,
}

/// An account as a row in the list.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserRow {
	/// Its address, or its id when it has none.
	pub name: String,
	/// `joined 3 Dec 2026`.
	pub since: String,
	/// `Disabled`, `Locked`, in a word each.
	pub flags: Vec<(Tone, String)>,
	/// Its page.
	pub href: String,
}

/// One account at the main site.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct User {
	pub id: String,
	/// Its address, or its id: what the page calls it, and what confirms
	/// deleting it.
	pub name: String,
	pub account: Reach<Box<Account>>,
	/// The Workings of the page and its actions.
	pub drawer: Drawer,
}

impl User {
	/// What confirms deleting it: its name as the page shows it.
	#[must_use]
	pub fn confirmation(&self) -> &str {
		&self.name
	}
}

/// What the main site holds about an account.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Account {
	/// `joined Oct 3, 2026 · 2 addresses · two-step on`.
	pub summary: String,
	/// What stands out, in a word or a line each: disabled and why, locked
	/// until when, an operator.
	pub status: Vec<(Tone, String)>,
	/// Whether it's an operator's, which support can't act on.
	pub operator: bool,
	/// What support may do to it now, in the order the buttons show.
	pub actions: Vec<Action>,
	/// How it signs in: each method and what the page says of it.
	pub methods: Vec<(String, String)>,
	/// Where it's signed in: each device and where and when it was used.
	pub devices: Vec<(String, String)>,
	/// What happened to it, newest first.
	pub activity: Vec<ActivityRow>,
}

/// Something support can do to an account.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Action {
	/// End its sessions and stop it signing in, with a reason.
	Disable,
	/// Let a disabled account sign in again.
	Enable,
	/// Lift the lock wrong second steps put on it.
	Unlock,
	/// Remove its second steps and passkeys, for someone who lost them.
	ResetTwoStep,
	/// Open the main site as its owner, for an hour.
	SignInAs,
	/// Delete it for good.
	Delete,
}

/// One entry of an account's activity.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActivityRow {
	/// `Oct 3 14:05`.
	pub when: String,
	/// `Signed in`.
	pub what: String,
	/// The app, browser and place, when there are any.
	pub detail: String,
	/// Whether an operator did it.
	pub by_support: bool,
}

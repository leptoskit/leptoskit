//! Users: the main site's accounts, searched, and one account whole, with
//! what support can do to it behind the confirm sheet.

use std::fmt::Write as _;

use leptoskit::native::FocusRequest;
use leptoskit::native::Role;
use leptoskit::prelude::*;
use leptoskit_reactive::GetValue as _;
use leptoskit_reactive::StoredValue;

use crate::BASE;
use crate::components;
use crate::components::Kind;
use crate::components::Tone;
use crate::confirm::Ask;
use crate::confirm::Confirm;
use crate::model::users::Account;
use crate::model::users::Action;
use crate::model::users::Reach;
use crate::model::users::User;
use crate::model::users::UserRow;
use crate::model::users::Users;
use crate::style;

/// What the admin needs to read the main site's accounts, for
/// [`Reach::NotConfigured`].
const CONNECT: &str = "# At the main site: let the admin ask for `operate`.
lk auth idp client add \"Notes admin\" --first-party --secret-post \\
  --redirect https://admin.notes.example/auth/callback/main \\
  --post-logout-redirect https://admin.notes.example/_leptoskit/admin/sign-in \\
  --scopes openid,email,profile,roles,operate

# Where the admin runs: ask for it.
lk admin serve --operate …";

/// What the search field holds, and the search it makes.
#[derive(Clone, Copy)]
pub(crate) struct Search {
	text: RwSignal<String>,
}

impl Search {
	/// The field, holding what the list was searched by.
	pub(crate) fn new(users: &Users) -> Self {
		Self {
			text: RwSignal::new(users.search.clone()),
		}
	}

	/// The list's address for what the field holds now.
	fn href(self) -> String {
		let text = self.text.get_untracked().trim().to_owned();

		if text.is_empty() {
			format!("{BASE}/users")
		} else {
			format!("{BASE}/users?q={}", encode(&text))
		}
	}

	fn run(self) {
		crate::go(&self.href());
	}
}

/// `value` as one part of a query string.
fn encode(value: &str) -> String {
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

/// Why the page has nothing to show, when the main site didn't answer.
fn unread<T>(reach: &Reach<T>) -> Option<Element> {
	match reach {
		Reach::Read(_) => None,
		Reach::NotConfigured => Some(
			components::empty_state(
				"Let the admin act on accounts",
				"Your main site's operators can look people up and help them: disable an \
				 account, let it in again, unlock it, reset its two-step verification, delete \
				 it, or sign in as its owner to see what they see. The admin does it with your \
				 own access token from the main site, which needs the `operate` scope. Register \
				 the admin with it, and turn it on where the admin runs:",
				Some((CONNECT, "shell")),
				"Then sign in to the admin again. Only your own first-party apps may ask for \
				 `operate`, and only people your Roles hook gives an operator role, `admin` by \
				 default, can use it. MainSite::operate does the same from Rust.",
			)
			.test_id("users-not-configured"),
		),
		Reach::SignInAgain(href) => Some(
			components::card("Sign in again to see accounts")
				.test_id("users-sign-in-again")
				.child(
					Text(
						"The admin reaches your main site's accounts with your own access token \
						 from it, and holds none that still works. Signing in there again gets a \
						 new one.",
					)
					.class(style::BODY),
				)
				.child(components::link_button(
					Kind::Primary,
					"Sign in again",
					href.clone(),
				))
				.build(),
		),
		Reach::NotOperator => Some(
			components::card("Your account isn't an operator")
				.test_id("users-not-operator")
				.child(components::status_word(Tone::Warn, "Not an operator"))
				.child(
					Text(
						"The main site lets operators act on accounts: people its Roles hook \
						 gives one of `[auth] operator_roles`, `admin` by default. Yours has none \
						 of them, so it showed the admin nothing.",
					)
					.class(style::BODY),
				)
				.build(),
		),
		Reach::Unreachable(failure) => Some(
			components::card("The main site didn't answer")
				.test_id("users-unreachable")
				.child(components::status_word(Tone::Bad, "Not connected"))
				.child(Text(failure.clone()).class(style::BODY))
				.child(
					Text(
						"Nothing on this page is guessed, so it shows nothing until the main \
						 site answers. Reload once it's back.",
					)
					.class(style::MUTED),
				)
				.build(),
		),
	}
}

fn flags(flags: &[(Tone, String)]) -> Element {
	View()
		.class("flex-row flex-wrap items-center gap-2")
		.children(
			flags
				.iter()
				.map(|(tone, word)| components::status_word(*tone, word.clone())),
		)
}

fn row(user: &UserRow) -> Element {
	Pressable(user.name.clone())
		.href(user.href.clone())
		.class("cursor-pointer rounded-lg hover:bg-[var(--admin-sunken)]")
		.test_id("user-row")
		.child(
			View()
				.class(
					"flex-row items-center gap-3 border-b border-[var(--admin-line)] px-3 py-2.5",
				)
				.child(components::avatar(&user.name, "h-8 w-8 text-xs leading-8"))
				.child(
					Text(user.name.clone()).class(
						"min-w-0 flex-1 truncate text-sm font-semibold text-[var(--admin-ink)]",
					),
				)
				.child(flags(&user.flags))
				.child(
					Text(user.since.clone())
						.class("w-36 text-end text-xs text-[var(--admin-ink-3)] max-md:hidden"),
				),
		)
}

/// The Users list, with its search.
pub(crate) fn list(users: &Users, search: Option<Search>) -> Element {
	let header = components::header(
		"Users",
		"the accounts at your main site, as its operators see them",
		Vec::new(),
	);

	if let Some(why) = unread(&users.rows) {
		return View()
			.class("flex-col gap-5")
			.test_id("users")
			.child(header)
			.child(why);
	}

	let Reach::Read(rows) = &users.rows else {
		return header;
	};
	let mut list = View()
		.class("flex-col")
		.role(Role::List)
		.test_id("user-rows")
		.children(rows.iter().map(row));

	if rows.is_empty() {
		list = list.child(
			Text(if users.search.is_empty() {
				"Nobody has an account yet."
			} else {
				"Nobody matches."
			})
			.class(style::MUTED)
			.class("px-3 py-2"),
		);
	}

	let mut input = TextInput()
		.value(search.map_or_else(|| users.search.clone(), |search| search.text.get()))
		.placeholder("an address, part of one, or an account id".to_owned())
		.aria_label("Search accounts".to_owned())
		.class(
			"min-w-0 flex-1 rounded-lg border border-[var(--admin-line-strong)] \
			 bg-[var(--admin-surface)] px-3 py-2 text-sm text-[var(--admin-ink)]",
		)
		.test_id("users-search");
	let mut find = Button("Search")
		.class(Kind::Secondary.class_name())
		.test_id("users-find");

	if let Some(search) = search {
		input = input
			.on_change(move |text| search.text.set(text.to_owned()))
			.on(NativeEventSlot::Submit, move |_| {
				search.run();
				EventOutcome::Handled
			});
		find = find.on_press(move || search.run());
	}

	let mut card = components::card("Accounts")
		.aside(if users.search.is_empty() {
			"newest 50"
		} else {
			"best 50 matches"
		})
		.workings("users", "GET /auth/operator/accounts")
		.child(
			View()
				.class("flex-row items-center gap-3")
				.child(input)
				.child(find),
		);

	if users.note {
		card = card.child(components::margin_note(
			"users-support",
			"This is what your main site's operators see. Whatever you do here is done with \
			 your own account there, needs a sign-in from the last five minutes, and goes in \
			 the account's activity as done by support.",
		));
	}

	View()
		.class("flex-col gap-5")
		.test_id("users")
		.child(header)
		.child(card.child(list).build())
}

/// What an account's page can do: everything an operator can.
#[derive(Clone, Copy)]
pub(crate) struct Actions {
	id: StoredValue<String>,
	name: StoredValue<String>,
	disable: FocusRequest,
	enable: FocusRequest,
	unlock: FocusRequest,
	reset: FocusRequest,
	delete: FocusRequest,
	impersonate: FocusRequest,
	confirm: Confirm,
	notice: RwSignal<String>,
}

impl Actions {
	pub(crate) fn new(user: &User, confirm: Confirm, notice: RwSignal<String>) -> Self {
		Self {
			id: StoredValue::new(user.id.clone()),
			name: StoredValue::new(user.confirmation().to_owned()),
			disable: FocusRequest::new(),
			enable: FocusRequest::new(),
			unlock: FocusRequest::new(),
			reset: FocusRequest::new(),
			delete: FocusRequest::new(),
			impersonate: FocusRequest::new(),
			confirm,
			notice,
		}
	}

	/// Asks why and for how long, then disables it.
	fn disable(self) {
		let ask = Ask::new(
			"Disable",
			"Ends every session it has, and it can't sign in until the period ends or you \
			 enable it. Its owner isn't told why; other operators see the reason.",
		)
		.named("Why, for other operators", "")
		.choices(vec![
			(String::new(), "Until you enable it".to_owned()),
			("1".to_owned(), "For a day".to_owned()),
			("7".to_owned(), "For a week".to_owned()),
			("30".to_owned(), "For 30 days".to_owned()),
		])
		.for_every_choice();
		self.confirm.ask(ask, Some(self.disable), move |answer| {
			let days = answer
				.choice
				.as_deref()
				.and_then(|days| days.parse::<u32>().ok());
			self.send(
				"disable",
				&serde_json::json!({ "reason": answer.text, "days": days }),
			);
		});
	}

	fn enable(self) {
		let ask = Ask::new(
			"Enable",
			"Lets it sign in again. Its old sessions stay ended.",
		);
		self.confirm.ask(ask, Some(self.enable), move |_| {
			self.send("enable", &serde_json::json!({}));
		});
	}

	fn unlock(self) {
		let ask = Ask::new(
			"Unlock",
			"Lifts the lock too many wrong second steps put on it, now rather than when it \
			 runs out.",
		);
		self.confirm.ask(ask, Some(self.unlock), move |_| {
			self.send("unlock", &serde_json::json!({}));
		});
	}

	fn reset(self) {
		let ask = Ask::new(
			"Reset two-step",
			"Removes its authenticator app, recovery codes and passkeys, and ends every \
			 session, for someone who lost them. Be sure it's them asking: whoever signs in \
			 next with the address gets in with no second step.",
		)
		.danger();
		self.confirm.ask(ask, Some(self.reset), move |_| {
			self.send("reset-two-step", &serde_json::json!({}));
		});
	}

	/// Asks for its name, then deletes it and goes back to the list.
	fn delete(self) {
		let name = self.name.get_value();
		let ask = Ask::new(
			"Delete",
			format!(
				"Deletes the account and everything your app keeps with it, for good. Type \
				 `{name}` to confirm."
			),
		)
		.typed("Type its name to confirm", name)
		.danger();
		self.confirm.ask(ask, Some(self.delete), move |answer| {
			self.send("delete", &serde_json::json!({ "confirm": answer.text }));
		});
	}

	fn impersonate(self) {
		let ask = Ask::new(
			"Sign in as them",
			"Opens your main site signed in as them, in this browser, for an hour. It can't \
			 change their sign-in methods or delete the account, and everything it does goes \
			 in their activity as done by support. Signing out ends it.",
		);
		self.confirm.ask(ask, Some(self.impersonate), move |_| {
			self.send("impersonate", &serde_json::json!({}));
		});
	}

	/// Sends `action` and goes where the answer says, or says why not.
	fn send(self, action: &str, body: &serde_json::Value) {
		let path = format!("{BASE}/api/users/{}/{action}", self.id.get_value());
		let body = body.to_string();

		crate::spawn(async move {
			let answer = crate::post_json(&path, &body).await;

			if let Some((ok, data)) = &answer {
				if let Some(href) = data["href"].as_str().filter(|_| *ok) {
					crate::go(href);
					return;
				}

				if data["error"] == "fresh_sign_in"
					&& let Some(sign_in) = data["sign_in"].as_str()
				{
					self.notice
						.set("Sign in again at the main site, then try again.".to_owned());
					crate::go(sign_in);
					return;
				}
			}

			self.notice.set(
				answer
					.and_then(|(_, data)| data["message"].as_str().map(str::to_owned))
					.unwrap_or_else(|| {
						"The admin couldn't reach the main site. Nothing changed.".to_owned()
					}),
			);
		});
	}
}

fn rows(test_id: &str, rows: &[(String, String)], empty: &str) -> Element {
	let mut list = View().class("flex-col").test_id(test_id.to_owned());

	for (label, detail) in rows {
		list = list.child(
			View()
				.class("flex-col gap-0.5 border-b border-[var(--admin-line)] py-2")
				.child(Text(label.clone()).class("text-sm font-semibold text-[var(--admin-ink)]"))
				.child(Text(detail.clone()).class("text-xs text-[var(--admin-ink-3)]")),
		);
	}

	if rows.is_empty() {
		list = list.child(Text(empty.to_owned()).class(style::MUTED));
	}

	list
}

fn activity(account: &Account) -> Element {
	let mut timeline = View().class("flex-col").test_id("user-activity");

	for entry in &account.activity {
		let mut what = View()
			.class("flex-row items-center gap-1.5")
			.child(Text(entry.what.clone()).class("text-sm font-semibold text-[var(--admin-ink)]"));

		if entry.by_support {
			what = what.child(Text("by support").class(style::CHIP));
		}

		timeline = timeline.child(
			View()
				.class("flex-row items-start gap-3 border-b border-[var(--admin-line)] py-2")
				.test_id("activity-entry")
				.child(
					Text(entry.when.clone())
						.class("w-32 shrink-0 text-xs tabular-nums text-[var(--admin-ink-3)]"),
				)
				.child(View().class("min-w-0 flex-1 flex-col").child(what).child(
					Text(entry.detail.clone()).class("truncate text-xs text-[var(--admin-ink-2)]"),
				)),
		);
	}

	if account.activity.is_empty() {
		timeline = timeline.child(Text("Nothing yet.").class(style::MUTED));
	}

	timeline
}

/// One of an account's buttons: its words, look and test id, what it says
/// it does, what pressing it runs, and the control that gets focus back.
struct Offer {
	label: &'static str,
	kind: Kind,
	test_id: &'static str,
	description: &'static str,
	press: fn(Actions),
	focus: fn(&Actions) -> FocusRequest,
}

/// The button for `action`.
fn offer(action: Action) -> Offer {
	match action {
		Action::Enable => Offer {
			label: "Enable",
			kind: Kind::Secondary,
			test_id: "user-enable",
			description: "Lets it sign in again.",
			press: Actions::enable,
			focus: |actions| actions.enable,
		},
		Action::Disable => Offer {
			label: "Disable",
			kind: Kind::Secondary,
			test_id: "user-disable",
			description: "Ends its sessions and stops it signing in, with a reason.",
			press: Actions::disable,
			focus: |actions| actions.disable,
		},
		Action::Unlock => Offer {
			label: "Unlock",
			kind: Kind::Secondary,
			test_id: "user-unlock",
			description: "Lifts the lock wrong second steps put on it.",
			press: Actions::unlock,
			focus: |actions| actions.unlock,
		},
		Action::ResetTwoStep => Offer {
			label: "Reset two-step",
			kind: Kind::Secondary,
			test_id: "user-reset-two-step",
			description: "Removes its second steps and passkeys, for someone who lost them.",
			press: Actions::reset,
			focus: |actions| actions.reset,
		},
		Action::SignInAs => Offer {
			label: "Sign in as them",
			kind: Kind::Secondary,
			test_id: "user-impersonate",
			description: "Opens the main site as them for an hour, to see what they see.",
			press: Actions::impersonate,
			focus: |actions| actions.impersonate,
		},
		Action::Delete => Offer {
			label: "Delete",
			kind: Kind::Danger,
			test_id: "user-delete",
			description: "Deletes the account for good, once you type its name.",
			press: Actions::delete,
			focus: |actions| actions.delete,
		},
	}
}

/// The buttons for what support may do to `account` now.
fn buttons(account: &Account, actions: Option<Actions>) -> Vec<Element> {
	account
		.actions
		.iter()
		.map(|action| {
			let offer = offer(*action);
			let mut button = Button(offer.label)
				.class(offer.kind.class_name())
				.aria_description(offer.description)
				.test_id(offer.test_id);

			if let Some(actions) = actions {
				let press = offer.press;
				button = button
					.focus_on((offer.focus)(&actions))
					.on_press(move || press(actions));
			}

			button
		})
		.collect()
}

/// One account.
pub(crate) fn user(user: &User, actions: Option<Actions>) -> Element {
	let back = components::link("← Users", format!("{BASE}/users"));
	let Reach::Read(account) = &user.account else {
		let mut page = View()
			.class("flex-col gap-5")
			.test_id("user")
			.child(back)
			.child(Heading(1, user.name.clone()).class(style::PAGE_TITLE));

		if let Some(why) = unread(&user.account) {
			page = page.child(why);
		}

		return page;
	};
	let mut identity = View()
		.class("min-w-[14rem] flex-1 flex-col gap-1")
		.child(
			Heading(1, user.name.clone())
				.class(style::PAGE_TITLE)
				.class("truncate"),
		)
		.child(Text(account.summary.clone()).class(style::SECONDARY));

	if !account.status.is_empty() {
		identity = identity.child(flags(&account.status).test_id("user-status"));
	}

	let profile = View()
		.class("flex-row flex-wrap items-center gap-4")
		.child(components::avatar(
			&user.name,
			"h-14 w-14 text-lg leading-[56px]",
		))
		.child(identity)
		.child(
			View()
				.class("flex-row flex-wrap gap-2")
				.test_id("user-actions")
				.children(buttons(account, actions)),
		);
	let mut side = View().class("flex-col gap-4");
	let mut devices = components::card("Devices");

	// Nothing to say "now" of when it's signed in nowhere.
	if !account.devices.is_empty() {
		devices = devices.aside("signed in now");
	}

	if account.operator {
		side = side.child(
			components::card("An operator")
				.child(
					Text(
						"Operators can't act on each other's accounts here: they manage their \
						 own on the main site.",
					)
					.class(style::SECONDARY),
				)
				.build(),
		);
	}

	View()
		.class("flex-col gap-5")
		.test_id("user")
		.child(back)
		.child(profile)
		.child(
			View()
				.class("grid grid-cols-3 gap-4 max-lg:grid-cols-1")
				.test_id("grid-main")
				.child(
					View()
						.class("col-span-2 flex-col gap-4 max-lg:col-span-1")
						.child(
							components::card("Activity")
								.aside("newest first")
								.workings("user", "GET /auth/operator/accounts/{id}")
								.child(activity(account))
								.build(),
						),
				)
				.child(
					side.child(
						components::card("Signs in with")
							.child(rows("user-methods", &account.methods, "Nothing yet."))
							.build(),
					)
					.child(
						devices
							.child(rows("user-devices", &account.devices, "Signed in nowhere."))
							.build(),
					),
				),
		)
}

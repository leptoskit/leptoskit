//! Users and organizations: the main site's, through the
//! `leptoskit_auth_ui` operator screens, which LeptosKit Cloud's console
//! shows too. They read and change the main site's accounts in the browser,
//! through the admin's own routes ([`routes`]), which pass each call on with
//! the signed-in admin's own access token from the main site.

use leptoskit::auth::Account;
use leptoskit::auth::Organization;
use leptoskit::auth_ui::Appearance;
use leptoskit::auth_ui::Element as Part;
use leptoskit::auth_ui::Role;
use leptoskit::auth_ui::Variables;
use leptoskit::auth_ui::operator;
use leptoskit::db::Id;
use leptoskit::prelude::*;

use crate::BASE;
use crate::components;
use crate::components::Kind;
use crate::model::users::Reach;
use crate::model::users::Screen;
use crate::model::users::Users;
use crate::model::users::routes;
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

/// Why the page has nothing to show, when the admin can't reach the main
/// site's accounts.
fn unreached(reach: &Reach) -> Option<Element> {
	match reach {
		Reach::Ready => None,
		Reach::NotConfigured => Some(
			components::empty_state(
				"Let the admin act on accounts",
				"Your main site's operators can look people up and help them: disable an \
				 account, let it in again, unlock it, reset its two-step verification, sign it \
				 out everywhere, delete it, or sign in as its owner to see what they see, and \
				 look after its organizations. The admin does it with your own access token \
				 from the main site, which needs the `operate` scope. Register the admin with \
				 it, and turn it on where the admin runs:",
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
		Reach::NoOrganizations => Some(
			components::card("No organizations at the main site")
				.test_id("users-no-organizations")
				.child(
					Text(
						"Your main site doesn't have organizations, so there are none to look \
						 after. Turn them on in its `[auth]` settings, and its people can make \
						 them, invite others, and sign in with their company's single sign-on.",
					)
					.class(style::BODY),
				)
				.build(),
		),
	}
}

/// Gets the operator screens ready: in the admin's colours, light and
/// dark, and signing in again at the main site, back to the page the
/// person is on, when a change needs a recent sign-in.
pub(crate) fn provide() {
	leptoskit::auth_ui::provide(appearance());
	leptoskit::auth_ui::provide_sign_in_again(|| {
		if let Some(here) = crate::here() {
			crate::go(&format!("{BASE}/sign-in/fresh?return_to={}", encode(&here)));
		}
	});
}

/// The operator screens in the admin's colours (`style::TOKENS`).
fn appearance() -> Appearance {
	let roles = [
		(Role::Background, "paper"),
		(Role::Foreground, "ink"),
		(Role::Card, "surface"),
		(Role::CardForeground, "ink"),
		(Role::Muted, "sunken"),
		(Role::MutedForeground, "ink-2"),
		(Role::Primary, "button"),
		(Role::PrimaryForeground, "button-text"),
		(Role::Secondary, "sunken"),
		(Role::SecondaryForeground, "ink"),
		(Role::Destructive, "bad"),
		(Role::DestructiveForeground, "on-bad"),
		(Role::Success, "good"),
		(Role::Border, "line-strong"),
		(Role::Input, "control-line"),
	];

	let appearance = Appearance::default().variables(roles.into_iter().fold(
		Variables::default(),
		|variables, (role, token)| {
			let (light, dark) = style::values(token);
			variables.color(role, light, dark)
		},
	));

	// The panels' own type sizes stepped up to the drawn face's, their code
	// in the mono face, and the admin's pens (`style::BUTTON_PRIMARY` and
	// the rest).
	Part::ALL.iter().fold(appearance, |appearance, &part| {
		let look = part.look();
		let mut classes = Vec::new();

		for own in look.split_whitespace() {
			match own {
				"text-sm" => classes.push("text-[15px]"),
				"text-xs" => classes.push("text-[13px]"),
				"font-mono" => classes.push("font-[var(--admin-font-mono)]"),
				_ => {}
			}
		}

		match part {
			Part::PrimaryButton | Part::ChoiceSelected => {
				classes.push("border-2 border-[var(--admin-ink)]");
			}
			Part::SecondaryButton | Part::ProviderButton => {
				classes.push("border-[1.5px] border-[var(--admin-action-line)]");
			}
			Part::Input | Part::CodeInput => classes.push("border-[1.5px]"),
			Part::Choice => {
				classes.push("border-[1.5px] border-[var(--admin-control-line)]");
			}
			_ => {}
		}

		if classes.is_empty() {
			appearance
		} else {
			appearance.element(part, classes.join(" "))
		}
	})
}

/// `value` as one part of a query string.
fn encode(value: &str) -> String {
	use std::fmt::Write as _;

	let mut encoded = String::with_capacity(value.len());

	for byte in value.bytes() {
		if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~' | b'/') {
			encoded.push(char::from(byte));
		} else {
			let _ = write!(encoded, "%{byte:02X}");
		}
	}

	encoded
}

/// The area's page: its title, then the screen, or why there's none.
pub(crate) fn page(users: &Users) -> Element {
	let header = match users.screen {
		Screen::Users | Screen::User(_) => components::header(
			"Users",
			"the accounts at your main site, as its operators see them",
			Vec::new(),
		),
		Screen::Organizations | Screen::Organization(_) => components::header(
			"Organizations",
			"the organizations at your main site, as its operators see them",
			Vec::new(),
		),
	};

	let mut page = View()
		.class("flex-col gap-5")
		.test_id("users")
		.child(header);

	if let Some(why) = unreached(&users.reach) {
		return page.child(why);
	}

	if users.note {
		page = page.child(components::margin_note(
			"users-support",
			"This is what your main site's operators see. Whatever you do here is done with \
			 your own account there, needs a sign-in from the last five minutes, and goes in \
			 the account's activity as done by support.",
		));
	}

	page.child(screen(&users.screen))
}

/// The operator screen for `screen`.
fn screen(screen: &Screen) -> Element {
	match screen {
		Screen::Users => operator::Users::new()
			.routes(routes())
			.on_open(|account| crate::go(&user_href(account)))
			.into_view(),
		Screen::User(id) => {
			let Ok(account) = id.parse::<Id<Account>>() else {
				return Text(format!("There's no account {id}.")).class(style::MUTED);
			};

			operator::User::new(account)
				.routes(routes())
				.on_deleted(|| crate::go(&format!("{BASE}/users")))
				.on_organization(|organization| crate::go(&organization_href(organization)))
				.into_view()
		}
		Screen::Organizations => operator::Organizations::new()
			.routes(routes())
			.on_open(|organization| crate::go(&organization_href(organization)))
			.into_view(),
		Screen::Organization(id) => {
			let Ok(organization) = id.parse::<Id<Organization>>() else {
				return Text(format!("There's no organization {id}.")).class(style::MUTED);
			};

			operator::Organization::new(organization)
				.routes(routes())
				.on_deleted(|| crate::go(&format!("{BASE}/organizations")))
				.on_account(|account| crate::go(&user_href(account)))
				.into_view()
		}
	}
}

fn user_href(account: Id<Account>) -> String {
	format!("{BASE}/users/{account}")
}

fn organization_href(organization: Id<Organization>) -> String {
	format!("{BASE}/organizations/{organization}")
}

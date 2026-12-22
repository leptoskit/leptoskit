//! `/account`: everything about the person's account
//! (`docs/agents/cloud-design.md` §14.5), on leptoskit's drop-in `Account`
//! drawn in the console's look. Profile has their username, email
//! addresses, connected accounts and wallets; Security has their passkeys,
//! authenticator app and backup codes, where they're signed in, what
//! happened lately, and deleting the account, which the control plane
//! refuses until their organisations can go or be handed over. Then Sign
//! out. The top bar's switch sets how the console looks.

use leptoskit::auth_ui::Account;
use leptoskit::auth_ui::Appearance;
use leptoskit::auth_ui::Element as Part;
use leptoskit::auth_ui::Layout;
use leptoskit::auth_ui::use_appearance;
use leptoskit::prelude::*;
use leptoskit::query::MutateCallbacks;

use super::username::Username;
use crate::components::Kind;
use crate::components::focus_ring;
use crate::components::plain_button;
use crate::console::Console;
use crate::console::Load;
use crate::routes::Navigation;
use crate::style;

/// A date as the console writes it: `18 Nov 2026`, in UTC, so the server's
/// page and the browser's agree.
#[must_use]
pub fn date(at: &leptoskit::db::Timestamp) -> String {
	at.format("%-d %b %Y").to_string()
}

/// How the drop-in screens look in the console. Their colours are the
/// console's tokens already (`style::AUTH_ROLES`); on top of that, the
/// panel sits at the left edge like every page, the drawn face is set at
/// 15px (14px for fine print, never smaller), identifiers and codes take
/// the mono face, and every control is a 44px target.
#[must_use]
pub fn appearance() -> Appearance {
	Part::ALL.iter().fold(
		Appearance::default()
			.layout(Layout::default().app_name("LeptosKit Cloud"))
			.element(Part::Root, "items-start")
			.element(Part::Page, "p-4 md:p-8")
			// A redirect URI or directory URL can outgrow the whole panel.
			// Keep the value intact for copying and scroll just that line.
			.element(Part::Secret, "max-w-full overflow-x-scroll")
			.element(Part::LinkButton, "shrink-0")
			.element(Part::LinkButton, style::BUTTON_QUIET),
		|appearance, &part| {
			let look = part.look();
			let has = |class: &str| look.split_whitespace().any(|own| own == class);
			let mut classes = Vec::new();

			if has("text-sm") {
				classes.push("text-[15px]");
			}

			if has("text-xs") {
				classes.push("text-[14px]");
			}

			if has("font-mono") {
				classes.push("font-[var(--cloud-font-mono)]");
			}

			if matches!(
				part,
				Part::PrimaryButton
					| Part::SecondaryButton
					| Part::ProviderButton
					| Part::DangerButton
					| Part::Input | Part::CodeInput
					| Part::NavigationItem
					| Part::NavigationItemActive
					| Part::MenuItem
					| Part::MenuItemDanger
			) {
				classes.push("min-h-11");
			}

			// The console's three pens (`style::BUTTON_PRIMARY` and the rest).
			match part {
				Part::PrimaryButton | Part::ChoiceSelected => {
					classes.push("border-2 border-[var(--cloud-ink)]");
				}
				Part::SecondaryButton | Part::ProviderButton => {
					classes.push("border-[1.5px] border-[var(--cloud-action-line)]");
				}
				Part::Input | Part::CodeInput => classes.push("border-[1.5px]"),
				Part::Choice => {
					classes.push("border-[1.5px] border-[var(--cloud-control-line)]");
				}
				_ => {}
			}

			if classes.is_empty() {
				appearance
			} else {
				appearance.element(part, classes.join(" "))
			}
		},
	)
}

/// `/account`.
pub fn page(navigation: &Navigation) -> Element {
	view(&Console::get(), navigation)
}

/// The page: the account panel, then Sign out.
pub fn view(console: &Console, navigation: &Navigation) -> Element {
	let console = *console;
	let account = console.account;
	let typing = console.typing;
	let sign_out = {
		let navigation = navigation.clone();
		move || {
			let navigation = navigation.clone();
			account.sign_out.mutate_with(
				(),
				MutateCallbacks::new().on_success(move |_| leave(&navigation)),
			);
		}
	};
	let problem = account
		.sign_out
		.error()
		.map(|error| crate::components::problem(error.message));

	View()
		.class("flex-col gap-6 w-full")
		.test_id("account")
		// While focus is in the panel, its keys are its own: "/" or "W"
		// typed into one of its fields stays there rather than opening the
		// filter or turning the cards over.
		.on(NativeEventSlot::Focus, move |_| {
			typing.set(true);
			EventOutcome::Unhandled
		})
		.on(NativeEventSlot::Blur, move |_| {
			typing.set(false);
			EventOutcome::Unhandled
		})
		.child(
			Account::new()
				.profile_details(move || username(&console))
				// A fresh sign-in page, as after signing out, so nothing the
				// account loaded stays in memory.
				.on_deleted({
					let navigation = navigation.clone();
					move || leave(&navigation)
				})
				.into_view(),
		)
		.children(problem)
		.child(focus_ring(
			console.focus,
			"account-sign-out",
			plain_button(
				Kind::Danger,
				"Sign out",
				account.sign_out.is_pending().then_some("Signing out…"),
				sign_out,
			),
		))
}

/// The username, as the first part of Profile: the slug of the person's own
/// organisation, which their console address and `--org` use, with Edit for
/// its owner. Nothing for someone with no organisation of their own.
fn username(console: &Console) -> Element {
	let appearance = use_appearance();
	let body = match console.me() {
		Load::Loading => super::loading("Loading your username", &["h-11 w-full"]),
		Load::Failed(error) => {
			let whoami = console.whoami;
			super::load_failed("your username", &error, move || {
				drop(whoami.refetch());
			})
		}
		Load::Ready(_) => match Username::read(console) {
			Some(username) => super::username::view(console, &username),
			None => return View(),
		},
	};

	View()
		.class(appearance.class(Part::Section))
		.child(
			View()
				.class(appearance.class(Part::SectionHeader))
				.child(Heading(3, "Username").class(appearance.class(Part::SectionTitle)))
				.child(
					Text("Your console's address, and the organisation commands take.")
						.class(appearance.class(Part::SectionDescription)),
				),
		)
		.child(
			View()
				.class(appearance.class(Part::SectionBody))
				.child(body),
		)
}

/// After signing out: a fresh page in the browser, so nothing one account
/// loaded is still in memory for the next, or the sign-in sheet elsewhere.
pub(crate) fn leave(navigation: &Navigation) {
	#[cfg(all(target_arch = "wasm32", feature = "hydrate"))]
	{
		let _ = navigation;

		if let Some(window) = web_sys::window() {
			let _ = window.location().assign("/sign-in");
		}
	}

	#[cfg(not(all(target_arch = "wasm32", feature = "hydrate")))]
	if let Some(route) = crate::console::route_of("/sign-in") {
		navigation.navigate(route);
	}
}

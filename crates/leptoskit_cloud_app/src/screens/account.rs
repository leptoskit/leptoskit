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
use leptoskit::native::Role;
use leptoskit::prelude::*;
use leptoskit::query::MutateCallbacks;

use super::username::Username;
use crate::components::Kind;
use crate::components::focus_ring;
use crate::components::link;
use crate::components::plain_button;
use crate::console::Console;
use crate::console::Load;
use crate::routes::Navigation;

/// A date as the console writes it: `18 November 2026`, the day held to its
/// month, in UTC, so the server's page and the browser's agree.
#[must_use]
pub fn date(at: &leptoskit::db::Timestamp) -> String {
	// The month in words, as a sentence's "until 1 January" has it, the day
	// and the year held to it so a date never parts on a narrow screen
	// (`data::next_month`).
	at.format("%-d\u{a0}%B\u{a0}%Y").to_string()
}

/// How the drop-in screens look in the console. Their colours are the
/// console's tokens already (`style::AUTH_ROLES`); on top of that, the
/// panel sits at the left edge like every page, the drawn face is set at
/// 15px (13px for fine print, never smaller), identifiers and codes take
/// the mono face, and every control is a 44px target.
#[must_use]
pub fn appearance() -> Appearance {
	Part::ALL.iter().fold(
		Appearance::default()
			.layout(Layout::default().app_name("LeptosKit Cloud"))
			.element(Part::Root, "items-start"),
		|appearance, &part| {
			let look = part.look();
			let has = |class: &str| look.split_whitespace().any(|own| own == class);
			let mut classes = Vec::new();
			// The console's own size for a part wins over the stepped-up
			// default.
			let sized = own_look(part).is_some_and(sets_size);

			if has("text-sm") && !sized {
				classes.push("text-[15px]");
			}

			if has("text-xs") && !sized {
				classes.push("text-[13px]");
			}

			if has("font-mono") {
				classes.push("font-[var(--cloud-font-mono)]");
			}

			// The drawn faces have one weight, as everything in the console
			// does: a system face standing in for them (asked for more
			// contrast, or while they load) mustn't turn bold here alone.
			if has("font-medium") || has("font-semibold") || has("font-bold") {
				classes.push("font-normal");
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

			classes.extend(own_look(part));

			if classes.is_empty() {
				appearance
			} else {
				appearance.element(part, classes.join(" "))
			}
		},
	)
}

/// Whether `look` sets a text size, at any width.
fn sets_size(look: &str) -> bool {
	look.split_whitespace().any(|class| {
		let class = class.rsplit(':').next().unwrap_or(class);
		class.strip_prefix("text-").is_some_and(|size| {
			matches!(size, "xs" | "sm" | "base" | "lg" | "xl" | "2xl" | "3xl")
				|| size
					.strip_prefix('[')
					.is_some_and(|size| size.starts_with(|c: char| c.is_ascii_digit()))
		})
	})
}

/// The console's own look for the drop-in's parts, over what the drop-in
/// draws (the shared design language, `docs/agents/design-language.md`):
/// no frame of its own, the console's fields, buttons, links and current
/// item, panels side by side only from `lg` (beside the rail, `md` leaves
/// too little room), and bodies that may shrink so long identifiers wrap
/// (`style::document_css` breaks long words) rather than run out of their
/// column.
const fn own_look(part: Part) -> Option<&'static str> {
	Some(match part {
		// No frame of its own: the page is the console's, like Billing's.
		Part::Page => {
			"md:flex-col max-w-[720px] gap-6 p-0 md:p-0 border-0 rounded-none \
			 bg-[var(--cloud-paper)]"
		}
		// The heading and its sections' list across the top at every width,
		// so the page heading is never squeezed into a column, and a
		// section's title over its body, in the page's one column.
		Part::Sidebar => "md:w-full",
		// Title and what it's for close together, as a console card's head
		// (`style::CARD_HEAD`).
		// Its head 28px over its body, as a console form card's
		// (`style::FORM_HEAD`): the body's 20px gap and 8px more.
		Part::SectionHeader => "md:w-full gap-1 mb-2",
		// A card's or a dialog's head as the console's: left-aligned, its
		// title and what it's for 4px apart (`style::CARD_HEAD`).
		Part::Header => "items-start gap-1",
		// The sections as the environment page's tabs: words on a hairline,
		// the current one in ink over a coral bar.
		Part::Navigation => "flex-wrap md:flex-row gap-x-1 border-b border-[var(--cloud-line)]",
		// Each section a console card, the page's sections a column of
		// them, as the console's own pages are; its body's rows and fields
		// 20px apart, and its head 8px more over them (`SectionHeader`).
		Part::Section => {
			"md:flex-col gap-5 rounded-xl border border-[var(--cloud-line-strong)] \
			 bg-[var(--cloud-surface)] px-4 py-4 md:px-5 md:py-5"
		}
		Part::SectionBody => "min-w-0 gap-5",
		// A button and the link beside it as the console's forms set them
		// (`screens::username`): 12px apart, the link level with the
		// button's words (`style::document_css`).
		Part::RowActions => "gap-3",
		Part::PageBody => "min-w-0 gap-4",
		// The page heading is the console's (`style::document_css` sets the
		// h1's size); a tab's heading is a step above its sections' titles,
		// which are card titles.
		Part::Title => crate::style::CARD_HEADLINE,
		// A field's label as the console's own: the reading size in ink.
		Part::Label => crate::style::FIELD_LABEL_ABOVE,
		// The console's leading for its prose, so a drop-in reads like the
		// pages around it.
		Part::Subtitle | Part::SectionDescription | Part::Loading | Part::Empty => {
			crate::style::SECONDARY
		}
		// A field's hint is the console's own (`style::MUTED`): its size and
		// its quieter ink; a row's details are fine print.
		Part::Hint => crate::style::MUTED,
		Part::RowDetail => "max-w-[560px] text-[13px] leading-snug text-[var(--cloud-ink-2)]",
		// Its drawn block's 4px kept as room of its own, as the console's
		// raised button keeps it (`components::raised`), so a link beside it
		// is clear of its ring.
		Part::PrimaryButton => {
			"self-start mr-1 border-2 border-[var(--cloud-button-line)] bg-[var(--cloud-button)] \
			 text-[var(--cloud-button-text)] hover:bg-[var(--cloud-button)] \
			 active:bg-[var(--cloud-button)]"
		}
		Part::SecondaryButton | Part::ProviderButton => {
			"self-start border-[1.5px] border-[var(--cloud-action-line)] bg-[var(--cloud-surface)] \
			 hover:bg-[var(--cloud-sunken)] active:translate-y-px"
		}
		// 15px, the body size; a touch screen's fields are 16px
		// (`style::document_css`), so iOS doesn't zoom in on focus.
		Part::Input => {
			"border-[1.5px] border-[var(--cloud-control-line)] bg-[var(--cloud-sunken)] text-[15px]"
		}
		// A code to type is an identifier: the mono face at the same size,
		// as the console sets a code among facts (`style::FIGURE`), from the
		// left (`style::DROP_IN`) and untracked as sign-in's code is
		// (`screens::sign_in`), in a field about as wide as a code, as the
		// console sizes a field to its value (`style::NUMBER_INPUT`).
		Part::CodeInput => {
			"w-full max-w-[16rem] border-[1.5px] border-[var(--cloud-control-line)] bg-[var(--cloud-sunken)] \
			 text-[15px] tracking-normal font-[var(--cloud-font-mono)]"
		}
		// Links: ink words on the coral line, as the console's own.
		// Pressed, a link gives way a pixel as the console's do, the
		// footer's link too.
		Part::LinkButton | Part::FooterLink => {
			"self-start rounded-none border-b-2 border-[var(--cloud-coral)] \
			 text-[var(--cloud-ink)] hover:opacity-100 hover:text-[var(--cloud-coral-text)] \
			 active:translate-y-px"
		}
		Part::NavigationItem => {
			"min-h-11 -mb-px justify-start rounded-none rounded-t-lg border-b-[3px] border-transparent \
			 bg-transparent px-2 text-[15px] text-[var(--cloud-ink-3)] hover:bg-transparent \
			 hover:text-[var(--cloud-ink)] active:text-[var(--cloud-ink)] \
			 active:bg-transparent active:translate-y-px"
		}
		Part::NavigationItemActive => {
			"min-h-11 -mb-px justify-start rounded-none rounded-t-lg border-b-[3px] border-[var(--cloud-coral)] \
			 bg-transparent px-2 text-[15px] text-[var(--cloud-ink)] active:bg-transparent \
			 active:translate-y-px"
		}
		// The organisation's logo and name under the page heading, on the
		// page's edge and as close under it as a page's lede is
		// (`style::PAGE_HEAD`).
		Part::MenuHeader => "px-0 py-0",
		// Choices, danger and secrets as the console draws its own: a
		// radio's outline in control ink, ink and a check once chosen;
		// danger in the bad ink on the surface, never a red fill; a secret
		// in the code face.
		Part::Choice => {
			"rounded-lg border-[1.5px] border-[var(--cloud-control-line)] bg-[var(--cloud-surface)] \
			 text-[var(--cloud-ink-2)] hover:bg-[var(--cloud-surface)] active:text-[var(--cloud-ink)] \
			 active:translate-y-px"
		}
		// A chosen toggle: ink on the well, with the drawn check the
		// console's style puts before its name. The line keeps its width, so a
		// row of toggles doesn't shift as they're pressed.
		Part::ChoiceSelected => {
			"rounded-lg border-[1.5px] border-[var(--cloud-ink)] bg-[var(--cloud-sunken)] text-[var(--cloud-ink)] \
			 active:bg-[var(--cloud-sunken)] active:translate-y-px"
		}
		Part::DangerButton => {
			"min-h-11 self-start rounded-lg border-[1.5px] border-[var(--cloud-bad)] \
			 bg-[var(--cloud-surface)] px-4 py-2 text-[15px] text-[var(--cloud-bad)] \
			 hover:bg-[var(--cloud-sunken)] active:translate-y-px"
		}
		Part::MenuItem => {
			"rounded-lg text-[15px] text-[var(--cloud-ink)] hover:bg-[var(--cloud-sunken)] \
			 active:translate-y-px"
		}
		Part::MenuItemDanger => {
			"rounded-lg text-[15px] text-[var(--cloud-bad)] hover:bg-[var(--cloud-sunken)] \
			 active:translate-y-px"
		}
		// A secret in a well, as the console's commands are, at the size an
		// identifier standing alone is (`style::FIGURE`).
		Part::Secret => {
			"rounded-lg bg-[var(--cloud-sunken)] px-3 py-2 font-[var(--cloud-font-mono)] \
			 text-[15px] leading-relaxed tracking-normal text-[var(--cloud-ink)]"
		}
		// The QR code on the console's own tile: white in both appearances,
		// the size the console's own code is.
		Part::QrCode => crate::style::QR_TILE,
		Part::SectionTitle => crate::style::CARD_TITLE,
		Part::Avatar | Part::OrganizationLogo => {
			"border border-[var(--cloud-line-strong)] bg-[var(--cloud-sunken)] text-[var(--cloud-ink)]"
		}
		// What went wrong, as the console says it (`components::problem`):
		// words in the bad ink after a drawn cross (`style::document_css`),
		// no box of its own.
		Part::Alert | Part::FieldError => {
			"max-w-[560px] flex-row items-start gap-2 border-0 bg-transparent px-0 py-0 \
			 text-[15px] leading-normal text-[var(--cloud-bad)]"
		}
		// A badge is read, not pressed: its edge is the passive line, as a
		// card's is; the control ink is kept for what can be pressed.
		Part::Badge => "border-[var(--cloud-line-strong)] text-[var(--cloud-ink-2)]",
		// Something to know, such as that a code was sent: said in the
		// secondary ink as the console's own notes are (`style::SECONDARY`),
		// after the console's info ring (`components::ICON_DOT`, drawn by
		// `style::DROP_IN`) where what went wrong has its cross, so the two
		// are told apart by their marks and their inks, neither in a box.
		// The field it's about names it as its description, and it sits
		// 8px nearer what follows it than what comes before, so it reads
		// with that field, as a code sent reads with the Code field.
		Part::Notice => {
			"max-w-[560px] -mb-2 flex-row items-start gap-2 rounded-none border-0 bg-transparent \
			 px-0 py-0 text-[15px] leading-normal text-[var(--cloud-ink-2)]"
		}
		// The backup codes and what a client asks for sit in the console's
		// well (`style::WELL`): sunken, with no line of its own.
		Part::Codes | Part::Permissions => {
			"rounded-lg border-0 bg-[var(--cloud-sunken)] px-3 py-3 md:px-4 md:py-4"
		}
		// A dialog, such as the one that asks to confirm it's you, on the
		// palette's scrim: a console card's surface and corners (`Card`),
		// drawn in ink, since a softer line melts into the dimmed page.
		Part::Overlay => "bg-[var(--cloud-scrim)]",
		Part::Card => {
			"gap-5 rounded-xl border border-[var(--cloud-ink)] bg-[var(--cloud-surface)] \
			 px-4 py-4 md:px-5 md:py-5"
		}
		Part::Menu => "rounded-xl border-[var(--cloud-ink)] bg-[var(--cloud-surface)]",
		_ => return None,
	})
}

/// `/account`.
pub fn page(navigation: &Navigation) -> Element {
	view(&Console::get(), navigation)
}

/// The page: the account panel, then on a phone the pages about the person
/// that live elsewhere, then Sign out.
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
		// While focus is in the panel, its keys are its own: "W" typed
		// into one of its fields stays there rather than turning the cards
		// over.
		.on(NativeEventSlot::Focus, move |_| {
			typing.set(true);
			EventOutcome::Unhandled
		})
		.on(NativeEventSlot::Blur, move |_| {
			typing.set(false);
			EventOutcome::Unhandled
		})
		// On a phone, the way to them comes first, in reach without
		// scrolling past the account's cards.
		.child(elsewhere(&console))
		.child(
			Account::new()
				.profile_details(move || {
					View()
						.class("flex-col gap-6 w-full")
						.children(picture(&console))
						.child(username(&console))
				})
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
				Kind::Secondary,
				"Sign out",
				account.sign_out.is_pending().then_some("Signing out…"),
				sign_out,
			),
		))
}

/// The person's picture, as the first part of Profile: their personal
/// organisation's logo, which its owner changes. Nothing for someone with
/// no organisation of their own.
fn picture(console: &Console) -> Option<Element> {
	let appearance = use_appearance();
	let Load::Ready(me) = console.me() else {
		return None;
	};
	let own = me.organizations.iter().find(|organization| {
		organization.personal && organization.role == leptoskit_cloud::access::Role::Owner
	})?;

	Some(
		View()
			.class(appearance.class(Part::Section))
			.test_id("account-picture")
			.child(
				View()
					.class(appearance.class(Part::SectionHeader))
					.child(
						Heading(3, "Profile picture").class(appearance.class(Part::SectionTitle)),
					)
					.child(
						Text(
							"Shown beside your name in the console, to you and to the people in \
							 your organisations.",
						)
						.class(crate::style::SECONDARY),
					),
			)
			.child(
				View()
					.class(appearance.class(Part::SectionBody))
					.child(super::picture::view(
						console,
						&super::picture::PictureRow {
							label: super::picture::Label::None,
							..super::picture::PictureRow::organization(own)
						},
					)),
			),
	)
}

/// The username, as the second part of Profile: the slug of the person's own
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
				// It says the address it makes, as the editor's hint does.
				.child(crate::components::prose(
					&Username::read(console).map_or_else(
						|| {
							"Your console address, and the organisation the command line uses \
							 when you don't name one."
								.to_owned()
						},
						|username| {
							format!(
								"Your console address, `{}/{}`, and the organisation the command \
								 line uses when you don't name one.",
								console.host(),
								username.slug
							)
						},
					),
					crate::style::SECONDARY,
				)),
		)
		.child(
			View()
				.class(appearance.class(Part::SectionBody))
				.child(body),
		)
}

/// The other pages about the person: their organisations, the operator's
/// screen for the cloud's operators, and the docs. Below 768px there's no
/// rail and the top bar is only the trail and the appearance, and the tab
/// bar's Account leads here, so they're listed first, above the account's
/// cards; wider, the rail and the bar have them.
fn elsewhere(console: &Console) -> Element {
	let operator = matches!(console.me(), Load::Ready(me) if me.operator);

	View()
		.class("md:hidden flex-col gap-1 w-full")
		.role(Role::Navigation)
		.accessibility_label("More")
		.child(
			Text("More")
				.class(crate::style::GROUP_LABEL)
				.aria_hidden(true),
		)
		.child(
			// A row, as long as all three fit on one line; under 390px
			// one to a line (`more-links` in `document_css`), where a row
			// left the last alone on a line of its own.
			View()
				.class("flex-row flex-wrap items-center gap-x-5")
				.test_id("more-links")
				.child(link("Your organisations →", "/organizations"))
				.children(operator.then(|| link("Operator →", "/operator")))
				.child(link("Docs ↗", crate::DOCS_URL)),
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

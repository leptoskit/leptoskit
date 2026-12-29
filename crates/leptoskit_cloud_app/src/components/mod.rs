//! The pieces every screen is built from (`docs/agents/cloud-design.md` §5).
//!
//! The ones the admin has too (`Tone`, `status_word`, `mint_tab`, `Kind`,
//! `link_button`, `link`, `raised`, `margin_note`, `mark`, `icon`,
//! `env_pill`, and the account screen's `card`) keep the admin's names and
//! behaviour, so moving both into one crate later is mechanical. Behaviour
//! the admin wires in its script is a signal here.

pub mod avatar;
mod chips;
mod choice;
mod command_block;
mod get_started;
mod icons;
mod mark;
mod once_value;
mod plan_choice;
mod qr;

mod row_question;
mod sheet;
pub mod theme_toggle;
mod turn_card;

pub use avatar::Subject;
pub use avatar::avatar;
pub use avatar::hide_broken_pictures;
pub use chips::Connection;
pub use chips::CostMeter;
pub use chips::EnvRow;
pub use chips::Environment;
pub use chips::OfflineChip;
pub use chips::ShippingChip;
pub use choice::Choice;
pub use choice::Choosable;
pub use command_block::COPIED_FOR;
pub use command_block::CommandBlock;
pub use command_block::CommandLine;
pub use get_started::GetStarted;
pub use icons::ICON_BIN;
pub use icons::ICON_PENCIL;
pub use icons::IconTone;
pub use icons::icon_button;
use leptoskit::native::Capitalize;
use leptoskit::native::Keyboard;
use leptoskit::native::Live;
use leptoskit::native::SubmitLabel;
use leptoskit::prelude::*;
pub use mark::ICON_ACCOUNT;
pub use mark::ICON_ALERT;
pub use mark::ICON_APPS;
pub use mark::ICON_ARROW;
pub use mark::ICON_ARROW_DOWN;
pub use mark::ICON_ARROW_UP;
pub use mark::ICON_BACK;
pub use mark::ICON_BILLING;
pub use mark::ICON_CHECK;
pub use mark::ICON_CHEVRON_DOWN;
pub use mark::ICON_CHEVRON_UP;
pub use mark::ICON_CROSS;
pub use mark::ICON_DOT;
pub use mark::ICON_EXTERNAL;
pub use mark::ICON_INBOX;
pub use mark::ICON_OPERATOR;
pub use mark::ICON_PEOPLE;
pub use mark::ICON_PLUS;
pub use mark::ICON_RELEASES;
pub use mark::ICON_SEARCH;
pub use mark::ICON_SWITCH;
pub use mark::glyph;
pub use mark::icon;
pub use mark::icon_large;
pub use mark::mark;
pub use once_value::OnceValue;
pub use plan_choice::KeyAction;
pub use plan_choice::PlanChoice;
pub use plan_choice::plan_days;
pub use qr::QrCode;
pub use row_question::RowQuestion;
pub use sheet::Stamp;
pub use sheet::StampSize;
pub use sheet::sheet;
pub use sheet::sheet_rule;
pub use sheet::wide_sheet;
pub use theme_toggle::theme_switch;
pub use theme_toggle::theme_toggle;
pub use turn_card::TurnCard;
pub use turn_card::Turned;
pub use turn_card::fact;
pub use turn_card::fact_code;
pub use turn_card::mint_tab;

use crate::style;

/// A state word's tone, always shown with an icon and a word, never colour
/// alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
	/// ✓ Live, Running, Approved.
	Good,
	/// ! Waiting, Needs you.
	Warn,
	/// ✕ Failed, Denied.
	Bad,
	/// • Queued, Cancelled.
	Info,
}

impl Tone {
	/// The tone's icon, as path data for [`glyph`].
	#[must_use]
	pub const fn icon(self) -> &'static str {
		match self {
			Self::Good => ICON_CHECK_PATH,
			Self::Warn => ICON_ALERT_PATH,
			Self::Bad => ICON_CROSS_PATH,
			Self::Info => ICON_DOT_PATH,
		}
	}

	/// The text colour class for this tone.
	#[must_use]
	pub const fn text(self) -> &'static str {
		match self {
			Self::Good => style::TONE_GOOD,
			Self::Warn => style::TONE_WARN,
			Self::Bad => style::TONE_BAD,
			Self::Info => style::TONE_INFO,
		}
	}

	/// The border colour class for this tone, for stamps.
	#[must_use]
	pub const fn border(self) -> &'static str {
		match self {
			Self::Good => style::TONE_GOOD_EDGE,
			Self::Warn => style::TONE_WARN_EDGE,
			Self::Bad => style::TONE_BAD_EDGE,
			Self::Info => style::TONE_INFO_EDGE,
		}
	}
}

const ICON_CHECK_PATH: &str = ICON_CHECK;
const ICON_ALERT_PATH: &str = ICON_ALERT;
const ICON_CROSS_PATH: &str = ICON_CROSS;
const ICON_DOT_PATH: &str = ICON_DOT;

/// A state word with its drawn icon: a tick and "Approved".
pub fn status_word(tone: Tone, word: impl Into<String>) -> Element {
	// The icon keeps to the first line when the words wrap.
	View()
		.class("max-w-full flex-row items-start gap-1.5")
		.class(tone.text())
		.child(
			View()
				.class("h-[23px] shrink-0 justify-center")
				.child(glyph(tone.icon())),
		)
		.child(
			Text(word.into())
				.class(style::STATE_WORDS)
				.class("min-w-0 shrink"),
		)
}

/// A state said in a short lead and what it means: the icon and the lead
/// in the state's colour, the rest in the secondary ink (state colour is
/// for the state, not its explanation), one sentence that wraps under the
/// icon's first line. `lead` is runs, so a name in it can be in mono.
pub fn status_lead(tone: Tone, lead: Vec<Element>, rest: Element) -> Element {
	View()
		.class("max-w-full flex-row items-start gap-1.5")
		.child(
			View()
				.class("h-[23px] shrink-0 justify-center")
				.class(tone.text())
				.child(glyph(tone.icon())),
		)
		.child(
			// The reading measure: its runs are inline in a browser, so the
			// sentence, not each run, holds to 560px.
			View()
				.class("min-w-0 max-w-[560px] shrink flex-row flex-wrap gap-x-1")
				.class(tone.text())
				.test_id("prose")
				.children(lead)
				.child(Text(" ").class(style::SECONDARY))
				.child(rest),
		)
}

/// [`status_lead`] with plain words: `lead` in the state's colour, `rest`
/// in the secondary ink with its figures and sums in mono.
pub fn status_said(tone: Tone, lead: &str, rest: &str) -> Element {
	// Code in the sentence is chipped as anywhere else (`prose`, which sets
	// figures as `figured` does).
	let rest = if rest.contains('`') {
		prose(rest, style::SECONDARY)
	} else {
		figured(rest, style::SECONDARY, style::FIGURE_INLINE)
	};

	status_lead(
		tone,
		vec![Text(lead.to_owned()).class(style::STATE_WORDS)],
		rest,
	)
}

/// [`status_said`] whose fact is in the body's ink, a step over the
/// ink-2 sentence that follows it: the first part of a warning in two
/// parts, as a limit's ("At the limit: …", then what makes room).
pub fn status_said_ink(tone: Tone, lead: &str, rest: &str) -> Element {
	status_said_ink_with(tone, lead, rest, None)
}

/// [`status_said_ink`] with `rest_id` on the fact alone, so a group named
/// for the state can be described by the fact without its name said
/// twice.
pub fn status_said_ink_with(tone: Tone, lead: &str, rest: &str, rest_id: Option<&str>) -> Element {
	let rest = if rest.contains('`') {
		prose(rest, style::BODY)
	} else {
		figured(rest, style::BODY, style::FIGURE_BODY)
	};

	let rest = match rest_id {
		Some(id) => rest.id(id),
		None => rest,
	};

	status_lead(
		tone,
		vec![Text(lead.to_owned()).class(style::STATE_WORDS)],
		rest,
	)
}

/// A sentence that says something went wrong, announced as it appears, with
/// a drawn cross so it never relies on colour.
pub fn problem(text: impl Into<String>) -> Element {
	View()
		.class("flex-row items-start gap-2")
		.class(Tone::Bad.text())
		.child(
			View()
				.class("h-6 shrink-0 justify-center")
				.child(glyph(ICON_CROSS_PATH)),
		)
		.child(
			View()
				.role(leptoskit::native::Role::Alert)
				.class(style::FIELD_ERROR)
				.class("flex-1")
				.child(problem_words(&text.into())),
		)
}

/// A problem's words, any code in them on chips and any figure in mono in
/// the problem's red as a sentence sets them (`` `ana` is taken``,
/// "deployment #7 of `blog/production`"): one treatment for code and
/// figures in every field's problem and form's refusal.
pub fn problem_words(text: &str) -> Element {
	prose(text, style::FIELD_ERROR)
}

/// [`problem`] in a place kept for it by a form's buttons (over them, or
/// after them where the field's own problem is over them): always there,
/// out of the flow while it has nothing to say, so the buttons keep their
/// place in the page as it comes and goes. Its words carry `id` (ending
/// `-problem`): the button that was pressed is described by them, and
/// focus goes back to it with [`crate::focus::again`], so they're said
/// once, as focus arrives, or through the page's alert when focus was
/// there already; never an alert of their own, which a move of focus at
/// the same moment would talk over.
pub fn problem_kept(id: &str, text: Option<&str>) -> Element {
	problem_kept_with(id, text, None)
}

/// [`problem_kept`] with something under its words, such as a way to what
/// makes room ("How to make room ↑"): it comes and goes with them, in a
/// place of its own that's always there, so nothing around it is drawn
/// again.
pub fn problem_kept_with(id: &str, text: Option<&str>, after: Option<Element>) -> Element {
	View()
		.class(if text.is_some() {
			"flex-row items-start gap-2"
		} else {
			"absolute h-px w-px overflow-hidden"
		})
		.class(Tone::Bad.text())
		.child(
			View()
				.class("h-6 shrink-0 justify-center")
				.children(text.map(|_| glyph(ICON_CROSS_PATH))),
		)
		.child(
			View()
				.class("flex-1 min-w-0 flex-col items-start gap-1")
				// Its words, with any code in them on chips as a sentence
				// sets it.
				.child(
					View()
						.id(id)
						.class(style::FIELD_ERROR)
						.child(problem_words(text.unwrap_or_default())),
				)
				.child(
					View()
						.class(if after.is_some() { "" } else { "hidden" })
						.children(after),
				),
		)
}

/// [`problem`] for a field that focus is moved to with it: the field's
/// description says it as focus arrives, so it isn't an alert as well,
/// which would be heard twice.
pub fn problem_described(text: &str) -> Element {
	View()
		.class("flex-row items-start gap-2")
		.class(Tone::Bad.text())
		.child(
			View()
				.class("h-6 shrink-0 justify-center")
				.child(glyph(ICON_CROSS_PATH)),
		)
		.child(
			View()
				.class(style::FIELD_ERROR)
				.class("flex-1")
				.child(problem_words(text)),
		)
}

/// How a field's problem is said.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Said {
	/// Found on pressing, with focus left where it was: an alert.
	Alert,
	/// Found while typing: a polite status, there before it speaks.
	AsTyped,
	/// Found on pressing, with focus moved to the field: its description.
	OnFocus,
}

/// The place a field's problem found while typing goes: always there, so
/// the first problem is announced (a polite status mounted with its words
/// often isn't), and out of the flow while it has nothing to say.
fn problem_slot(text: Option<&str>) -> Element {
	View()
		.class(if text.is_some() {
			"flex-row items-start gap-2"
		} else {
			"absolute h-px w-px overflow-hidden"
		})
		.class(Tone::Bad.text())
		.child(
			View()
				.class("h-6 shrink-0 justify-center")
				.children(text.map(|_| glyph(ICON_CROSS_PATH))),
		)
		.child(
			View()
				.role(leptoskit::native::Role::Status)
				.aria_live(Live::Polite)
				.class(style::FIELD_ERROR)
				.class("flex-1")
				.child(problem_words(text.unwrap_or_default())),
		)
}

/// A sentence that reports progress or an outcome politely, after the
/// quiet ring the drop-ins' notices carry, so an outcome reads the same
/// on every page. It has one shape whatever it says, as `problem_slot`
/// has: the same box, ring place and status, so the status the words
/// arrive in is the one that was already there and they're announced.
/// With nothing to say it's out of the flow.
pub fn notice(text: impl Into<String>) -> Element {
	let text = text.into();
	let said = !text.is_empty();

	View()
		.class(if said {
			"flex-row items-start gap-2"
		} else {
			"absolute h-px w-px overflow-hidden"
		})
		.child(
			View()
				.class("h-6 shrink-0 justify-center text-[var(--cloud-ink-3)]")
				.aria_hidden(true)
				.children(said.then(|| glyph(ICON_DOT_PATH))),
		)
		.child(
			Status(text)
				.aria_live(Live::Polite)
				.class(style::SECONDARY)
				.class("flex-1"),
		)
}

/// What a button looks like.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
	/// Sun fill, framed in ink, on an ink offset block.
	Primary,
	/// Surface with a control-contrast border.
	Secondary,
	/// The secondary of the shared language: ink words over a coral pen
	/// line, like a link, for an action beside the primary one.
	Quiet,
	/// Bad text and border.
	Danger,
	/// Bad text only.
	DangerQuiet,
}

impl Kind {
	/// The button's classes.
	#[must_use]
	pub const fn class_name(self) -> &'static str {
		match self {
			Self::Primary => style::BUTTON_PRIMARY,
			Self::Secondary => style::BUTTON_SECONDARY,
			Self::Quiet => style::BUTTON_QUIET,
			Self::Danger => style::BUTTON_DANGER,
			Self::DangerQuiet => style::BUTTON_DANGER_QUIET,
		}
	}
}

/// A link that looks like a button: a real `<a href>` on the web. A label
/// that ends in ` →` or ` ↗` gets the drawn arrow instead, which screen
/// readers don't hear.
pub fn link_button(kind: Kind, label: &str, href: impl Into<String>) -> Element {
	if kind == Kind::Quiet {
		return link(label, href);
	}

	let (words, arrow) = split_arrow(label);
	let link = Pressable(words)
		.href(href)
		.class(kind.class_name())
		.child(Text(words))
		.children(arrow.map(glyph));

	if kind == Kind::Primary {
		raised(link)
	} else {
		link
	}
}

/// A plain text link: ink words over a coral pen line. A label that ends
/// in ` →` (stays in the console) or ` ↗` (leaves it), or starts with `← `
/// (up to the page this one belongs to), gets the drawn arrow beside it
/// instead of the character, and screen readers hear only the words.
pub fn link(label: impl Into<String>, href: impl Into<String>) -> Element {
	link_in(&label.into(), href.into(), style::LINK)
}

/// A [`link`] whose words are a machine's, such as a hostname: in mono,
/// as the same words read when they aren't a link.
pub fn link_code(label: impl Into<String>, href: impl Into<String>) -> Element {
	link_in(&label.into(), href.into(), style::LINK_CODE)
}

fn link_in(label: &str, href: String, words_class: &'static str) -> Element {
	let (words, back) = match label.strip_prefix("← ") {
		Some(words) => (words, Some(ICON_BACK)),
		None => (label, None),
	};

	let (words, arrow) = split_arrow(words);
	// The last word and the arrow after it never part, so a label that
	// wraps never leaves its arrow alone on a line; with three words or
	// more, the last two hold together too, as a sentence's do.
	let split = words.split(' ').count();

	let (head, last) = match words
		.rsplitn(if split >= 3 { 3 } else { 2 }, ' ')
		.collect::<Vec<_>>()[..]
	{
		[last, before, head] if !head.is_empty() => {
			(Some(format!("{head} ")), format!("{before}\u{a0}{last}"))
		}

		[last, head] if !head.is_empty() => (Some(format!("{head} ")), last.to_owned()),

		_ => (None, words.to_owned()),
	};
	// The drawn ↗ is hidden, so where an outside link goes is said.
	let outside = arrow == Some(ICON_EXTERNAL);
	// Unless its words are that site already, as a hostname link's are.
	let site = outside
		.then(|| href.split('/').nth(2).filter(|host| !words.contains(host)))
		.flatten()
		.map(|host| format!("On {host}"));
	// As wide as its words, so its ring and the place a press lands are
	// the link's, not its column's. In a browser its words are one run of
	// text, underlined line by line (`style::document_css`). 11px over and
	// under its words at any length: one line makes a 44px target, and a
	// link that wraps keeps the space around it that a one-line link has.
	let pressable = match site {
		Some(site) => Pressable(words).aria_description(site),
		None => Pressable(words),
	};

	pressable
		.href(href)
		.class("min-h-11 py-[11px] max-w-full self-start justify-center cursor-pointer")
		.class(style::PRESS)
		.child(
			View()
				.class(style::LINK_ROW)
				.test_id("link-row")
				.children(back.map(glyph))
				.children(head.map(|head| underlined_in(Text(head), words_class)))
				.child(
					View()
						.class("flex-row items-center gap-1")
						.test_id("link-tail")
						.child(underlined_in(Text(last), words_class))
						.children(arrow.map(glyph)),
				),
		)
}

/// A link label's words, and the drawn arrow its trailing ` →`, ` ↗`, ` ↓`
/// or ` ↑` asks for.
#[must_use]
pub fn split_arrow(label: &str) -> (&str, Option<&'static str>) {
	if let Some(words) = label.strip_suffix(" →") {
		(words, Some(ICON_ARROW))
	} else if let Some(words) = label.strip_suffix(" ↗") {
		(words, Some(ICON_EXTERNAL))
	} else if let Some(words) = label.strip_suffix(" ↓") {
		(words, Some(ICON_ARROW_DOWN))
	} else if let Some(words) = label.strip_suffix(" ↑") {
		(words, Some(ICON_ARROW_UP))
	} else {
		(label, None)
	}
}

/// Where the arrow keys move in a radio group of `count` options from the
/// checked one, `current`: right and down to the next, left and up to the
/// one before, wrapping. With none checked, focus is on the first, so the
/// next is the second. `None` for any other key.
#[must_use]
pub fn radio_step(key: &KeyPress, current: Option<usize>, count: usize) -> Option<usize> {
	if count == 0 {
		return None;
	}

	let forward =
		key.is("ArrowRight", false, false, false) || key.is("ArrowDown", false, false, false);
	let back = key.is("ArrowLeft", false, false, false) || key.is("ArrowUp", false, false, false);

	match (forward, back, current) {
		(true, _, Some(at)) => Some((at + 1) % count),
		(true, _, None) => Some(1 % count),
		(_, true, Some(at)) => Some((at + count - 1) % count),
		(_, true, None) => Some(count - 1),
		_ => None,
	}
}

/// A button that runs `action`, styled as `kind`, before any elevation. A
/// busy button keeps its place, says what it is doing, and shows a spinner.
pub fn plain_button(
	kind: Kind,
	label: impl Into<String>,
	busy: Option<&str>,
	action: impl Fn() + Send + Sync + 'static,
) -> Element {
	let label = label.into();
	let text = busy.map_or_else(|| label.clone(), str::to_owned);
	// A quiet button's arrow is drawn after its underline, as a link's is,
	// and screen readers hear only the words.
	let (text, arrow) = if kind == Kind::Quiet {
		let (words, arrow) = split_arrow(&text);
		(words.to_owned(), arrow)
	} else {
		(text, None)
	};

	// Busy, it ignores presses but keeps focus, so a keyboard user whose
	// request fails is still where they were.
	let busy_now = busy.is_some();
	let mut button = Pressable(text.clone())
		.class(kind.class_name())
		.role(leptoskit::native::Role::Button)
		.aria_busy(busy_now)
		.on_press(move || {
			if !busy_now {
				action();
			}
		});

	// Every kind gives way a pixel when pressed: words alone take the press
	// here, the framed kinds carry it in their own classes, and a raised
	// button moves onto its block.
	if kind == Kind::Quiet {
		button = button.class(style::PRESS);
	}

	if busy.is_some() {
		button = button.child(ActivityIndicator(true).aria_hidden(true));
	}

	if kind == Kind::Quiet {
		return button.child(
			View()
				.class("min-w-0 flex-row items-center gap-1")
				.child(underlined(Text(text)))
				.children(arrow.map(glyph)),
		);
	}

	button.child(Text(text))
}

/// A sentence in `class` with its code, written between backticks, on the
/// sunken chip in the mono face: leptoskit's text runs have no face of
/// their own, so each word and each chip is its own text. In a browser they
/// are runs of one paragraph, a real space between them
/// (`style::document_css`), so the sentence wraps, selects, translates and
/// is read as running text; a long chip breaks inside itself and its stop
/// follows its last line. The last two words never part, nor a short last
/// chip and the word before it, so no line holds one word alone.
pub(crate) fn prose(text: &str, class: &'static str) -> Element {
	if !text.contains('`') {
		// Figures in it are set as `figured` sets them, at the sentence's
		// size in the mono face.
		let words: Vec<&str> = text.split(' ').collect();

		if (0..words.len()).any(|index| is_figure(&words, index)) {
			return figured(text, class, style::figure_for(class));
		}

		return Text(glue_last(text)).class(class).class("max-w-[560px]");
	}

	// The sentence as words and chips, in order.
	let mut pieces: Vec<Piece> = Vec::new();
	let mut code: Option<(Option<String>, String)> = None;
	// An opening bracket or quote right before a chip, held to it.
	let mut opening: Option<String> = None;
	let parts: Vec<&str> = text.split('`').collect();

	for (index, part) in parts.iter().enumerate() {
		if index % 2 == 1 {
			if let Some((opened, code)) = code.take() {
				pieces.push(Piece::Chip(opened, code, None));
			}

			code = Some((opening.take(), (*part).to_owned()));
			continue;
		}

		let mut words = part.trim_end();

		if let Some((opened, before)) = code.take() {
			let glued = words
				.find(|character: char| !".,;:!?)'’”".contains(character))
				.unwrap_or(words.len());

			pieces.push(Piece::Chip(
				opened,
				before,
				Some(words[..glued].to_owned()).filter(|glued| !glued.is_empty()),
			));
			words = &words[glued..];
		}

		// "an underscore (" before `_`: the bracket goes with the chip.
		if index + 1 < parts.len() && !part.ends_with(char::is_whitespace) {
			let (head, last) = words
				.rsplit_once(char::is_whitespace)
				.unwrap_or(("", words));

			if !last.is_empty() && last.chars().all(|character| "(“‘[".contains(character)) {
				opening = Some(last.to_owned());
				words = head;
			}
		}

		pieces.extend(
			words
				.split_whitespace()
				.map(|word| Piece::Word(word.to_owned())),
		);
	}

	if let Some((opened, code)) = code {
		pieces.push(Piece::Chip(opened, code, None));
	}

	// The sentence's last two pieces go together, so its last line is
	// never one word or one chip alone.
	let last = pieces.pop();
	let before = pieces.pop();

	match (before, last) {
		(Some(Piece::Word(before)), Some(Piece::Word(last))) => {
			pieces.push(Piece::Word(format!("{before}\u{a0}{last}")));
		}
		// A short chip only: a long one, such as an address, breaks inside
		// itself, so a word held to it would push it whole to a new line.
		(Some(Piece::Word(before)), Some(Piece::Chip(opened, code, glued)))
			if code.chars().count() <= 16 =>
		{
			pieces.push(Piece::Led(before, opened, code, glued));
		}
		(before, last) => pieces.extend(before.into_iter().chain(last)),
	}

	let count = pieces.len();
	// A paragraph's measure, as `style::SECONDARY` sets on its own text.
	View()
		.class("flex-row flex-wrap gap-x-1 max-w-[560px]")
		.test_id("prose")
		.children(
			pieces
				.into_iter()
				.enumerate()
				.flat_map(move |(index, piece)| {
					let piece = match piece {
						Piece::Word(word) => word_run(&word, class),
						Piece::Chip(opened, code, glued) => {
							chip(opened.as_deref(), &code, glued.as_deref(), class)
						}
						Piece::Led(word, opened, code, glued) => View()
							.class("flex-row gap-x-1 max-w-full min-w-0")
							.test_id("led")
							.child(Text(format!("{word}\u{a0}")).class(class))
							.child(chip(opened.as_deref(), &code, glued.as_deref(), class)),
					};

					let space = (index + 1 < count).then(|| Text(" ").class(class));
					std::iter::once(piece).chain(space)
				}),
		)
}

/// A heading that says a state, in `class`. The words after its colon are
/// one run that wraps whole ("Stopped:" over "Hobby is used up") and only
/// breaks between its own words when a line can't hold it at all, never
/// inside a word (`[data-testid=held]` is an inline block in a browser).
pub(crate) fn state_heading(level: u8, title: &str, class: &'static str) -> Element {
	match title.split_once(": ") {
		// Named whole, so a screen reader that stops at each run of an
		// inline block (VoiceOver on iOS) still says one heading.
		Some((state, why)) => View()
			.role(leptoskit::native::Role::Heading)
			.aria_level(u32::from(level))
			.accessibility_label(title.to_owned())
			.class(class)
			.child(Text(format!("{state}: ")))
			.child(Text(why.to_owned()).test_id("held")),
		None => Heading(level, title.to_owned()).class(class),
	}
}

/// A title that says a state: its icon in the state's colour on the
/// title's first line, the size and the edge a status line's has, so their
/// words line up, and the words in ink. As `TurnCard::state` draws it.
pub(crate) fn state_title(tone: Tone, title: Element) -> Element {
	View()
		.class("flex-auto min-w-0 flex-row items-start gap-1.5")
		.child(
			View()
				.class("h-[23px] shrink-0 justify-center")
				.class(tone.text())
				.aria_hidden(true)
				.child(glyph(tone.icon())),
		)
		// Its words are runs of text in a browser, so a reason that wraps
		// moves whole to the next line (`state_heading`, `style::WRAP`).
		.child(title.class("flex-1 min-w-0").test_id("state-title"))
}

/// A [`prose`] word, or its last two held together by a no-break space,
/// in `class`, a figure among them in the mono face at the same size.
fn word_run(word: &str, class: &'static str) -> Element {
	let parts: Vec<&str> = word.split('\u{a0}').collect();

	if !(0..parts.len()).any(|index| is_figure(&parts, index)) {
		return Text(word.to_owned()).class(class);
	}

	let figure = style::figure_for(class);
	let count = parts.len();
	let runs: Vec<Element> = parts
		.iter()
		.enumerate()
		.flat_map(|(index, part)| {
			let run = if is_figure(&parts, index) {
				let bare = part.trim_end_matches(['.', ',', ';', ':']);
				let after = &part[bare.len()..];
				vec![
					Some(Text(bare.to_owned()).class(figure)),
					(!after.is_empty()).then(|| Text(after.to_owned()).class(class)),
				]
			} else {
				vec![Some(Text((*part).to_owned()).class(class))]
			};

			run.into_iter()
				.flatten()
				.chain((index + 1 < count).then(|| Text("\u{a0}").class(class)))
				.collect::<Vec<_>>()
		})
		.collect();
	View().class("flex-row").test_id("led").children(runs)
}

/// Whether `words[index]` is a figure: a number or a sum of money, not a
/// date's day or year, which are words ("1 January", "10 December 2026").
/// A time is a figure.
fn is_figure(words: &[&str], index: usize) -> bool {
	let word = words[index];
	// A count after its `#` ("deployment #7") is a figure too.
	word.trim_start_matches(['$', '€', '£', '–', '−', '#'])
		.starts_with(|character: char| character.is_ascii_digit())
		&& !in_a_date(word)
		&& !words.get(index + 1).is_some_and(|after| is_month(after))
		&& !index
			.checked_sub(1)
			.and_then(|before| words.get(before))
			.is_some_and(|before| is_month(before) || (in_a_date(before) && !has_year(before)))
}

/// Whether a date held in one word ("10 December 2026,") already ends in
/// its year, so the figure after it, such as a time, is a figure of its own.
fn has_year(word: &str) -> bool {
	word.trim_end_matches([',', '.', ';', ':'])
		.rsplit('\u{a0}')
		.next()
		.is_some_and(|year| {
			year.len() == 4 && year.chars().all(|character| character.is_ascii_digit())
		})
}

/// A piece of a [`prose`] sentence.
enum Piece {
	/// A word, or the last two joined.
	Word(String),
	/// Code, with the bracket or quote that opens on it, and the stop,
	/// comma or bracket after it.
	Chip(Option<String>, String, Option<String>),
	/// A short last chip with the word before it, so it never ends a
	/// sentence alone on its line.
	Led(String, Option<String>, String, Option<String>),
}

/// `text` with its last two words joined by a no-break space, so a line
/// that wraps never leaves one word alone at the end.
pub(crate) fn glue_last(text: &str) -> String {
	match text.trim_end().rsplit_once(' ') {
		Some((head, last)) if !head.is_empty() => format!("{head}\u{a0}{last}"),
		_ => text.to_owned(),
	}
}

/// One [`prose`] chip, with the bracket before it and the stop or comma
/// after it, with no break between them.
fn chip(opening: Option<&str>, code: &str, glued: Option<&str>, class: &'static str) -> Element {
	// A short chip, such as `--kind preview`, never breaks across lines:
	// only a long one, such as an address, may.
	let whole = code.chars().count() <= 20;
	let chip = Text(code.to_owned())
		.class(style::chip_for(class))
		.class("max-w-full min-w-0 shrink")
		.test_id(if whole { "chip-whole" } else { "chip" });

	if opening.is_none() && glued.is_none() {
		return chip;
	}

	View()
		.class("flex-row max-w-full min-w-0")
		.children(opening.map(|opening| Text(opening.to_owned()).class(class)))
		.child(chip)
		.children(glued.map(|glued| Text(glued.to_owned()).class(class)))
}

/// Facts in a row, a dot between each, wrapping between facts. Each fact
/// is a list item led by its dot; the row draws nothing past its own left
/// edge, and each item reaches one dot's width back past its start, so the
/// dot before a line's first fact is never seen: no line starts or ends on
/// a dot, at any width, and each fact is heard as its own item.
pub(crate) fn facts_row(facts: Vec<Element>) -> Element {
	// Its facts share a baseline, words and mono figures alike
	// (`[data-testid=facts]`).
	View()
		.class("min-w-0 shrink flex-row flex-wrap items-center gap-x-5 gap-y-0.5 overflow-hidden")
		.role(leptoskit::native::Role::List)
		.test_id("facts")
		.children(facts.into_iter().map(|fact| {
			View()
				.class("min-w-0 shrink -ml-5 flex-row items-center")
				.role(leptoskit::native::Role::ListItem)
				.child(
					View()
						.class("w-5 shrink-0 items-center")
						.aria_hidden(true)
						.child(Text("·").class(style::MUTED)),
				)
				.child(fact)
		}))
}

/// The mark before a choice's name: a ✓ when it's chosen, an empty ring
/// when it isn't, so a row of choices reads as one pick-one group before
/// anything is chosen, never as a row of buttons, and choosing shifts
/// nothing.
pub(crate) fn choice_mark(chosen: bool) -> Element {
	if chosen {
		return glyph(ICON_CHECK);
	}

	View()
		.class("h-4 w-4 shrink-0 items-center justify-center")
		.aria_hidden(true)
		.child(View().class(style::CHOICE_RING))
}

/// Words with figures in them, such as "up to 3 instances": the words in
/// `words`, each figure in `figure` (the mono face), as one run of text.
pub(crate) fn figured(text: &str, words: &'static str, figure: &'static str) -> Element {
	let all: Vec<String> = text.split(' ').map(str::to_owned).collect();
	let count = all.len();
	// The reading measure, as a paragraph's: its runs are inline in a
	// browser, so the sentence holds to 560px, not each run.
	View()
		.class("max-w-[560px] flex-row flex-wrap gap-x-1")
		.test_id("prose")
		.children(
			all.clone()
				.into_iter()
				.enumerate()
				.flat_map(move |(index, word)| {
					// A figure is a number or a sum of money; the stop or comma after
					// it is the sentence's.
					let borrowed: Vec<&str> = all.iter().map(String::as_str).collect();
					let is_figure = is_figure(&borrowed, index);
					let word = word.as_str();
					let (word, after) = if is_figure {
						let figure = word.trim_end_matches(['.', ',', ';', ':']);
						(figure, &word[figure.len()..])
					} else {
						(word, "")
					};
					let word = Text(word.to_owned()).class(if is_figure { figure } else { words });
					let after = (!after.is_empty()).then(|| Text(after.to_owned()).class(words));
					// The last two words go together, so the last line is never
					// one word alone; a last run already held together by no-break
					// spaces ("Enter the newest code.") is more than one word, so it
					// stands on its own.
					let held = all.last().is_some_and(|last| last.contains('\u{a0}'));
					let space = (index + 1 < count).then(|| {
						Text(if index + 2 == count && !held {
							"\u{a0}"
						} else {
							" "
						})
						.class(words)
					});

					std::iter::once(word).chain(after).chain(space)
				}),
		)
}

/// Whether `word`, its stop or comma aside, is a month's name or its
/// short form: "January", "Dec".
fn is_month(word: &str) -> bool {
	const MONTHS: [&str; 12] = [
		"January",
		"February",
		"March",
		"April",
		"May",
		"June",
		"July",
		"August",
		"September",
		"October",
		"November",
		"December",
	];
	let word = word.trim_end_matches(['.', ',', ';', ':']);
	word.len() >= 3
		&& MONTHS
			.iter()
			.any(|month| month.starts_with(word) && (word.len() == 3 || word.len() == month.len()))
}

/// Whether `word` is a day and its month held together by a no-break
/// space: "1\u{a0}January".
fn in_a_date(word: &str) -> bool {
	word.split('\u{a0}').skip(1).any(is_month)
}

/// A figure and what it is, such as "`$5.00` of usage included each
/// month": the figure in the mono face, as Billing sets money, running on
/// into its words, so the first of them follows the figure on its line.
pub(crate) fn amount_line(amount: &str, words: &str) -> Element {
	View()
		.class("flex-row flex-wrap gap-x-1.5")
		.test_id("prose")
		.child(Text(amount.to_owned()).class(style::AMOUNT))
		.child(Text(" ").class(style::SECONDARY))
		.child(
			Text(format!("{words}."))
				.class(style::SECONDARY)
				.class("min-w-0 shrink"),
		)
}

/// An organisation's plan as the first-run pages say it, in the words
/// Billing uses: what it's on, what a free plan includes each month and
/// what happens once that's used, and that nothing charges for it. It's a
/// card under the Plan eyebrow, headed as Billing's plan card is ("Hobby,
/// free") and saying what the plan allows as Billing does, so it reads
/// apart from the page's steps and as the same thing Billing shows.
pub(crate) fn plan_terms(terms: &crate::data::PlanTerms) -> Element {
	plan_terms_and(terms, Vec::new())
}

/// [`plan_terms`], then `more` at its foot: who sees the rest of Billing,
/// for someone who can't open it.
pub(crate) fn plan_terms_and(terms: &crate::data::PlanTerms, more: Vec<Element>) -> Element {
	// The way past a free plan is a paid one only where the cloud sells
	// one.
	let no_charge = match (terms.sells, &terms.organization) {
		(Some(true), _) => crate::data::NO_CHARGE.to_owned(),

		(Some(false), Some(organization)) if terms.operator => {
			crate::data::no_charge_granted_by_you(organization)
		}

		(Some(false), Some(organization)) => crate::data::no_charge_granted(organization),
		(Some(false), None) => crate::data::NO_CHARGE_GRANTED.to_owned(),
		(None, _) => crate::data::NO_CHARGE_PLAIN.to_owned(),
	};

	let after = terms.included.is_some().then_some(crate::data::USED_UP);
	// What it costs, and the way to another plan, on its own quiet line, as
	// Billing sets it.
	let costs = terms.unpaid.then_some(no_charge);

	// A heading, not a landmark: on a first-run sheet the steps are the
	// page's subject, and the plan is one part of it.
	View()
		.class(style::CARD)
		.class("w-full")
		.test_id("plan-terms")
		.child(Heading(2, "Plan").class(style::GROUP_LABEL))
		.child(Text(terms.headline.clone()).class(style::CARD_HEADLINE))
		.children(terms.lead.clone().map(|lead| Text(lead).class(style::BODY)))
		.children(
			terms
				.included
				.as_deref()
				.map(|money| amount_line(money, "of usage included each month")),
		)
		.children(
			terms
				.allows
				.as_deref()
				.map(|allows| prose(allows, style::SECONDARY)),
		)
		.children(after.map(|after| Text(after).class(style::SECONDARY)))
		.children(costs.map(|costs| Text(costs).class(style::MUTED)))
		.children(more)
}

/// Words over the coral pen line, as links and quiet buttons draw them.
pub(crate) fn underlined(words: Element) -> Element {
	underlined_in(words, style::LINK)
}

/// [`underlined`] words in `class`.
fn underlined_in(words: Element, class: &'static str) -> Element {
	View()
		.class("min-w-0 shrink flex-col gap-px")
		.child(words.class(class).test_id("link-words"))
		.child(
			View()
				.class(style::LINK_LINE)
				.test_id("link-line")
				.aria_hidden(true),
		)
}

/// A button that runs `action`, styled as `kind`: a primary one sits on its
/// offset block.
pub fn button(
	kind: Kind,
	label: impl Into<String>,
	busy: Option<&str>,
	action: impl Fn() + Send + Sync + 'static,
) -> Element {
	let button = plain_button(kind, label, busy, action);

	if kind == Kind::Primary {
		raised(button)
	} else {
		button
	}
}

/// A primary button across its row, on its offset block: a sheet's main
/// action.
pub fn block_button(
	label: impl Into<String>,
	busy: Option<&str>,
	action: impl Fn() + Send + Sync + 'static,
) -> Element {
	raised_block(plain_button(Kind::Primary, label, busy, action).class("w-full"))
}

/// Puts a control on the brand's hard offset block, the elevation that
/// replaces shadows. The block lies 4px right of the control, and the
/// row keeps those 4px as its own, so a control beside it is as far from
/// the block as it would be from a button (8px), and 12px from the
/// control: clear of its focus ring, drawn 8px out to clear the block
/// (`style::document_css`), as the drop-ins' rows (`gap-3`) are.
pub fn raised(control: Element) -> Element {
	View()
		.class("relative self-start mr-1")
		.child(View().class(style::BUTTON_PRIMARY_BLOCK).aria_hidden(true))
		.child(control)
}

/// A raised control that fills its row, for the sheets' main actions.
pub fn raised_block(control: Element) -> Element {
	View()
		.class("relative w-full")
		.child(View().class(style::BUTTON_PRIMARY_BLOCK).aria_hidden(true))
		.child(control)
}

/// A margin note in the hand, with its lilac pencil line.
pub fn margin_note(text: impl Into<String>) -> Element {
	View()
		.class(style::NOTE)
		.role(leptoskit::native::Role::Note)
		.child(View().class(style::NOTE_LINE).aria_hidden(true))
		.child(
			View()
				.class("flex-1 flex-col gap-1")
				.child(
					View()
						.class(style::NOTE_HEAD)
						.child(glyph(mark::ICON_NOTE))
						.child(Text("Note").class(style::NOTE_LABEL).aria_hidden(true)),
				)
				.child(Text(text.into()).class(style::NOTE_TEXT)),
		)
}

/// A placeholder block while something loads: a fixed shape, no shimmer.
pub fn skeleton(class: &str) -> Element {
	View().class(style::SKELETON).class(class).aria_hidden(true)
}

/// The wrapper whose control's focus the console follows. The ring itself is
/// the document's dashed coral `:focus-visible` outline; `focus` holds the
/// focused control's `id`, so one signal serves every wrapper on the screen.
pub fn focus_ring(focus: RwSignal<Option<String>>, id: &str, control: Element) -> Element {
	let focused = focus.with(|current| current.as_deref() == Some(id));
	let entered = id.to_owned();
	let left = id.to_owned();
	let control = control
		.on(NativeEventSlot::Focus, move |_| {
			focus.set(Some(entered.clone()));
			EventOutcome::Unhandled
		})
		.on(NativeEventSlot::Blur, move |_| {
			if focus.with_untracked(|current| current.as_deref() == Some(left.as_str())) {
				focus.set(None);
			}

			EventOutcome::Unhandled
		});

	View()
		.class(if focused {
			style::FOCUS_RING
		} else {
			style::FOCUS_RING_OFF
		})
		.class("self-start")
		.child(control)
}

/// A one-line text field: Enter does `submit`, and typing does `change`.
pub(crate) fn text_input(
	console: &crate::console::Console,
	value: &str,
	keyboard: Keyboard,
	enabled: bool,
	change: impl Fn(&str) + Send + Sync + 'static,
	submit: KeyAction,
	next: Option<FocusRequest>,
) -> Element {
	let typing = console.typing;

	// Words are written as a sentence; an address or a count isn't.
	let words = keyboard == Keyboard::Text;
	// Enter moves on to the next field, as the key says, and sends the
	// form from the last.
	let enter: KeyAction = match next {
		Some(next) => std::sync::Arc::new(move || next.request()),
		None => submit,
	};
	TextInput()
		.submit_label(if next.is_some() {
			SubmitLabel::Next
		} else {
			SubmitLabel::Go
		})
		.value(value.to_owned())
		.keyboard(keyboard)
		.autocomplete("off")
		.capitalize(if words {
			Capitalize::Sentences
		} else {
			Capitalize::None
		})
		.autocorrect(words)
		.read_only(!enabled)
		.on_change(move |text: &str| change(text))
		.on_key(move |key| {
			if key.is("Enter", false, false, false) {
				enter();
				return EventOutcome::Handled;
			}

			EventOutcome::Unhandled
		})
		.on(NativeEventSlot::Focus, move |_| {
			typing.set(true);
			EventOutcome::Unhandled
		})
		.on(NativeEventSlot::Blur, move |_| {
			typing.set(false);
			EventOutcome::Unhandled
		})
}

/// A labelled text field with its error under it. The label names the field
/// for assistive technology and stays visible above it.
pub fn field(id: &str, label: &str, input: Element, error: Option<&str>) -> Element {
	field_with(id, label, input, error, Said::Alert, None, None)
}

/// [`field`] whose form puts focus on it whenever it shows a problem, so
/// the problem is its description rather than an alert.
pub fn field_focused(id: &str, label: &str, input: Element, error: Option<&str>) -> Element {
	field_with(id, label, input, error, Said::OnFocus, None, None)
}

/// [`field_focused`] with a hint under it.
pub fn field_focused_hinted(
	id: &str,
	label: &str,
	input: Element,
	error: Option<&str>,
	hint: Element,
) -> Element {
	field_with(id, label, input, error, Said::OnFocus, Some(hint), None)
}

/// [`field_focused`] also described by a sentence elsewhere, `lead` (by
/// id), when there is one, such as a warning over the form it's in.
pub fn field_focused_also(
	id: &str,
	label: &str,
	input: Element,
	error: Option<&str>,
	lead: Option<&str>,
) -> Element {
	field_with(id, label, input, error, Said::OnFocus, None, lead)
}

/// [`field_focused_hinted`] also described by a sentence above it, `lead`,
/// such as how to get what it asks for, said before the hint.
pub fn field_focused_led(
	id: &str,
	label: &str,
	input: Element,
	error: Option<&str>,
	hint: Element,
	lead: &str,
) -> Element {
	field_with(
		id,
		label,
		input,
		error,
		Said::OnFocus,
		Some(hint),
		Some(lead),
	)
}

/// [`field_hinted`] also described by the sentence before it (by `lead`'s
/// id), such as "We sent a code to …", for a field focus lands in
/// first: what the page says before it is heard with it.
pub fn field_led(
	id: &str,
	label: &str,
	input: Element,
	error: Option<&str>,
	hint: Element,
	lead: &str,
) -> Element {
	field_with(id, label, input, error, Said::Alert, Some(hint), Some(lead))
}

/// [`field`] with a hint under it, such as what the value becomes: the
/// field is described by its error, then the hint.
pub fn field_hinted(
	id: &str,
	label: &str,
	input: Element,
	error: Option<&str>,
	hint: Element,
) -> Element {
	field_with(id, label, input, error, Said::Alert, Some(hint), None)
}

/// [`field_hinted`] checked as the person types: its problem is said
/// politely.
pub fn field_while_typing(
	id: &str,
	label: &str,
	input: Element,
	error: Option<&str>,
	hint: Element,
) -> Element {
	field_with(id, label, input, error, Said::AsTyped, Some(hint), None)
}

fn field_with(
	id: &str,
	label: &str,
	input: Element,
	error: Option<&str>,
	said: Said,
	hint: Option<Element>,
	lead: Option<&str>,
) -> Element {
	let error_id = format!("{id}-error");
	let hint_id = format!("{id}-hint");
	let label_id = format!("{id}-label");
	let described: Vec<String> = error
		.map(|_| error_id.clone())
		.into_iter()
		// `lead` may name several ids, space-separated, as the attribute does.
		.chain(
			lead.into_iter()
				.flat_map(str::split_whitespace)
				.map(str::to_owned),
		)
		.chain(hint.as_ref().map(|_| hint_id.clone()))
		.collect();
	// The label names the field, and in the browser it's the field's
	// `<label>`, so a tap on it puts the cursor in the field.
	let mut input = input
		.id(id)
		.test_id(id)
		.aria_labelled_by([label_id.clone()])
		.class(if error.is_some() {
			style::INPUT_ERROR
		} else {
			style::INPUT
		})
		.class("w-full");

	if error.is_some() {
		input = input.aria_invalid(true);
	}

	// Every field the console asks for is needed unless its label says
	// "(optional)", so a screen reader says which before anything is sent.
	if !label.ends_with("(optional)") {
		input = input.aria_required(true);
	}

	if !described.is_empty() {
		input = input.aria_described_by(described);
	}

	// A problem said as it's typed has its place before there's one to say;
	// one found on pressing is an alert.
	let problem = match said {
		Said::AsTyped => Some(problem_slot(error).id(error_id)),
		Said::Alert => error.map(|error| problem(error.to_owned()).id(error_id)),
		Said::OnFocus => error.map(|error| problem_described(error).id(error_id)),
	};

	// 2px more under the label than between the field and its words, so
	// the focus ring, 4px off the field, clears the label's descenders.
	View()
		.class("relative flex-col gap-1.5 w-full")
		.child(Text(label).id(label_id).class(style::FIELD_LABEL_ABOVE))
		.child(input)
		.children(problem)
		.children(hint.map(|hint| hint.id(hint_id)))
}

/// A field being edited with its buttons on one line under it, Save first,
/// at every width. The label and field take the row's full width, and the
/// error [`field`] puts under the field sits between it and the buttons.
pub fn field_with_buttons(field: Element, buttons: impl IntoIterator<Item = Element>) -> Element {
	// 12px between buttons, as the drop-ins' rows set them: a raised
	// button's 4px of room (`raised`) makes 16px beside its block, clear
	// of its ring.
	View().class("flex-col gap-3 w-full").child(field).child(
		View()
			.class("flex-row items-center gap-3")
			.children(buttons),
	)
}

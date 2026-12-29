//! `TurnCard`: every card has a back, the Workings, that says where its
//! numbers came from (`docs/agents/cloud-design.md` §1 and §5).
//!
//! The mint tab turns one card; `W` turns the focused one, `Shift+W` turns
//! every card, staggered 40ms apart, and `Esc` turns them all back. The face
//! that arrives opens from its middle outwards, a 150ms clip that reads as
//! the card turning; people who ask for reduced motion see the faces swap at
//! once, and so do native apps, where `Motion` shows elements at rest.

use std::collections::BTreeMap;
use std::time::Duration;

use leptoskit::prelude::*;
use leptoskit::reactive::use_context;

use crate::style;

/// How long the arriving face takes to open.
pub const TURN: Duration = Duration::from_millis(150);

/// How far apart cards turn when they all turn at once.
pub const TURN_ALL_STAGGER: Duration = Duration::from_millis(40);

/// Which cards are turned over. It's `Copy`, so handlers capture it freely.
#[derive(Clone, Copy, Debug)]
pub struct Turned {
	/// Whether `Shift+W` turned every card, and how many times every card has
	/// turned together, which replays the motion.
	all: RwSignal<(bool, u64)>,
	/// Cards turned one at a time since: whether each shows its back, and
	/// how many times it has turned.
	cards: RwSignal<BTreeMap<String, (bool, u64)>>,
	/// The card whose controls have focus, which `W` turns.
	focused: RwSignal<Option<String>>,
	/// Moves focus, once, onto the control of the face that arrives, when
	/// the card turned from a control that had focus.
	landing: FocusRequest,
}

impl Default for Turned {
	fn default() -> Self {
		Self::new()
	}
}

impl Turned {
	/// Every card on its front.
	#[must_use]
	pub fn new() -> Self {
		Self {
			all: RwSignal::new((false, 0)),
			cards: RwSignal::new(BTreeMap::new()),
			focused: RwSignal::new(None),
			landing: FocusRequest::new(),
		}
	}

	/// Whether card `id` shows its back.
	#[must_use]
	pub fn is_turned(&self, id: &str) -> bool {
		let all = self.all.get().0;
		self.cards
			.with(|cards| cards.get(id).map_or(all, |(back, _)| *back))
	}

	/// How many times card `id` has turned, which keys its motion. `0` until
	/// it first turns, so nothing moves when the page loads.
	#[must_use]
	pub fn turns(&self, id: &str) -> u64 {
		let together = self.all.get().1;
		together
			+ self
				.cards
				.with(|cards| cards.get(id).map_or(0, |(_, turns)| *turns))
	}

	/// Whether card `id` last turned on its own, rather than with every card.
	fn turned_alone(&self, id: &str) -> bool {
		self.cards.with(|cards| cards.contains_key(id))
	}

	/// Turns card `id` over, or back.
	pub fn turn(&self, id: &str) {
		let back = !self.is_turned_untracked(id);
		self.cards.update(|cards| {
			let turns = cards.get(id).map_or(0, |(_, turns)| *turns);
			cards.insert(id.to_owned(), (back, turns + 1));
		});
		self.focused.set(Some(id.to_owned()));
		self.landing.request();
	}

	fn is_turned_untracked(&self, id: &str) -> bool {
		let all = self.all.get_untracked().0;
		self.cards
			.with_untracked(|cards| cards.get(id).map_or(all, |(back, _)| *back))
	}

	/// Turns the focused card, as `W` does. Says whether a card had focus.
	pub fn turn_focused(&self) -> bool {
		match self.focused.get_untracked() {
			Some(id) => {
				self.turn(&id);
				true
			}
			None => false,
		}
	}

	/// Whether a control on one of the cards has focus, which `W` and
	/// `Shift+W` need.
	#[must_use]
	pub fn has_focus(&self) -> bool {
		self.focused.with_untracked(Option::is_some)
	}

	/// Turns every card over, as `Shift+W` does.
	pub fn turn_all(&self) {
		self.all.update(|(back, turns)| {
			*back = true;
			*turns += 1;
		});
		self.cards.set(BTreeMap::new());

		if self.has_focus() {
			self.landing.request();
		}
	}

	/// Turns every card back, as `Esc` does. Says whether any was turned.
	pub fn turn_back_all(&self) -> bool {
		let any = self.all.get_untracked().0
			|| self
				.cards
				.with_untracked(|cards| cards.values().any(|(back, _)| *back));

		if any {
			self.all.update(|(back, turns)| {
				*back = false;
				*turns += 1;
			});
			self.cards.set(BTreeMap::new());

			if self.has_focus() {
				self.landing.request();
			}
		}

		any
	}

	/// Notes that a control on card `id` has focus, or that none does.
	pub fn focus(&self, id: Option<&str>) {
		self.focused.set(id.map(str::to_owned));
	}

	/// Notes that a control on card `id` lost focus, so `W` turns nothing
	/// until a card's control has focus again.
	pub fn blur(&self, id: &str) {
		if self.is_focused(id) {
			self.focused.set(None);
		}
	}

	fn is_focused(&self, id: &str) -> bool {
		self.focused
			.with_untracked(|focused| focused.as_deref() == Some(id))
	}
}

/// The mint tab: the logo's mint piece and `Workings`, naming the card's
/// source for assistive technology.
pub fn mint_tab(drawer: &str, source: &str) -> Element {
	Pressable(format!("Workings: {source}"))
		.class(style::MINT_TAB)
		.class(style::PRESS)
		.test_id(format!("workings-tab:{drawer}"))
		.child(
			View()
				.class(style::MINT_TAB_FACE)
				.child(
					View()
						.class(style::MINT_PIECE)
						.aria_hidden(true)
						.test_id("mint-piece"),
				)
				.child(Text("Workings")),
		)
}

/// A card with a front and a back.
pub struct TurnCard {
	/// The card's ID: unique on the screen.
	pub id: String,
	/// The card's title, on both faces.
	pub title: String,
	/// Drawn before the title on the front, such as a project's logo.
	pub mark: Option<Element>,
	/// What the back is about, when the front's title says a state, such
	/// as "Not running yet": the back names the thing ("Workings:
	/// production") and says what it shows. `None` keeps the title and the
	/// usual sentence.
	pub about: Option<(String, String)>,
	/// The state the front's title says, such as "Down: its app failed":
	/// its icon is drawn before the title in the state's colour, as a
	/// status line's is, the words staying in ink.
	pub state: Option<super::Tone>,
	/// The title's heading level: 2, or 3 under a heading of the page's
	/// own, such as the project page's "Environments".
	pub level: u8,
	/// Where the title on the front goes, when the card stands for a page,
	/// such as a project's overview.
	pub href: Option<String>,
	/// Where the card's data comes from, such as `projects::projects`.
	pub source: String,
	/// Its place on the screen, which staggers turning every card.
	pub index: usize,
	/// The front's body.
	pub front: Vec<Element>,
	/// Whether the front's first part says what the card is for, such as
	/// an environment's purpose: it's set close under the title, as every
	/// card's head is (`style::CARD_HEAD`).
	pub lead: bool,
	/// The back's body: how the front's facts came about.
	pub back: Vec<Element>,
}

impl TurnCard {
	/// What the back is named for: [`Self::about`]'s name, or the title.
	fn subject(&self) -> &str {
		self.about.as_ref().map_or(&self.title, |(name, _)| name)
	}

	/// The card, on whichever face `turned` says.
	#[must_use]
	pub fn build(self, turned: Turned) -> Element {
		let id = self.id.clone();
		let back = turned.is_turned(&id);
		let turns = turned.turns(&id);
		// Focus follows the card whose control had it, onto the control on
		// the face that arrived, whether it turned alone or with every card.
		let take_focus = turns > 0 && turned.is_focused(&id);
		let face = if back {
			self.back_face(turned, take_focus)
		} else {
			self.front_face(turned, take_focus)
		};

		let face = if turns == 0 {
			face
		} else {
			let delay = if turned.turned_alone(&id) {
				Duration::ZERO
			} else {
				TURN_ALL_STAGGER.saturating_mul(u32::try_from(self.index).unwrap_or(u32::MAX))
			};

			face.motion(
				Motion::enter(Pose::new().clip(Inset::new(0.0, 0.5, 0.0, 0.5)))
					.duration(TURN)
					.delay(delay)
					.easing(Easing::Out)
					.key(turns),
			)
		};

		// The face fills its place, so cards side by side end level.
		View()
			.class("relative flex-col")
			.test_id(format!("card:{id}"))
			.child(face.class("flex-1"))
	}

	fn front_face(&self, turned: Turned, take_focus: bool) -> Element {
		let id = self.id.clone();
		let focus_id = self.id.clone();
		// Each card's tab names its card, so a screen of cards from one source
		// doesn't read as a row of identical buttons.
		let blur_id = self.id.clone();
		let tab = mint_tab(&self.id, &self.source)
			.accessibility_label(format!("Workings: {}", self.subject()))
			.aria_description("How this card is made, and the command that shows it")
			.on_press(move || turned.turn(&id))
			.on(NativeEventSlot::Focus, move |_| {
				turned.focus(Some(&focus_id));
				EventOutcome::Unhandled
			})
			.on(NativeEventSlot::Blur, move |_| {
				turned.blur(&blur_id);
				EventOutcome::Unhandled
			});
		let tab = if take_focus {
			tab.focus_on(turned.landing)
		} else {
			tab
		};

		let title = if self.state.is_some() && self.href.is_none() {
			super::state_heading(self.level, &self.title, style::CARD_TITLE)
		} else {
			Heading(self.level, self.title.clone()).class(style::CARD_TITLE)
		};

		let title = match &self.href {
			Some(href) => Pressable(self.title.clone())
				.href(href.clone())
				.class("min-h-11 -my-2 flex-col justify-center gap-px cursor-pointer")
				.class(style::PRESS)
				.child(title.class(style::LINK_HOVER).test_id("link-words"))
				.child(
					View()
						.class(style::LINK_LINE)
						.test_id("link-line")
						.aria_hidden(true),
				),
			None => title,
		};

		// A plain title takes its own width and the room left, and wraps;
		// the tab keeps to the top right beside it while both fit, and
		// below it, at the right, once they don't. A linked title keeps its
		// underline to its words, and the tab, if it must wrap, keeps to
		// the right.
		let title = if self.href.is_some() {
			title
		} else if let Some(tone) = self.state {
			// The icon keeps to the title's first line.
			super::state_title(tone, title)
		} else {
			// Its own width first: the tab drops under it only when the two
			// don't fit side by side, at any width, so a state is never
			// squeezed into a narrow column, and a short title keeps its tab.
			title.class("flex-auto min-w-0")
		};

		let says_state = self.state.is_some() && self.href.is_none();
		let header = View()
			.class(if says_state {
				style::TURN_HEADER_STATE
			} else {
				style::TURN_HEADER
			})
			// Under 360px a state title that can't sit beside the tab
			// takes the card's width under it (`style::WRAP`).
			.test_id(if says_state {
				"state-header"
			} else {
				"turn-header"
			})
			.child(match &self.mark {
				// The mark centred on the title's first line.
				Some(mark) => View()
					.class("flex-auto min-w-0 flex-row items-center gap-3")
					.child(mark.clone())
					.child(title.class("min-w-0 shrink")),
				None => title,
			})
			.child(tab.class("ml-auto"));

		let mut front = self.front.iter().cloned();
		let head = if self.lead {
			View()
				.class(style::CARD_HEAD)
				.child(header)
				.children(front.next())
		} else {
			header
		};

		View().class(style::CARD).child(head).children(front)
	}

	fn back_face(&self, turned: Turned, take_focus: bool) -> Element {
		let id = self.id.clone();
		let focus_id = self.id.clone();
		let back = Pressable(format!("Turn back: {}", self.subject()))
			.class(style::MINT_TAB)
			.class(style::PRESS)
			.test_id(format!("turn-back:{}", self.id))
			.on_press(move || turned.turn(&id))
			.on(NativeEventSlot::Focus, move |_| {
				turned.focus(Some(&focus_id));
				EventOutcome::Unhandled
			})
			.on(NativeEventSlot::Blur, {
				let id = self.id.clone();
				move |_| {
					turned.blur(&id);
					EventOutcome::Unhandled
				}
			})
			.child(
				View()
					.class(style::UNDERSIDE_TAB_FACE)
					.child(Text("Turn back")),
			);
		let back = if take_focus {
			back.focus_on(turned.landing)
		} else {
			back
		};

		let sentence = self.about.as_ref().map_or(
			"Where this card's facts come from, and the command that prints them in a terminal.",
			|(_, sentence)| sentence.as_str(),
		);

		View()
			.class(style::UNDERSIDE)
			.child(
				// The back's head is the front's: its title, and what it's
				// for close under it, so turning doesn't move the sentence.
				View()
					.class(style::CARD_HEAD)
					.child(
						// Where the title wraps, the mint piece and Turn back
						// keep to its first line, and a short name keeps together
						// on a line of its own rather than parting after
						// "Workings:".
						View()
							.class("flex-row items-start gap-2")
							.child(
								View()
									.class("h-[23px] flex-row items-center shrink-0")
									.aria_hidden(true)
									.child(View().class(style::MINT_PIECE)),
							)
							.child(
								Heading(
									self.level,
									format!("Workings: {}", together(self.subject())),
								)
								.class(style::UNDERSIDE_TITLE)
								.class("flex-1 min-w-0"),
							)
							.child(back),
					)
					.child(Text(sentence.to_owned()).class(style::UNDERSIDE_LEAD)),
			)
			.child(command_row(&self.source, turned, &self.id))
			.children(self.back.iter().cloned())
	}
}

/// The back's first fact: the command that shows the front in a terminal,
/// its label above it so the whole width is the command's, wrapping only
/// between words, with a Copy.
fn command_row(command: &str, turned: Turned, card: &str) -> Element {
	let focus_id = card.to_owned();
	let blur_id = card.to_owned();
	let copy = use_context::<crate::console::Console>().map(|console| {
		let copied = console.copied;
		let state = super::command_block::Copied::of(copied, command);
		(
			// Its name stays put: the status beside it says "Copied" once.
			Pressable(format!("Copy {}", super::command_block::verb(command)))
				.class(style::UNDERSIDE_COPY)
				.class(style::PRESS)
				.on_press({
					let text = command.to_owned();
					move || super::command_block::copy(&text, copied)
				})
				// A control on the card, so Escape here turns it back and focus
				// follows to the front's tab.
				.on(NativeEventSlot::Focus, move |_| {
					turned.focus(Some(&focus_id));
					EventOutcome::Unhandled
				})
				.on(NativeEventSlot::Blur, move |_| {
					turned.blur(&blur_id);
					EventOutcome::Unhandled
				})
				.child(
					View()
						.class(style::UNDERSIDE_COPY_FACE)
						.test_id("copy-face")
						.child(Text(state.label())),
				),
			super::command_block::copied_note(state, style::UNDERSIDE_COPY_NOTE),
		)
	});

	let (copy, note) = match copy {
		Some((copy, note)) => (Some(copy), Some(note)),
		None => (None, None),
	};

	// The command in its own well in the ink, as it is on paper, set a
	// little apart from the sentence above so its label reads as its own.
	// From a tablet up its label is in the facts' column, as theirs are; a
	// phone gives the command the whole width, under its label.
	View()
		.class("flex-col sm:flex-row sm:items-start gap-1.5 sm:gap-3 mt-1")
		.child(
			Text("Command")
				.class(style::UNDERSIDE_LABEL)
				.class("sm:w-24 shrink-0 sm:pt-2"),
		)
		.child(
			// A refusal is said under the well, never in its row.
			View()
				.class("flex-col gap-1 sm:flex-1 sm:min-w-0")
				.child(
					View()
						.class(style::UNDERSIDE_COMMAND_LINE)
						.test_id("underside-command")
						.child(
							View()
								.class(style::COMMAND_WORDS)
								.child(
									super::command_block::prompt(style::UNDERSIDE_QUIET)
										.class("self-start"),
								)
								.child(super::command_block::words_in(
									command,
									style::UNDERSIDE_INK,
									style::UNDERSIDE_QUIET,
								)),
						)
						.children(copy),
				)
				.children(note),
		)
}

/// A short name held on one line ("Not running yet"), so a wrapped
/// "Workings: …" parts after its colon, never inside the name; a long one,
/// such as a project's, wraps as it must.
fn together(title: &str) -> String {
	if title.chars().count() <= 16 {
		title.replace(' ', "\u{a0}")
	} else {
		title.to_owned()
	}
}

/// A fact on the back of a card, in words: a date, a state, a list.
pub fn fact(label: &str, value: &str) -> Element {
	fact_row(label, Text(value.to_owned()).class(style::UNDERSIDE_TEXT))
}

/// A fact that is a code, a name or a figure, in mono as the terminal
/// writes it, at the words' size, as on the front.
pub fn fact_code(label: &str, value: &str) -> Element {
	fact_row(label, Text(value.to_owned()).class(style::UNDERSIDE_DATA))
}

/// A label in a fixed column, so every value on a back starts at one edge,
/// the edge the Scale card's values start at on a phone, and the value,
/// which wraps within its own column. The label sits on the value's first
/// baseline (`[data-testid=pair]` in `style::document_css`).
fn fact_row(label: &str, value: Element) -> Element {
	View()
		.class("flex-row items-start gap-3")
		.test_id("pair")
		.child(
			Text(label.to_owned())
				.class(style::UNDERSIDE_LABEL)
				.class("w-24 shrink-0"),
		)
		.child(value.class("flex-1 min-w-0"))
}

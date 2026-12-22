//! The pieces every screen is built from: cards, buttons, the mint tab,
//! margin notes, status words, meters, code blocks, and empty states.
//!
//! Interactive pieces carry a `data-testid` the admin's script reads
//! (`workings-tab:<card>`, `note-dismiss:<id>`, `action:<kind>`), so the
//! server renders the whole page and the script only adds behaviour.

use leptoskit::native::Color;
use leptoskit::native::FocusRequest;
use leptoskit::native::ScrollAlign;
use leptoskit::native::TextSpan;
use leptoskit::prelude::*;
use serde::Deserialize;
use serde::Serialize;

use crate::style;

/// A state word's tone, always shown with an icon and a word.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub enum Tone {
	/// ✓ Healthy, Succeeded, Create.
	Good,
	/// ! Degraded, Waiting, Update.
	Warn,
	/// ✕ Failed, Blocked, Delete, Replace.
	Bad,
	/// • Running, No change, Not checked.
	Info,
}

impl Tone {
	fn icon(self) -> &'static str {
		match self {
			Self::Good => "✓",
			Self::Warn => "!",
			Self::Bad => "✕",
			Self::Info => "•",
		}
	}

	/// The text colour class for this tone.
	#[must_use]
	pub fn text(self) -> &'static str {
		match self {
			Self::Good => "text-[var(--admin-good)]",
			Self::Warn => "text-[var(--admin-warn)]",
			Self::Bad => "text-[var(--admin-bad)]",
			Self::Info => "text-[var(--admin-info)]",
		}
	}
}

/// A state word with its icon: `✓ Healthy`.
pub fn status_word(tone: Tone, word: impl Into<String>) -> Element {
	Text(format!("{} {}", tone.icon(), word.into()))
		.class("text-[15px] font-semibold")
		.class(tone.text())
}

/// A card with a title row and an optional mint tab.
pub fn card(title: impl Into<String>) -> Card {
	Card {
		title: title.into(),
		aside: None,
		workings: None,
		station: None,
		test_id: None,
		body: Vec::new(),
	}
}

/// A card being built: a title row, then its body.
pub struct Card {
	title: String,
	aside: Option<String>,
	workings: Option<(String, String)>,
	/// The station the mint tab opens the drawer at.
	station: Option<String>,
	test_id: Option<String>,
	body: Vec<Element>,
}

impl Card {
	/// A muted note beside the title, such as a period: `last 24 h`.
	#[must_use]
	pub fn aside(mut self, aside: impl Into<String>) -> Self {
		self.aside = Some(aside.into());
		self
	}

	/// Gives the card a mint tab that opens Workings drawer `drawer`,
	/// labelled with `source` in Workings mode.
	#[must_use]
	pub fn workings(mut self, drawer: impl Into<String>, source: impl Into<String>) -> Self {
		self.workings = Some((drawer.into(), source.into()));
		self
	}

	/// Gives the card a mint tab that opens Workings drawer `drawer` at
	/// `station`, labelled with `source` in Workings mode.
	#[must_use]
	pub fn station(
		mut self,
		drawer: impl Into<String>,
		station: impl Into<String>,
		source: impl Into<String>,
	) -> Self {
		self.workings = Some((drawer.into(), source.into()));
		self.station = Some(station.into());
		self
	}

	/// The card's test identifier.
	#[must_use]
	pub fn test_id(mut self, id: impl Into<String>) -> Self {
		self.test_id = Some(id.into());
		self
	}

	/// Adds content under the title row.
	#[must_use]
	pub fn child(mut self, child: Element) -> Self {
		self.body.push(child);
		self
	}

	/// Adds several children.
	#[must_use]
	pub fn children(mut self, children: impl IntoIterator<Item = Element>) -> Self {
		self.body.extend(children);
		self
	}

	/// The finished card.
	#[must_use]
	pub fn build(self) -> Element {
		let mut header = View().class(style::CARD_HEADER).child(
			Heading(3, self.title)
				.class(style::CARD_TITLE)
				.class("max-w-full"),
		);

		if let Some(aside) = self.aside {
			header = header.child(Text(aside).class(style::LABEL));
		}

		if let Some((drawer, source)) = &self.workings {
			header = header
				.child(View().class("grow"))
				.child(match &self.station {
					Some(station) => station_tab(drawer, station, source),
					None => mint_tab(drawer, source),
				});
		}

		let open = self.workings.as_ref().is_some_and(|(drawer, _)| {
			crate::workings::Workings::current().is_some_and(|workings| match &self.station {
				Some(station) => workings.is_open_at(drawer, station),
				None => workings.is_open(drawer),
			})
		});
		let mut card = View()
			.class(if open { style::CARD_OPEN } else { style::CARD })
			.child(header)
			.children(self.body);

		if let Some((drawer, _)) = self.workings.filter(|_| self.station.is_none()) {
			card = card.test_id(format!("card:{drawer}"));
		}

		if let Some(id) = self.test_id {
			card = card.test_id(id);
		}

		card
	}
}

/// The mint tab: the logo's mint piece and `Workings`, with the card's
/// source beside it in Workings mode.
pub fn mint_tab(drawer: &str, source: &str) -> Element {
	if let Some(workings) = crate::workings::Workings::current() {
		let open = workings.is_open(drawer);
		let mode = workings.mode.get();
		let here = FocusRequest::new();
		workings.register_tab(drawer, here);
		let id = drawer.to_owned();

		return Pressable(format!("Show workings: {source}"))
			.class(match (open, mode) {
				(true, _) => style::MINT_TAB_OPEN,
				(false, true) => style::MINT_TAB,
				(false, false) => style::MINT_TAB_QUIET,
			})
			.aria_expanded(open)
			.test_id(format!("workings-tab:{drawer}"))
			.focus_on(here)
			.on_press(move || workings.toggle(&id, Some(here)))
			.child(
				View()
					.class(if open {
						style::MINT_PIECE_OPEN
					} else {
						style::MINT_PIECE
					})
					.test_id("mint-piece"),
			)
			.child(Text("Workings"))
			.children(mode.then(|| {
				Text(source)
					.class(if open {
						style::MINT_SOURCE_OPEN
					} else {
						style::MINT_SOURCE
					})
					.test_id("mint-source")
			}));
	}

	Pressable(format!("Show workings: {source}"))
		.class(style::MINT_TAB)
		.test_id(format!("workings-tab:{drawer}"))
		.child(View().class(style::MINT_PIECE).test_id("mint-piece"))
		.child(Text("Workings"))
		.child(
			Text(source)
				.class(style::MINT_SOURCE)
				.test_id("mint-source"),
		)
}

/// A mint tab that opens drawer `drawer` at one of its stations:
/// `workings-tab:<drawer>:<station>`.
pub fn station_tab(drawer: &str, station: &str, source: &str) -> Element {
	let id = format!("workings-tab:{drawer}:{}", station.to_lowercase());
	let label = format!("Show workings: {station}, {source}");

	if let Some(workings) = crate::workings::Workings::current() {
		let open = workings.is_open_at(drawer, station);
		let mode = workings.mode.get();
		let here = FocusRequest::new();
		let (drawer, station) = (drawer.to_owned(), station.to_owned());

		return Pressable(label)
			.class(match (open, mode) {
				(true, _) => style::MINT_TAB_OPEN,
				(false, true) => style::MINT_TAB,
				(false, false) => style::MINT_TAB_QUIET,
			})
			.aria_expanded(open)
			.test_id(id)
			.focus_on(here)
			.on_press(move || workings.toggle_station_of(&drawer, &station, Some(here)))
			.child(
				View()
					.class(if open {
						style::MINT_PIECE_OPEN
					} else {
						style::MINT_PIECE
					})
					.test_id("mint-piece"),
			)
			.child(Text("Workings"))
			.children(mode.then(|| {
				Text(source.to_owned())
					.class(if open {
						style::MINT_SOURCE_OPEN
					} else {
						style::MINT_SOURCE
					})
					.test_id("mint-source")
			}));
	}

	Pressable(label)
		.class(style::MINT_TAB)
		.test_id(id)
		.child(View().class(style::MINT_PIECE).test_id("mint-piece"))
		.child(Text("Workings"))
		.child(
			Text(source.to_owned())
				.class(style::MINT_SOURCE)
				.test_id("mint-source"),
		)
}

/// What a button looks like.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
	/// Sun in an ink frame, on an offset block of ink.
	Primary,
	/// Surface in the action pen.
	Secondary,
	/// Text only.
	Quiet,
	/// Bad text and border.
	Danger,
}

impl Kind {
	pub fn class_name(self) -> &'static str {
		match self {
			Self::Primary => style::BUTTON_PRIMARY,
			Self::Secondary => style::BUTTON_SECONDARY,
			Self::Quiet => style::BUTTON_QUIET,
			Self::Danger => style::BUTTON_DANGER,
		}
	}
}

/// A link that looks like a button.
pub fn link_button(kind: Kind, label: &str, href: impl Into<String>) -> Element {
	let link = Pressable(label)
		.href(href)
		.class(kind.class_name())
		.child(Text(label));

	if kind == Kind::Primary {
		raised(link)
	} else {
		link
	}
}

/// A plain text link.
pub fn link(label: impl Into<String>, href: impl Into<String>) -> Element {
	let label = label.into();
	Pressable(label.clone())
		.href(href)
		.class("cursor-pointer")
		.child(Text(label).class("text-[15px] font-semibold text-[var(--admin-mint-text)]"))
}

/// Puts a control on the brand's hard offset block, the elevation that
/// replaces shadows.
pub fn raised(control: Element) -> Element {
	View()
		.class("relative self-start")
		.child(View().class(style::BUTTON_PRIMARY_BLOCK).aria_hidden(true))
		.child(control)
}

/// The margin notes dismissed on this page, on a page this crate runs.
#[derive(Clone, Copy, Debug)]
pub struct Notes(RwSignal<Vec<String>>);

impl Notes {
	#[must_use]
	pub fn new() -> Self {
		Self(RwSignal::new(Vec::new()))
	}

	fn current() -> Option<Self> {
		leptoskit_reactive::use_context::<Self>()
	}

	fn dismissed(self, id: &str) -> bool {
		self.0
			.with(|dismissed| dismissed.iter().any(|known| known == id))
	}

	/// Hides note `id` and tells the admin not to show it again.
	fn dismiss(self, id: &str) {
		self.0.update(|dismissed| dismissed.push(id.to_owned()));
		crate::shell::preference(
			&serde_json::json!({ "kind": "dismiss_note", "note": id }).to_string(),
		);
	}
}

impl Default for Notes {
	fn default() -> Self {
		Self::new()
	}
}

/// A margin note in the drawn face, with "Got it".
pub fn margin_note(id: &str, text: impl Into<String>) -> Element {
	let notes = Notes::current();
	let mut dismiss = Button("Got it")
		.class(
			"text-[13px] font-semibold text-[var(--admin-mint-text)] cursor-pointer hover:opacity-70",
		)
		.test_id(format!("note-dismiss:{id}"));

	if let Some(notes) = notes {
		let note = id.to_owned();
		dismiss = dismiss.on_press(move || notes.dismiss(&note));
	}

	View()
		.class(style::NOTE)
		.class(if notes.is_some_and(|notes| notes.dismissed(id)) {
			"hidden"
		} else {
			""
		})
		.test_id(format!("note:{id}"))
		.child(Text(text.into()).class(style::NOTE_TEXT))
		.child(dismiss)
}

/// The environment pill: the one place coral fills outside data.
pub fn env_pill(environment: crate::Environment) -> Element {
	let (label, class) = match environment {
		crate::Environment::Production => (
			"production",
			"bg-[var(--admin-ember-fill)] text-[var(--admin-on-ember)] border \
			 border-[var(--admin-ember-fill)]",
		),
		crate::Environment::Staging => (
			"staging",
			"border border-[var(--admin-ember-text)] text-[var(--admin-ember-text)]",
		),
		crate::Environment::Development => (
			"development",
			"border border-[var(--admin-ink-3)] bg-[var(--admin-sunken)] \
				 text-[var(--admin-ink-2)]",
		),
	};

	Text(label)
		.class("rounded-full px-2.5 py-0.5 text-[13px] font-semibold max-sm:px-1.5")
		.class(class)
		.test_id("env-pill")
}

/// The outlined word beside the environment pill when infrastructure runs
/// against a stand-in cloud: never filled, so it reads as a note
/// about the pill rather than a second environment.
pub fn simulated_word() -> Element {
	Text("Simulated")
		.class(
			"rounded-full border border-[var(--admin-ink-3)] px-2.5 py-0.5 text-[13px] font-semibold \
			 text-[var(--admin-ink-2)] max-sm:px-1.5",
		)
		.aria_description(
			"Plans and applies run against a stand-in cloud; no provider is contacted.",
		)
		.test_id("simulated")
}

/// A horizontal meter: used in ink, a threshold tick at 80%, used and
/// total as text. Past the threshold the text gains `!` and turns warn.
pub fn meter(label: &str, used: f64, total: f64, used_text: &str) -> Element {
	let fraction = if total > 0.0 {
		(used / total).clamp(0.0, 1.0)
	} else {
		0.0
	};

	let over = fraction >= 0.8;
	let value = if over {
		Text(format!("! {used_text}"))
			.class("text-[15px] font-semibold tabular-nums text-[var(--admin-warn)]")
	} else {
		Text(used_text.to_owned()).class("text-[15px] tabular-nums text-[var(--admin-ink)]")
	};

	View()
		.class("flex-col gap-1.5")
		.child(
			View()
				.class("flex-row items-end justify-between gap-3")
				.child(Text(label.to_owned()).class(style::SECONDARY))
				.child(value),
		)
		.child(bar(fraction, Some(0.8)))
}

/// A bar in `--admin-sunken` with the used part in ink.
pub fn bar(fraction: f64, threshold: Option<f64>) -> Element {
	let percent = (fraction.clamp(0.0, 1.0) * 1000.0).round() / 10.0;
	let mut track = View()
		.class("relative h-2.5 w-full rounded-full bg-[var(--admin-sunken)] overflow-hidden")
		.aria_hidden(true)
		.child(
			View()
				.class("absolute inset-y-0 left-0 rounded-full bg-[var(--admin-ink)]")
				.class(format!("w-[{percent}%]")),
		);

	if let Some(threshold) = threshold {
		let at = (threshold * 1000.0).round() / 10.0;
		track = track.child(
			View()
				.class("absolute inset-y-0 w-0.5 bg-[var(--admin-ink-3)]")
				.class(format!("left-[{at}%]")),
		);
	}

	track
}

/// One line of a code block.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Line {
	/// The line's text, without a trailing newline.
	pub text: String,
	/// How the line stands out.
	pub mark: Mark,
	/// The configuration key this line declares, for linked highlighting.
	pub key: Option<String>,
	/// Whether the last builder change changed this line. Only the browser
	/// marks it, comparing a page with the one it replaced.
	#[serde(default, skip_serializing_if = "std::ops::Not::not")]
	pub changed: bool,
}

/// How a code line stands out.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mark {
	/// An ordinary line.
	Plain,
	/// A line a change adds.
	Added,
	/// A line a change removes.
	Removed,
}

impl Line {
	/// An ordinary line.
	pub fn plain(text: impl Into<String>) -> Self {
		Self {
			text: text.into(),
			mark: Mark::Plain,
			key: None,
			changed: false,
		}
	}

	/// A marked line.
	pub fn marked(text: impl Into<String>, mark: Mark) -> Self {
		Self {
			text: text.into(),
			mark,
			key: None,
			changed: false,
		}
	}

	/// The configuration key this line declares.
	#[must_use]
	pub fn key(mut self, key: impl Into<String>) -> Self {
		self.key = Some(key.into());
		self
	}
}

/// The syntax colours on the ink underside: the night palette's pen, sun,
/// coral, quiet, ink, good and bad.
const KEY: Color = Color::rgba(0xa9, 0xb4, 0xff, 0xff);
const STRING: Color = Color::rgba(0xfa, 0xdb, 0x2c, 0xff);
const NUMBER: Color = Color::rgba(0xff, 0x8c, 0x70, 0xff);
const COMMENT: Color = Color::rgba(0xbc, 0xb1, 0xd3, 0xff);
const PLAIN: Color = Color::rgba(0xff, 0xff, 0xff, 0xff);
const ADDED: Color = Color::rgba(0x4a, 0xd4, 0x96, 0xff);
const REMOVED: Color = Color::rgba(0xf7, 0x85, 0x7d, 0xff);

/// Colours one line of TOML, JSON, or a shell command: section headers and
/// keys, strings, numbers, and comments.
fn highlight(text: &str, mark: Mark) -> Vec<TextSpan> {
	let mut spans = Vec::new();

	let (prefix, rest) = match mark {
		Mark::Added => ("+", text.strip_prefix('+').unwrap_or(text)),
		Mark::Removed => ("-", text.strip_prefix('-').unwrap_or(text)),
		Mark::Plain => ("", text),
	};

	if !prefix.is_empty() {
		spans.push(TextSpan::new(prefix).color(if mark == Mark::Added { ADDED } else { REMOVED }));
	}

	let trimmed = rest.trim_start();

	if trimmed.starts_with('#') {
		spans.push(TextSpan::new(rest).color(COMMENT));

		return spans;
	}

	if trimmed.starts_with('[') && trimmed.ends_with(']') {
		spans.push(TextSpan::new(rest).color(KEY));

		return spans;
	}

	let mut word = String::new();
	let mut in_string = false;
	let flush = |word: &mut String, spans: &mut Vec<TextSpan>, color: Color| {
		if !word.is_empty() {
			spans.push(TextSpan::new(std::mem::take(word)).color(color));
		}
	};

	for character in rest.chars() {
		if in_string {
			word.push(character);

			if character == '"' {
				in_string = false;
				flush(&mut word, &mut spans, STRING);
			}

			continue;
		}

		if character == '"' {
			let color = classify(&word);
			flush(&mut word, &mut spans, color);
			word.push(character);
			in_string = true;
			continue;
		}

		if matches!(character, '=' | ':' | ',' | '{' | '}' | '[' | ']' | ' ') {
			let color = classify(&word);
			flush(&mut word, &mut spans, color);
			spans.push(TextSpan::new(character.to_string()).color(PLAIN));
			continue;
		}

		word.push(character);
	}

	let color = if in_string { STRING } else { classify(&word) };
	flush(&mut word, &mut spans, color);
	spans
}

fn classify(word: &str) -> Color {
	if word.parse::<f64>().is_ok() || matches!(word, "true" | "false") {
		NUMBER
	} else if word.is_empty() {
		PLAIN
	} else {
		KEY
	}
}

/// A code block on the ink underside: line numbers, the change marks, a
/// per-line wash, and **Copy**. `copy_as` names what Copy gives, such as
/// `TOML`.
pub fn code_block(lines: &[Line], copy_as: &str) -> Element {
	let text = crate::workings::text_of(lines);
	// Copy sits in its own row above the code, so it never covers a line's
	// end at any width; the stylesheet pins the row while the code scrolls
	// sideways.
	let head = View()
		.class("flex-row items-center justify-between gap-3 pb-1.5 pl-3 pr-1.5 -mt-1")
		.test_id("code-head")
		// The language, when it is one; plain text needs no label.
		.child(
			Text(if copy_as == "text" { "" } else { copy_as })
				.class("font-[var(--admin-font-mono)] text-[12px] text-[var(--admin-on-underside-3)]")
				.aria_hidden(true),
		)
		.child(copy_button(
			Button(copied_label(&text))
				.aria_label(format!("Copy as {copy_as}"))
				.class(
					"rounded-md border-[1.5px] border-[var(--admin-on-underside-3)] \
					 bg-[var(--admin-underside-line)] px-2 py-0.5 text-[13px] text-[var(--admin-on-underside-2)] cursor-pointer hover:text-[var(--admin-on-underside)]",
				)
				.test_id("copy"),
			text,
		));
	let mut block = View().class(style::CODE_BLOCK).test_id("code").child(head);
	let workings = crate::workings::Workings::current();
	// The first line a plan row linked scrolls into view, and so does the
	// changed line the drawer names.
	let mut revealed = false;
	let mut revealed_change = false;

	for (index, line) in lines.iter().enumerate() {
		let wash = match line.mark {
			Mark::Added => "bg-[var(--admin-underside-good)]/15",
			Mark::Removed => "bg-[var(--admin-underside-bad)]/15",

			Mark::Plain if line.changed => "bg-[var(--admin-mint)]/15",
			Mark::Plain => "",
		};

		let mut row = View()
			.class("flex-row gap-3 px-3")
			.class(wash)
			.test_id(match &line.key {
				Some(key) => format!("code-line:{key}"),
				None => "code-line".to_owned(),
			})
			.child(
				Text((index + 1).to_string())
					.class(
						"w-5 shrink-0 text-end font-[var(--admin-font-mono)] text-[12px] \
						 leading-relaxed text-[var(--admin-on-underside-3)] tabular-nums",
					)
					.aria_hidden(true),
			)
			.child(
				Text("")
					.spans(highlight(&line.text, line.mark))
					.class(
						"min-w-0 flex-1 font-[var(--admin-font-mono)] text-[13px] \
						 leading-relaxed text-[var(--admin-on-underside)]",
					)
					.test_id("code-text"),
			);

		if let Some(workings) = workings
			&& let Some(key) = &line.key
			&& workings.is_linked(key)
		{
			row = row.class(style::LINKED);

			if !revealed {
				revealed = true;
				row = row.reveal_on(workings.reveal(), ScrollAlign::Center);
			}
		}

		if line.mark != Mark::Plain {
			row = row.aria_description(if line.mark == Mark::Added {
				"added"
			} else {
				"removed"
			});
		} else if line.changed {
			row = row.aria_description("changed");

			if let Some(workings) = workings
				&& !revealed_change
				&& workings.is_change_target(&line.text)
			{
				revealed_change = true;
				row = row.reveal_on(workings.change_reveal(), ScrollAlign::Nearest);
			}
		}

		block = block.child(row);
	}

	block
}

/// A code block on paper, for code a page asks you to add.
pub fn paper_code(text: &str, copy_as: &str) -> Element {
	let mut block = View().class(style::CODE_BLOCK_PAPER).test_id("code");

	for line in text.lines() {
		block = block.child(
			View().class("flex-row px-3").test_id("code-line").child(
				Text(line.to_owned())
					.class(
						"min-w-0 flex-1 font-[var(--admin-font-mono)] text-[13px] \
						 leading-relaxed text-[var(--admin-ink)]",
					)
					.test_id("code-text"),
			),
		);
	}

	block.child(copy_button(
		Button(copied_label(text))
			.aria_label(format!("Copy as {copy_as}"))
			.class(
				"absolute right-1.5 top-1.5 rounded-md border-[1.5px] \
				 border-[var(--admin-control-line)] bg-[var(--admin-surface)] px-2 py-0.5 \
				 text-[13px] text-[var(--admin-ink-2)] cursor-pointer \
				 hover:text-[var(--admin-ink)]",
			)
			.test_id("copy"),
		text.to_owned(),
	))
}

/// "Copied" for a moment after `text` was copied, otherwise "Copy".
fn copied_label(text: &str) -> &'static str {
	if crate::workings::Workings::current().is_some_and(|workings| workings.copied(text)) {
		"Copied"
	} else {
		"Copy"
	}
}

/// `button` copies `text` when pressed, on a page this crate runs.
fn copy_button(button: Element, text: String) -> Element {
	match crate::workings::Workings::current() {
		Some(workings) => button.on_press(move || workings.copy(text.clone(), None)),
		None => button,
	}
}

/// A sentence whose `backticked` commands are set apart, the way the
/// confirm sheet shows them. A run of text can't name a face, so a command
/// is bold, which `shell::stylesheet` sets in the mono face.
pub fn prose(text: &str) -> Element {
	Text("").spans(text.split('`').enumerate().map(|(index, part)| {
		if index.is_multiple_of(2) {
			TextSpan::new(part)
		} else {
			TextSpan::new(part).weight(leptoskit::native::FontWeight::Bold)
		}
	}))
}

/// Inline code on paper.
pub fn code(text: impl Into<String>) -> Element {
	Text(text.into()).class(style::CODE)
}

/// A label and a value stacked, as the "Now serving" strip shows them.
pub fn fact(label: &str, value: Element) -> Element {
	View()
		.class("flex-col gap-1 min-w-0")
		.child(Text(label.to_owned()).class(style::MUTED))
		.child(value)
}

/// A tab row; the selected tab has an ink underline.
pub fn tabs(items: &[(String, String, Option<String>)], selected: usize) -> Element {
	let mut row = View()
		.class("flex-row flex-wrap gap-1 border-b border-[var(--admin-line)] overflow-hidden")
		.role(leptoskit::native::Role::Navigation)
		.aria_label("Project sections");

	for (index, (label, href, badge)) in items.iter().enumerate() {
		let on = index == selected;
		let mut content = View()
			.class("flex-row items-center gap-1.5 px-3 py-2 border-b-2")
			.class(if on {
				"border-[var(--admin-ink)]"
			} else {
				"border-transparent"
			})
			.child(Text(label.clone()).class(if on {
				"text-[15px] font-semibold text-[var(--admin-ink)]"
			} else {
				"text-[15px] font-semibold text-[var(--admin-ink-3)]"
			}));

		if let Some(badge) = badge {
			content = content.child(Text(badge.clone()).class(
				"rounded-full border border-[var(--admin-line-strong)] px-1.5 text-[13px] \
				 font-semibold tabular-nums text-[var(--admin-ink-2)]",
			));
		}

		let mut tab = Pressable(label.clone())
			.href(href.clone())
			.class("cursor-pointer hover:bg-[var(--admin-sunken)] rounded-lg")
			.child(content);

		if on {
			tab = tab.aria_current(leptoskit::native::Current::Page);
		}

		row = row.child(tab);
	}

	row
}

/// A teaching empty state: what's missing, the code that fills it, and
/// what to do next.
pub fn empty_state(
	title: &str,
	explanation: &str,
	code_text: Option<(&str, &str)>,
	footnote: &str,
) -> Element {
	let mut body = View()
		.class(style::CARD)
		.class("gap-4")
		.test_id("empty-state")
		.child(
			View()
				.class("flex-row items-center gap-2")
				.child(
					View()
						.class("h-2.5 w-2.5 rounded-full bg-[var(--admin-ink-3)] animate-pulse")
						.aria_hidden(true),
				)
				.child(Heading(2, title.to_owned()).class(style::CARD_TITLE)),
		)
		.child(Text(explanation.to_owned()).class(style::SECONDARY));

	if let Some((code, copy_as)) = code_text {
		body = body.child(paper_code(code, copy_as));
	}

	body.child(Text(footnote.to_owned()).class(style::MUTED))
}

/// A page heading: the title, a line under it, and actions on the right.
pub fn header(title: &str, subtitle: &str, actions: Vec<Element>) -> Element {
	View()
		.class("flex-row flex-wrap items-start justify-between gap-4")
		.child(
			// Views don't shrink unless told: a floor of 16rem lets the
			// title wrap, and pushes the actions underneath on a phone.
			View()
				.class("min-w-[16rem] flex-1 flex-col gap-1")
				.child(Heading(1, title.to_owned()).class(style::PAGE_TITLE))
				.child(Text(subtitle.to_owned()).class(style::SECONDARY)),
		)
		.child(
			View()
				.class("flex-row flex-wrap items-center gap-2")
				.children(actions),
		)
}

/// The `struct` badge on an event a Rust type sends.
pub fn struct_badge() -> Element {
	Text("struct").class(
		"rounded-full border border-[var(--admin-mint-text)] px-1.5 text-[13px] \
		 leading-4 text-[var(--admin-mint-text)]",
	)
}

/// Two letters for an avatar: `AL` for `ada.lovelace@…`.
#[must_use]
pub fn initials(name: &str) -> String {
	let name = name.split('@').next().unwrap_or(name);
	let mut letters: String = name
		.split(['.', '_', '-', ' '])
		.filter_map(|part| part.chars().next().filter(char::is_ascii_alphabetic))
		.take(2)
		.collect();

	if letters.is_empty() {
		letters.push('?');
	}

	letters.to_uppercase()
}

/// A person's initials in a circle; `size` sets its box and type.
pub fn avatar(name: &str, size: &str) -> Element {
	Text(initials(name))
		.class(
			"shrink-0 rounded-full bg-[var(--admin-sunken)] text-center font-semibold \
			 text-[var(--admin-ink)]",
		)
		.class(size)
		.aria_hidden(true)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn highlighting_keeps_the_text() {
		for (text, mark) in [
			("[infra]", Mark::Plain),
			("name = \"notes-production\"", Mark::Plain),
			("+instances = 2", Mark::Added),
			("-instances = 1", Mark::Removed),
			("\"count\": 2,", Mark::Plain),
			("# a comment", Mark::Plain),
		] {
			let joined: String = highlight(text, mark)
				.iter()
				.map(|span| span.text.as_str())
				.collect();
			assert_eq!(joined, text);
		}
	}
}

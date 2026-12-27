//! `CommandBlock`: commands to paste into a terminal, with a copy button.

use leptoskit::native::Live;
use leptoskit::prelude::*;

use crate::style;

/// How long the button says "Copied" before it says "Copy" again.
pub const COPIED_FOR: std::time::Duration = std::time::Duration::from_secs(2);

/// Marks a copy the browser refused, in the shared `copied` signal: the
/// signal holds this, then the text that wasn't copied.
const REFUSED: char = '\u{1}';

/// What a Copy button says of its text: nothing yet, copied, or that the
/// browser refused the clipboard (a cloud served over plain http, or a
/// denied permission).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Copied {
	/// Not copied lately.
	Not,
	/// Copied.
	Done,
	/// The browser wouldn't copy it.
	Refused,
}

impl Copied {
	/// What `copied` says of `text`.
	pub(crate) fn of(copied: RwSignal<Option<String>>, text: &str) -> Self {
		copied.with(|copied| match copied.as_deref() {
			Some(last) if last == text => Self::Done,
			Some(last) if last.strip_prefix(REFUSED) == Some(text) => Self::Refused,
			_ => Self::Not,
		})
	}

	/// The button's words. Refused, it says "Copy" again, as it can be
	/// pressed again: the line under the command says what happened and
	/// what to do, so the button never grows past "Copied".
	pub(crate) fn label(self) -> &'static str {
		match self {
			Self::Not | Self::Refused => "Copy",
			Self::Done => "Copied",
		}
	}
}

/// Commands on paper, each on its own line after a `$`, and one button that
/// copies them all. After a copy the button says "Copied" for two seconds,
/// and a screen reader hears it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandBlock {
	/// The commands, one per line.
	pub commands: Vec<String>,
}

impl CommandBlock {
	/// One command.
	#[must_use]
	pub fn one(command: impl Into<String>) -> Self {
		Self {
			commands: vec![command.into()],
		}
	}

	/// What the button copies.
	#[must_use]
	pub fn text(&self) -> String {
		self.commands.join("\n")
	}

	/// The block. `copied` holds what was copied last, while that's recent:
	/// one signal serves every block on the screen.
	#[must_use]
	pub fn build(&self, copied: RwSignal<Option<String>>) -> Element {
		let text = self.text();
		let state = Copied::of(copied, &text);
		let lines = self.commands.iter().map(|command| {
			View()
				.class("flex-row gap-2 px-3")
				.child(prompt(style::COMMAND_QUIET))
				.child(words(command))
		});
		let names: Vec<String> = self.commands.iter().map(|command| verb(command)).collect();

		// A title strip holds Copy, so it never sits over a command, however
		// narrow the block, and long commands wrap under it. Copy's 44px
		// target reaches past the strip rather than making it taller.
		// A group named "Terminal", so a screen reader hears where the
		// commands begin rather than "Terminal" run on from the sentence
		// before it.
		View()
			.class(style::CODE_BLOCK_PAPER)
			.class("w-full flex-col gap-2 pt-2")
			.role(leptoskit::native::Role::Group)
			.accessibility_label("Terminal")
			.test_id("command-block")
			.child(
				View()
					.class("flex-row items-center gap-2 pl-3 pr-0")
					.child(
						Text("Terminal")
							.class(style::LABEL)
							.class("grow")
							.aria_hidden(true),
					)
					.child(
						// Its name stays put: the status under the block says
						// "Copied" once.
						Pressable(format!("Copy {}", and_list(&names)))
							.class(style::COPY_BUTTON)
							.class(style::PRESS)
							.class("-my-2")
							.test_id("copy-commands")
							.on_press({
								let text = text.clone();
								move || copy(&text, copied)
							})
							.child(
								View()
									.class(style::COPY_FACE)
									.test_id("copy-face")
									.child(Text(state.label())),
							),
					),
			)
			.child(View().class(style::RULE_ACROSS).aria_hidden(true))
			.child(View().class("flex-col gap-1").children(lines))
			.child(copied_note(state, style::COPY_NOTE).class("pb-2"))
	}
}

/// One command in a line of prose: its words on the paper tint, and a
/// small Copy after them. Where a row of commands would each need a
/// block, this keeps them light.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandLine {
	/// The command.
	pub command: String,
}

impl CommandLine {
	/// The line, copied through the same `copied` signal as the blocks.
	#[must_use]
	pub fn build(&self, copied: RwSignal<Option<String>>) -> Element {
		let state = Copied::of(copied, &self.command);

		// The `$` hangs the words that wrap under the first, as a block's
		// lines do, so a long command still reads as one. A refusal is said
		// under the well, never in its row beside Copy.
		View()
			.class("w-full flex-col gap-1")
			.child(
				View()
					.class(style::COMMAND_LINE)
					.test_id("command-line")
					.child(
						View()
							.class(style::COMMAND_WORDS)
							.child(prompt(style::COMMAND_QUIET).class("self-start"))
							.child(words(&self.command)),
					)
					.child(
						Pressable(format!("Copy {}", verb(&self.command)))
							.class(style::COPY_BUTTON)
							.class(style::PRESS)
							.class("-my-3 ml-auto shrink-0")
							.on_press({
								let text = self.command.clone();
								move || copy(&text, copied)
							})
							.child(
								View()
									.class(style::COPY_FACE)
									.test_id("copy-face")
									.child(Text(state.label())),
							),
					),
			)
			.child(copied_note(state, style::COPY_NOTE))
	}
}

/// The terminal's `$` before a command, which screen readers skip.
pub(crate) fn prompt(ink: &'static str) -> Element {
	Text("$")
		.class(style::CODE)
		.class("shrink-0")
		.class(ink)
		.aria_hidden(true)
}

/// What a command does, for its Copy button's name: its words up to the
/// first flag or placeholder, such as "lk cloud logs".
pub(crate) fn verb(command: &str) -> String {
	let verb = command
		.split(' ')
		.take_while(|word| !word.starts_with('-') && !word.starts_with('<'))
		.collect::<Vec<_>>()
		.join(" ");
	// One process's logs aren't another's: their Copy buttons say whose.
	let mut words = command.split(' ');

	match words
		.by_ref()
		.find(|word| *word == "--process")
		.and_then(|_| words.next())
	{
		Some(process) => format!("{verb} for {process}"),
		None => verb,
	}
}

/// The words that name a command, such as `lk cloud env update`: the
/// leading words the command line itself defines, without the name of what
/// it acts on.
fn name_of(command: &str) -> String {
	const WORDS: &[&str] = &[
		"lk",
		"cd",
		"new",
		"cloud",
		"add",
		"billing",
		"create",
		"delete",
		"deploy",
		"deployments",
		"domain",
		"env",
		"grant",
		"invite",
		"issue",
		"launch",
		"link",
		"list",
		"login",
		"logs",
		"operator",
		"plan",
		"prepare",
		"project",
		"redeem",
		"rollback",
		"secret",
		"set",
		"show",
		"solana",
		"status",
		"summary",
		"update",
		"users",
		"var",
		"verify",
	];

	command
		.split(' ')
		.take_while(|word| WORDS.contains(word))
		.collect::<Vec<_>>()
		.join(" ")
}

/// `a`, `a and b`, `a, b and c`.
fn and_list(names: &[String]) -> String {
	match names {
		[] => String::new(),
		[one] => one.clone(),
		[rest @ .., last] => format!("{} and {last}", rest.join(", ")),
	}
}

/// The screen reader's "Copied", or why nothing was: a polite status
/// that's always there, so a change of its words is announced, and seen by
/// no one, since the button says it too.
/// `look` sets the refusal's words where everyone sees them.
pub(crate) fn copied_note(state: Copied, look: &'static str) -> Element {
	let note = Status(match state {
		Copied::Not => "",
		Copied::Done => "Copied to the clipboard.",
		Copied::Refused => {
			"Couldn't copy: the browser said no. Select the command to copy it by hand."
		}
	})
	.aria_live(Live::Polite);

	// A refusal is for everyone, and stays until the next Copy: it says
	// what happened and what to do instead.
	if state == Copied::Refused {
		note.class(look).test_id("copy-refused")
	} else {
		note.test_id("copied-note")
	}
}

/// A command's words, wrapping only between them: a flag keeps its value
/// on its line, however narrow the screen. The flags that only say where
/// it acts (`--org`, `--project`, `--environment`, `--url`) are quieter
/// than what it does.
pub(crate) fn words(command: &str) -> Element {
	words_in(command, "", style::COMMAND_QUIET)
}

/// [`words`] in `ink`, the scope flags in `quiet`, for another surface,
/// such as the back of a card.
pub(crate) fn words_in(command: &str, ink: &'static str, quiet: &'static str) -> Element {
	// What the command does stays whole, so a narrow screen never breaks
	// "invite issue" away from the rest of its name. What it acts on, such
	// as an environment's name, is a word of its own after it, so it wraps
	// as `<value>` does, at the flags' indent, never 2ch deeper as a broken
	// word's rest does.
	let mut tokens = crate::commands::tokens(command);
	let named = name_of(command);
	let length = named.split(' ').filter(|word| !word.is_empty()).count();

	if length > 1 && tokens.len() >= length && tokens[..length].join(" ") == named {
		tokens.drain(..length);
		tokens.insert(0, named);
	}

	// In a browser the tokens are runs of one line of text, a space between
	// each (`style::document_css`), so a selection copies the command as
	// one line and a screen reader reads it as one; each token still breaks
	// only where it must.
	let count = tokens.len();
	View()
		.class("flex-row flex-wrap flex-1 min-w-0 gap-x-2")
		.test_id("command-words")
		.children(
			tokens
				.into_iter()
				.enumerate()
				.flat_map(move |(index, token)| {
					let scope = ["--org ", "--project ", "--environment ", "--url "]
						.iter()
						.any(|flag| token.starts_with(flag));
					let token = Text(token)
						.class(style::CODE)
						.class("max-w-full")
						.class(if scope { quiet } else { ink });
					let space =
						(index + 1 < count).then(|| Text(" ").class(style::CODE).class(quiet));
					std::iter::once(token).chain(space)
				}),
		)
}

/// Copies `text`, then says so for [`COPIED_FOR`]. When the clipboard
/// refuses, a note under the command says to select the words by hand,
/// until the next Copy. Pressed again while it still says so, the status
/// empties for a moment first, so a screen reader hears the second press
/// too (a polite region set to the words it already holds says nothing).
#[cfg(all(target_arch = "wasm32", feature = "hydrate"))]
pub(crate) fn copy(text: &str, copied: RwSignal<Option<String>>) {
	use std::sync::atomic::{AtomicU32, Ordering};
	// Which press is the latest, so an earlier press's timer never clears
	// a later one's "Copied" early.
	static PRESSES: AtomicU32 = AtomicU32::new(0);
	let press = PRESSES.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
	let latest = move || PRESSES.load(Ordering::Relaxed) == press;
	let text = text.to_owned();
	leptoskit::reactive::spawn_local(async move {
		let said = match leptoskit_plugin_clipboard::web::write_text(&text).await {
			Ok(_) => text,
			Err(_) => format!("{REFUSED}{text}"),
		};

		let show = move |said: String| {
			let refused = said.starts_with(REFUSED);
			copied.set(Some(said.clone()));
			// A refusal stays until the next Copy, so its help can be read.
			if refused {
				return;
			}

			let reset = move || {
				if latest()
					&& copied.with_untracked(|copied| copied.as_deref() == Some(said.as_str()))
				{
					copied.set(None);
				}
			};

			leptoskit::web::set_timeout(reset, COPIED_FOR);
		};

		if copied.with_untracked(|copied| copied.as_deref() == Some(said.as_str())) {
			copied.set(None);
			leptoskit::web::set_timeout(
				move || {
					if latest() {
						show(said);
					}
				},
				AGAIN_AFTER,
			);
		} else {
			show(said);
		}
	});
}

/// How long the status stays empty before it says a repeated Copy again.
#[cfg(all(target_arch = "wasm32", feature = "hydrate"))]
const AGAIN_AFTER: std::time::Duration = std::time::Duration::from_millis(150);

/// Off the browser there's no clipboard to write to: the press only marks
/// the block copied, which the component tests read.
#[cfg(not(all(target_arch = "wasm32", feature = "hydrate")))]
pub(crate) fn copy(text: &str, copied: RwSignal<Option<String>>) {
	copied.set(Some(text.to_owned()));
}

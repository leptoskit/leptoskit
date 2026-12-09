//! `CommandBlock`: commands to paste into a terminal, with a copy button.

use leptoskit::native::Live;
use leptoskit::prelude::*;

use crate::style;

/// How long the button says "Copied" before it says "Copy" again.
pub const COPIED_FOR: std::time::Duration = std::time::Duration::from_secs(2);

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
		let is_copied = copied.with(|copied| copied.as_deref() == Some(text.as_str()));
		let lines = self.commands.iter().map(|command| {
			View()
				.class("flex-row gap-2 px-3")
				.child(prompt("text-[var(--cloud-ink-3)]"))
				.child(words(command))
		});
		let names: Vec<String> = self.commands.iter().map(|command| verb(command)).collect();

		// A title strip holds Copy, so it never sits over a command, however
		// narrow the block, and long commands wrap under it. Copy's 44px
		// target reaches past the strip rather than making it taller.
		View()
			.class(style::CODE_BLOCK_PAPER)
			.class("w-full flex-col gap-2 pt-2")
			.test_id("command-block")
			.child(
				View()
					.class("flex-row items-center gap-2 pl-3 pr-1")
					.child(Text("Terminal").class(style::LABEL).class("grow"))
					.child(
						// Its name stays put: the status under the block says
						// "Copied" once.
						Pressable(format!("Copy {}", and_list(&names)))
						.class(style::COPY_BUTTON)
						.class("-my-2")
						.test_id("copy-commands")
						.on_press({
							let text = text.clone();
							move || copy(&text, copied)
						})
						.child(Text(if is_copied { "Copied" } else { "Copy" })),
					),
			)
			.child(View().class(style::RULE_ACROSS).aria_hidden(true))
			.child(View().class("flex-col gap-1").children(lines))
			.child(copied_note(is_copied))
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
		let is_copied = copied.with(|copied| copied.as_deref() == Some(self.command.as_str()));

		// The `$` hangs the words that wrap under the first, as a block's
		// lines do, so a long command still reads as one.
		View()
			.class(style::COMMAND_LINE)
			.test_id("command-line")
			.child(
				View()
					.class(style::COMMAND_WORDS)
					.child(prompt("self-start text-[var(--cloud-ink-3)]"))
					.child(words(&self.command)),
			)
			.child(
				Pressable(format!("Copy {}", verb(&self.command)))
				.class(style::COPY_BUTTON)
				.class("-my-3 ml-auto shrink-0")
				.on_press({
					let text = self.command.clone();
					move || copy(&text, copied)
				})
				.child(Text(if is_copied { "Copied" } else { "Copy" })),
			)
			.child(copied_note(is_copied))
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
	command
		.split(' ')
		.take_while(|word| !word.starts_with('-') && !word.starts_with('<'))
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

/// The screen reader's "Copied": a polite status that's always there, so
/// a change of its words is announced, and seen by no one, since the
/// button says it too.
pub(crate) fn copied_note(is_copied: bool) -> Element {
	Status(if is_copied {
		"Copied to the clipboard."
	} else {
		""
	})
	.aria_live(Live::Polite)
	.test_id("copied-note")
}

/// A command's words, wrapping only between them: a flag keeps its value
/// on its line, however narrow the screen. The flags that only say where
/// it acts (`--org`, `--project`, `--environment`, `--url`) are quieter
/// than what it does.
pub(crate) fn words(command: &str) -> Element {
	words_in(command, "", "text-[var(--cloud-ink-3)]")
}

/// [`words`] in `ink`, the scope flags in `quiet`, for another surface,
/// such as the back of a card.
pub(crate) fn words_in(command: &str, ink: &'static str, quiet: &'static str) -> Element {
	// What the command does stays whole, so a narrow screen never breaks
	// "invite issue" away from the rest of its name.
	let mut tokens = crate::commands::tokens(command);
	let named = verb(command);
	let length = named.split(' ').filter(|word| !word.is_empty()).count();
	if length > 1 && tokens.len() >= length && tokens[..length].join(" ") == named {
		tokens.drain(..length);
		tokens.insert(0, named);
	}

	View()
		.class("flex-row flex-wrap flex-1 min-w-0 gap-x-2")
		.children(tokens.into_iter().map(move |token| {
			let scope = ["--org ", "--project ", "--environment ", "--url "]
				.iter()
				.any(|flag| token.starts_with(flag));
			Text(token)
				.class(style::CODE)
				.class("max-w-full")
				.class(if scope { quiet } else { ink })
		}))
}

/// Copies `text`, then says so for [`COPIED_FOR`]. When the clipboard
/// refuses, the button keeps its label rather than claim a copy, and the
/// command stays on screen to select by hand.
#[cfg(all(target_arch = "wasm32", feature = "hydrate"))]
pub(crate) fn copy(text: &str, copied: RwSignal<Option<String>>) {
	let text = text.to_owned();
	leptoskit::reactive::spawn_local(async move {
		if leptoskit_plugin_clipboard::web::write_text(&text)
			.await
			.is_err()
		{
			copied.set(None);
			return;
		}

		copied.set(Some(text.clone()));
		let reset = move || {
			if copied.with_untracked(|copied| copied.as_deref() == Some(text.as_str())) {
				copied.set(None);
			}
		};

		leptoskit::web::set_timeout(reset, COPIED_FOR);
	});
}

/// Off the browser there's no clipboard to write to: the press only marks
/// the block copied, which the component tests read.
#[cfg(not(all(target_arch = "wasm32", feature = "hydrate")))]
pub(crate) fn copy(text: &str, copied: RwSignal<Option<String>>) {
	copied.set(Some(text.to_owned()));
}

//! Text with letters that the driver of a Mac can't type.
//!
//! It types a letter that is on no key by its number, and many apps make other
//! letters of that: "→" becomes "21ª2" in Safari. Pasting works in all of them.
//! But the clipboard belongs to the person at the Mac. What they had copied goes
//! back there, and only when the app can't paste it by mistake: one that is busy
//! pastes much later than it is told to.

use std::process::Command;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::json;

use super::ControlDriver;
use super::Error;
use super::keys::KeyPress;
use super::tools::Conversation;

/// Keeps all that is on the clipboard of this Mac for as long as it runs.
const KEEP: &str = include_str!("clipboard.js");

/// How long that takes to start, or to give everything back.
const PATIENCE: Duration = Duration::from_secs(10);

/// How long an app takes to paste unless it is busy.
const SOON: Duration = Duration::from_secs(3);

/// How long it may still work with the text that it has taken.
const PASTED: Duration = Duration::from_millis(500);

/// What was on the clipboard.
enum Copied {
	/// All of it, in a process on this Mac that gives it back at its end. It
	/// also hears when somebody takes the text that is there instead.
	Kept(Conversation),
	/// The one text, picture, or link that the driver can read of another Mac.
	Read { kind: &'static str, content: String },
}

struct Clipboard<'a> {
	driver: &'a dyn ControlDriver,
	copied: Copied,
	/// Whether an app was told to paste and may not have done so yet.
	is_awaited: bool,
}

/// Types a text, and pastes the lines of it that can't be typed. `is_here` says
/// that the driver may be the one of this very Mac.
pub(super) fn type_text(
	driver: &dyn ControlDriver,
	text: &str,
	is_here: bool,
) -> Result<(), Error> {
	let mut clipboard = None;

	let typed = text.split_inclusive(is_key).try_for_each(|line| {
		let words = line.trim_end_matches(is_key);

		if words.is_ascii() {
			return driver.type_text(line);
		}

		match &mut clipboard {
			Some(clipboard) => clipboard,
			None => clipboard.insert(Clipboard::keep(driver, is_here)?),
		}
		.paste(words)?;

		match &line[words.len()..] {
			"" => Ok(()),
			key => driver.type_text(key),
		}
	});

	match clipboard {
		Some(clipboard) => clipboard.give_back(typed),
		None => typed,
	}
}

/// A line break or a tab isn't pasted: as a key it sends a form or goes to the
/// next field. The others are `WebDriver`'s codes for keys.
fn is_key(character: char) -> bool {
	character.is_control() || ('\u{e000}'..='\u{e05d}').contains(&character)
}

impl<'a> Clipboard<'a> {
	fn keep(driver: &'a dyn ControlDriver, is_here: bool) -> Result<Self, Error> {
		let copied = match is_here.then(|| keep_all(driver)) {
			Some(Ok(process)) => Copied::Kept(process),
			_ => read_one(driver)?,
		};

		Ok(Self {
			driver,
			copied,
			is_awaited: false,
		})
	}

	/// Pastes `words`, and comes back when the app has them.
	fn paste(&mut self, words: &str) -> Result<(), Error> {
		match &mut self.copied {
			Copied::Kept(process) => put(process, words)?,
			Copied::Read { .. } => write(self.driver, "plaintext", &STANDARD.encode(words))?,
		}

		self.is_awaited = true;
		self.driver
			.perform_actions(&KeyPress::parse("cmd+v")?.actions())?;

		if self.was_taken(SOON)? != Some(true) {
			// An app that was busy answers when it is done, and then pastes.
			self.driver.source()?;

			if self.was_taken(SOON)? == Some(false) {
				self.is_awaited = false;

				return Err(Error::Configuration(
					"nothing pasted the text. Tap the input first. If that doesn't help, something \
					 of another app lies over it, such as a question from macOS"
						.to_owned(),
				));
			}
		}

		std::thread::sleep(PASTED);
		self.is_awaited = false;
		Ok(())
	}

	/// Whether somebody takes the text within `patience`, where that can be
	/// known.
	fn was_taken(&mut self, patience: Duration) -> Result<Option<bool>, Error> {
		match &mut self.copied {
			Copied::Kept(process) => says(process, "taken", patience).map(Some),
			Copied::Read { .. } => Ok(None),
		}
	}

	fn give_back(self, typed: Result<(), Error>) -> Result<(), Error> {
		if self.is_awaited {
			return typed.map_err(|error| {
				Error::Timeout(format!(
					"{error}. It could still paste, so what was copied before is not on the \
					 clipboard any more"
				))
			});
		}

		typed.and(match self.copied {
			Copied::Kept(process) => process.finish(PATIENCE),
			Copied::Read { kind, content } => write(self.driver, kind, &content),
		})
	}
}

/// Starts the process that keeps everything, if this is the Mac of the driver.
/// The driver can also be the one of another Mac, behind a tunnel.
fn keep_all(driver: &dyn ControlDriver) -> Result<Conversation, Error> {
	const HERE: &str = "leptoskit";

	let mut process =
		Conversation::start(Command::new("osascript").args(["-l", "JavaScript", "-e", KEEP]))?;
	put(&mut process, HERE)?;

	if read(driver, "plaintext").is_ok_and(|content| content == STANDARD.encode(HERE)) {
		return Ok(process);
	}

	process.finish(PATIENCE)?;
	Err(Error::Configuration(
		"the driver has another clipboard".to_owned(),
	))
}

fn put(process: &mut Conversation, words: &str) -> Result<(), Error> {
	process.say(format!("{}\n", STANDARD.encode(words)).as_bytes())?;

	if says(process, "ready", PATIENCE)? {
		Ok(())
	} else {
		Err(Error::Timeout(
			"the clipboard of this Mac didn't answer".to_owned(),
		))
	}
}

/// Whether the process says `word` within `patience`.
fn says(process: &mut Conversation, word: &str, patience: Duration) -> Result<bool, Error> {
	let said = process.hear(patience, |heard| {
		let start = heard
			.windows(word.len())
			.position(|part| part == word.as_bytes())?;
		Some((start + word.len(), ()))
	})?;

	Ok(said.is_some())
}

/// The first of what the driver can read that is on the clipboard.
fn read_one(driver: &dyn ControlDriver) -> Result<Copied, Error> {
	for kind in ["plaintext", "image", "url"] {
		let content = read(driver, kind)?;

		if !content.is_empty() {
			return Ok(Copied::Read { kind, content });
		}
	}

	Ok(Copied::Read {
		kind: "plaintext",
		content: String::new(),
	})
}

/// What the driver finds on the clipboard, in Base64.
fn read(driver: &dyn ControlDriver, kind: &str) -> Result<String, Error> {
	let content =
		driver.execute_unlogged("macos: getClipboard", &json!({ "contentType": kind }))?;
	Ok(content.as_str().unwrap_or_default().to_owned())
}

fn write(driver: &dyn ControlDriver, kind: &str, content: &str) -> Result<(), Error> {
	driver
		.execute_unlogged(
			"macos: setClipboard",
			&json!({ "contentType": kind, "content": content }),
		)
		.map(|_| ())
}

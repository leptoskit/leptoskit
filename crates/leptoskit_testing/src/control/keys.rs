//! Named keys and key combinations for [`super::Step::PressKey`].

use std::time::Duration;

use serde_json::Value;
use serde_json::json;

use super::Error;
use super::TargetKind;

/// A key that is held while another one is pressed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Modifier {
	Shift,
	Control,
	Alt,
	Meta,
}

impl Modifier {
	fn parse(name: &str) -> Option<Self> {
		match name {
			"shift" => Some(Self::Shift),
			"ctrl" | "control" => Some(Self::Control),
			"alt" | "option" | "opt" => Some(Self::Alt),
			"cmd" | "command" | "meta" | "super" | "win" => Some(Self::Meta),
			_ => None,
		}
	}

	/// The W3C `WebDriver` code of the left-hand key.
	const fn w3c(self) -> char {
		match self {
			Self::Shift => '\u{e008}',
			Self::Control => '\u{e009}',
			Self::Alt => '\u{e00a}',
			Self::Meta => '\u{e03d}',
		}
	}

	const fn android(self) -> &'static str {
		match self {
			Self::Shift => "SHIFT_LEFT",
			Self::Control => "CTRL_LEFT",
			Self::Alt => "ALT_LEFT",
			Self::Meta => "META_LEFT",
		}
	}
}

/// Every named key: its names, its W3C `WebDriver` code, and Android's key
/// event.
const NAMED: &[(&[&str], char, &str)] = &[
	(&["enter", "return"], '\u{e007}', "ENTER"),
	(&["tab"], '\u{e004}', "TAB"),
	(&["escape", "esc"], '\u{e00c}', "ESCAPE"),
	(&["backspace"], '\u{e003}', "DEL"),
	(
		&["delete", "del", "forwarddelete"],
		'\u{e017}',
		"FORWARD_DEL",
	),
	(&["space"], ' ', "SPACE"),
	(&["up", "arrowup"], '\u{e013}', "DPAD_UP"),
	(&["down", "arrowdown"], '\u{e015}', "DPAD_DOWN"),
	(&["left", "arrowleft"], '\u{e012}', "DPAD_LEFT"),
	(&["right", "arrowright"], '\u{e014}', "DPAD_RIGHT"),
	(&["pageup"], '\u{e00e}', "PAGE_UP"),
	(&["pagedown"], '\u{e00f}', "PAGE_DOWN"),
	(&["home"], '\u{e011}', "MOVE_HOME"),
	(&["end"], '\u{e010}', "MOVE_END"),
];

/// The names an error lists, one for each key.
fn names() -> String {
	NAMED
		.iter()
		.map(|(names, ..)| names[0])
		.collect::<Vec<_>>()
		.join(", ")
}

/// One key press, with the modifiers held during it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct KeyPress {
	modifiers: Vec<Modifier>,
	/// The characters to press: one, or W3C codes given as they are.
	key: String,
	android: Option<&'static str>,
}

/// The key a Mac calls "delete" is the one others call "backspace".
pub(super) fn on_a_mac(raw: &str) -> String {
	let (held, key) = raw.split_at(raw.rfind('+').map_or(0, |plus| plus + 1));

	if key.trim().eq_ignore_ascii_case("delete") {
		format!("{held}backspace")
	} else {
		raw.to_owned()
	}
}

impl KeyPress {
	/// Reads `enter`, `a`, `cmd+shift+p`, or raw W3C codes like `\u{e007}`.
	pub fn parse(raw: &str) -> Result<Self, Error> {
		let single = raw.chars().count() == 1;
		let codes = !raw.is_empty()
			&& raw
				.chars()
				.all(|character| ('\u{e000}'..='\u{e05d}').contains(&character));

		if single || codes {
			let android = NAMED
				.iter()
				.find(|(_, code, _)| raw.chars().eq([*code]))
				.map(|(.., event)| *event);
			return Ok(Self {
				modifiers: Vec::new(),
				key: raw.to_owned(),
				android,
			});
		}

		let (held, last) = match raw.strip_suffix("++") {
			// `ctrl++` presses the plus sign.
			Some(held) => (Some(held), "+"),
			None => raw
				.rsplit_once('+')
				.map_or((None, raw), |(held, last)| (Some(held), last)),
		};
		let modifiers = held
			.into_iter()
			.flat_map(|held| held.split('+'))
			.map(|name| {
				Modifier::parse(&name.trim().to_ascii_lowercase()).ok_or_else(|| unknown(raw))
			})
			.collect::<Result<Vec<_>, _>>()?;
		let name = last
			.trim()
			.to_ascii_lowercase()
			.replace(['_', '-', ' '], "");

		if let Some((_, code, event)) = NAMED
			.iter()
			.find(|(names, ..)| names.contains(&name.as_str()))
		{
			return Ok(Self {
				modifiers,
				key: code.to_string(),
				android: Some(event),
			});
		}

		if last.chars().count() == 1 {
			return Ok(Self {
				modifiers,
				key: last.to_owned(),
				android: None,
			});
		}

		Err(unknown(raw))
	}

	/// The W3C key action source that presses and releases this key.
	pub fn actions(&self) -> Value {
		let event =
			|kind: &str, character: char| json!({"type": kind, "value": character.to_string()});
		let mut steps: Vec<Value> = self
			.modifiers
			.iter()
			.map(|modifier| event("keyDown", modifier.w3c()))
			.collect();

		for character in self.key.chars() {
			steps.push(event("keyDown", character));
			steps.push(event("keyUp", character));
		}

		steps.extend(
			self.modifiers
				.iter()
				.rev()
				.map(|modifier| event("keyUp", modifier.w3c())),
		);
		json!([{"type": "key", "id": "leptoskit-keys", "actions": steps}])
	}

	/// The `adb shell` words that press this key.
	pub fn android(&self) -> Result<Vec<String>, Error> {
		let event = if let Some(event) = self.android {
			event.to_owned()
		} else {
			let key = self.key.to_ascii_uppercase();
			let plain = key.len() == 1 && key.bytes().all(|byte| byte.is_ascii_alphanumeric());

			if !plain {
				// Any other character has no key event of its own.
				if self.modifiers.is_empty() {
					return Ok(["input", "text", &self.key].map(str::to_owned).to_vec());
				}

				return Err(Error::Configuration(format!(
					"Android cannot combine {:?} with other keys",
					self.key
				)));
			}

			if self.modifiers.is_empty() {
				return Ok(["input", "text", &self.key].map(str::to_owned).to_vec());
			}

			key
		};

		if self.modifiers.is_empty() {
			return Ok(["input", "keyevent", &event].map(str::to_owned).to_vec());
		}

		let mut words = vec!["input".to_owned(), "keycombination".to_owned()];
		words.extend(
			self.modifiers
				.iter()
				.map(|modifier| modifier.android().to_owned()),
		);
		words.push(event);
		Ok(words)
	}

	/// Whether other keys are held during this press.
	pub fn has_modifiers(&self) -> bool {
		!self.modifiers.is_empty()
	}

	/// How long it takes on a Mac until this press has had its effect. A menu
	/// that it closes blinks first. A web page gets a combination before the
	/// menu bar does, so what is typed right after `cmd+a` could come before it.
	pub fn takes_on_a_mac(&self) -> Duration {
		let milliseconds = match &*self.key {
			_ if self.has_modifiers() => 200,
			"\u{e007}" | "\u{e00c}" | " " => 500,
			_ => 0,
		};
		Duration::from_millis(milliseconds)
	}
}

/// A phone's own buttons, which are not keys on any keyboard.
pub(crate) fn hardware_button(kind: TargetKind, raw: &str) -> Option<&'static str> {
	let name = raw.trim().to_ascii_lowercase().replace(['_', '-', ' '], "");
	match (kind, name.as_str()) {
		(TargetKind::Android, "home") => Some("HOME"),
		(TargetKind::Android, "back") => Some("BACK"),
		(TargetKind::Android, "recents" | "appswitch" | "overview") => Some("APP_SWITCH"),
		(TargetKind::Android, "power") => Some("POWER"),
		(TargetKind::Android, "volumeup") => Some("VOLUME_UP"),
		(TargetKind::Android, "volumedown") => Some("VOLUME_DOWN"),
		(TargetKind::IosSimulator | TargetKind::IosDevice, "home") => Some("home"),
		(TargetKind::IosDevice, "volumeup") => Some("volumeup"),
		(TargetKind::IosDevice, "volumedown") => Some("volumedown"),
		_ => None,
	}
}

fn unknown(raw: &str) -> Error {
	Error::Configuration(format!(
		"unknown key {raw:?}; press one character, one of {}, or a combination like `cmd+a` \
		 (shift, ctrl, alt, cmd). To write words, type text instead",
		names()
	))
}

#[cfg(test)]
mod tests {
	use super::*;

	fn w3c(raw: &str) -> Vec<(String, String)> {
		KeyPress::parse(raw).unwrap().actions()[0]["actions"]
			.as_array()
			.unwrap()
			.iter()
			.map(|step| {
				(
					step["type"].as_str().unwrap().to_owned(),
					step["value"].as_str().unwrap().to_owned(),
				)
			})
			.collect()
	}

	fn android(raw: &str) -> String {
		KeyPress::parse(raw).unwrap().android().unwrap().join(" ")
	}

	#[test]
	fn names_become_keys_and_never_letters() {
		for name in ["enter", "Enter", "RETURN", "\u{e007}"] {
			assert_eq!(
				w3c(name),
				[
					("keyDown".to_owned(), "\u{e007}".to_owned()),
					("keyUp".to_owned(), "\u{e007}".to_owned())
				],
				"{name}"
			);
			assert_eq!(android(name), "input keyevent ENTER", "{name}");
		}
		assert_eq!(android("page_down"), "input keyevent PAGE_DOWN");
		assert_eq!(android("Backspace"), "input keyevent DEL");
		assert_eq!(android("a"), "input text a");
	}

	#[test]
	fn combinations_hold_their_modifiers_around_the_key() {
		let pressed: Vec<_> = w3c("cmd+Shift+p");
		let order: Vec<_> = pressed
			.iter()
			.map(|(kind, value)| format!("{kind} {value}"))
			.collect();
		assert_eq!(
			order,
			[
				"keyDown \u{e03d}",
				"keyDown \u{e008}",
				"keyDown p",
				"keyUp p",
				"keyUp \u{e008}",
				"keyUp \u{e03d}"
			]
		);
		assert_eq!(android("ctrl+a"), "input keycombination CTRL_LEFT A");
		assert_eq!(w3c("ctrl++")[1].1, "+");
		assert_eq!(w3c("+")[0].1, "+");
	}

	#[test]
	fn an_unknown_name_is_an_error_that_lists_the_names() {
		for wrong in ["", "entr", "hello", "hyper+a", "cmd+nope"] {
			let error = KeyPress::parse(wrong).unwrap_err().to_string();
			assert!(error.contains("enter, tab, escape"), "{error}");
			assert!(error.contains("type text instead"), "{error}");
		}
	}

	#[test]
	fn a_phones_buttons_are_not_keyboard_keys() {
		assert_eq!(hardware_button(TargetKind::Android, "back"), Some("BACK"));
		assert_eq!(hardware_button(TargetKind::Android, "Home"), Some("HOME"));
		assert_eq!(
			hardware_button(TargetKind::IosSimulator, "home"),
			Some("home")
		);
		assert_eq!(hardware_button(TargetKind::Web, "home"), None);
		assert_eq!(hardware_button(TargetKind::Macos, "home"), None);
	}
}

//! <!-- {=p_accessibilitySummary|trim|linePrefix:"//! ":true} -->
//!
//! Add `leptoskit_plugin_accessibility` as a direct dependency and select the
//! `accessibility` plugin in
//! `native.plugins`; the generated iOS, Android, macOS, Windows, Linux, terminal, and
//! HarmonyOS apps discover it from Cargo metadata and register it. Guests enable the `guest`
//! feature and reuse `guest::Accessibility` rather than resolving the plugin on every call. A
//! setting the platform doesn't tell apps about is `None`, and an announcement succeeds
//! whether or not a screen reader is running.
//!
//! <!-- {/p_accessibilitySummary} -->
//!
//! [`Settings`] says what the person asked their device for: a screen reader,
//! less motion, bold text, more contrast, less transparency, and larger text.
//! A setting the platform doesn't tell apps about is `None`, never a guess.
//!
//! An announcement has a screen reader say something that isn't on the screen,
//! or that no element shows by itself. Text that is on the screen speaks
//! through a live region instead, such as `Status` or `Alert`.
//!
//! The wire format is little-endian. Settings are five u32 flags in the order
//! of the struct's fields, with unknown/false/true = 0/1/2, then the text
//! scale as `f32` bits, where zero is unknown. An announcement is a u32
//! urgency, polite/assertive = 0/1, then its text as length-prefixed UTF-8.

use leptoskit_bridge::Bytes;
use leptoskit_bridge::Error;
use leptoskit_bridge::MethodId;
use leptoskit_bridge::codec::Decoder;
use leptoskit_bridge::codec::Encoder;

/// Registered plugin name.
pub const NAME: &str = "accessibility";
/// Empty payload -> current [`Settings`].
pub const SNAPSHOT: MethodId = MethodId(0);
/// Previous encoded settings -> next differing settings. One outstanding wait
/// is supported per plugin; a second receives `Busy`. Dropping the guest call
/// removes the native observers.
pub const WAIT_FOR_CHANGE: MethodId = MethodId(1);
/// An encoded [`Announcement`] -> an empty reply. It succeeds when nothing
/// listens, because an app needn't know.
pub const ANNOUNCE: MethodId = MethodId(2);
/// The longest announcement, in bytes of UTF-8. A screen reader says only a
/// sentence or two before people stop listening.
pub const MAX_ANNOUNCEMENT_BYTES: usize = 4096;

/// The settings' flags and the text scale.
const SETTINGS_BYTES: usize = 24;

/// What the person asked their device for.
///
/// `None` means that the platform doesn't say, so an app can't tell. Offer the
/// choice in the app itself where it matters.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Settings {
	/// A screen reader is running. Browsers never say.
	pub screen_reader: Option<bool>,
	/// Less motion: no parallax, no zooming, no sliding screens.
	pub reduce_motion: Option<bool>,
	/// Heavier text everywhere.
	pub bold_text: Option<bool>,
	/// More contrast between text and what is behind it.
	pub increase_contrast: Option<bool>,
	/// Solid backgrounds instead of see-through ones.
	pub reduce_transparency: Option<bool>,
	/// How much larger than usual body text is: `1.0` is the usual size. The
	/// toolkit already draws text at this size, so read it only to choose
	/// another layout.
	pub text_scale: Option<f32>,
}

impl Settings {
	/// Encodes the settings, rejecting a text scale that isn't a positive
	/// number.
	pub fn encode(&self) -> Result<Bytes, Error> {
		if self.text_scale.is_some_and(|scale| !is_scale(scale)) {
			return Err(Error::InvalidArgument);
		}

		let mut output = Encoder::with_capacity(SETTINGS_BYTES);

		for setting in [
			self.screen_reader,
			self.reduce_motion,
			self.bold_text,
			self.increase_contrast,
			self.reduce_transparency,
		] {
			output.u32(match setting {
				None => 0,
				Some(false) => 1,
				Some(true) => 2,
			});
		}

		output.u32(self.text_scale.map_or(0, f32::to_bits));
		Ok(output.finish())
	}

	/// Decodes settings, rejecting truncated or trailing data, unknown flags,
	/// and a text scale that isn't a positive number.
	pub fn decode(bytes: &[u8]) -> Result<Self, Error> {
		let mut input = Decoder::new(bytes);

		let mut flag = || match input.u32()? {
			0 => Ok(None),
			1 => Ok(Some(false)),
			2 => Ok(Some(true)),
			_ => Err(Error::InvalidArgument),
		};

		let settings = Self {
			screen_reader: flag()?,
			reduce_motion: flag()?,
			bold_text: flag()?,
			increase_contrast: flag()?,
			reduce_transparency: flag()?,
			text_scale: None,
		};

		let text_scale = match input.u32()? {
			0 => None,
			bits => Some(f32::from_bits(bits)),
		};

		input.finish()?;

		if text_scale.is_some_and(|scale| !is_scale(scale)) {
			return Err(Error::InvalidArgument);
		}

		Ok(Self {
			text_scale,
			..settings
		})
	}
}

fn is_scale(scale: f32) -> bool {
	scale.is_finite() && scale > 0.0
}

/// When a screen reader says an announcement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[repr(u32)]
pub enum Urgency {
	/// Once it has finished what it is saying. Right for nearly everything.
	#[default]
	Polite = 0,
	/// At once, interrupting. Only for what can't wait, such as a session
	/// about to end.
	Assertive = 1,
}

/// Something for a screen reader to say.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Announcement {
	/// What to say, in the app's language.
	pub text: String,
	/// When to say it.
	pub urgency: Urgency,
}

impl Announcement {
	/// Encodes an announcement, rejecting one without words or longer than
	/// [`MAX_ANNOUNCEMENT_BYTES`].
	pub fn encode(&self) -> Result<Bytes, Error> {
		check(&self.text)?;

		let mut output = Encoder::with_capacity(8 + self.text.len());
		output.u32(self.urgency as u32);
		output.bytes(self.text.as_bytes())?;
		Ok(output.finish())
	}

	/// Decodes an announcement, rejecting what [`Self::encode`] rejects,
	/// truncated or trailing data, and an unknown urgency.
	pub fn decode(bytes: &[u8]) -> Result<Self, Error> {
		let mut input = Decoder::new(bytes);

		let urgency = match input.u32()? {
			0 => Urgency::Polite,
			1 => Urgency::Assertive,
			_ => return Err(Error::InvalidArgument),
		};

		let text = input.string()?.to_owned();
		input.finish()?;
		check(&text)?;
		Ok(Self { text, urgency })
	}
}

fn check(text: &str) -> Result<(), Error> {
	if text.trim().is_empty() {
		return Err(Error::InvalidArgument);
	}

	if text.len() > MAX_ANNOUNCEMENT_BYTES {
		return Err(Error::TooLarge);
	}

	Ok(())
}

/// The settings and announcements of Linux, Windows, and terminal apps.
#[cfg(any(
	target_os = "macos",
	target_os = "windows",
	all(target_os = "linux", not(target_env = "ohos"))
))]
pub mod desktop;

/// The settings a browser tells, and announcements through live regions.
#[cfg(all(target_arch = "wasm32", target_os = "unknown", not(feature = "guest")))]
pub mod web;

/// Cached guest client using the binary bridge.
#[cfg(all(target_arch = "wasm32", feature = "guest"))]
pub mod guest {
	use std::convert::Infallible;

	use super::*;

	/// The resolved accessibility plugin.
	#[derive(Debug, Clone, Copy)]
	pub struct Accessibility(leptoskit_bridge::guest::Client);

	impl Accessibility {
		/// Resolves the installed host plugin once.
		pub fn new() -> Result<Self, Error> {
			leptoskit_bridge::guest::Client::new(NAME).map(Self)
		}

		/// Reads the current settings.
		pub async fn snapshot(self) -> Result<Settings, Error> {
			Settings::decode(&self.0.call(SNAPSHOT, &[])?.await?)
		}

		/// Waits for settings that differ from `previous`. Changes in between
		/// can coalesce; these are the latest settings, not a log. Linux,
		/// Windows, and terminal apps answer `Unavailable`.
		pub async fn wait_for_change(self, previous: &Settings) -> Result<Settings, Error> {
			Settings::decode(&self.0.call(WAIT_FOR_CHANGE, &previous.encode()?)?.await?)
		}

		/// Calls `on_change` with the current settings and again after every
		/// change, until the plugin fails. Drop the future to stop watching.
		/// Where waiting is unavailable, it reports the settings once.
		///
		/// Start it once, where the app starts: a second one ends with
		/// `Busy` while the first still runs.
		pub async fn watch(
			self,
			mut on_change: impl FnMut(&Settings),
		) -> Result<Infallible, Error> {
			let mut current = self.snapshot().await?;
			on_change(&current);

			loop {
				current = self.wait_for_change(&current).await?;
				on_change(&current);
			}
		}

		/// Has a screen reader say `text`. Succeeds when none is running.
		pub async fn announce(
			self,
			text: impl Into<String>,
			urgency: Urgency,
		) -> Result<(), Error> {
			let announcement = Announcement {
				text: text.into(),
				urgency,
			};
			self.0.call(ANNOUNCE, &announcement.encode()?)?.await?;
			Ok(())
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	const SOME: Settings = Settings {
		screen_reader: Some(true),
		reduce_motion: Some(false),
		bold_text: None,
		increase_contrast: Some(true),
		reduce_transparency: Some(false),
		text_scale: Some(1.5),
	};

	#[test]
	fn settings_round_trip_through_the_wire_format() {
		for settings in [Settings::default(), SOME] {
			let bytes = settings.encode().unwrap();
			assert_eq!(bytes.len(), SETTINGS_BYTES);
			assert_eq!(Settings::decode(&bytes), Ok(settings));
		}

		// The Swift, Kotlin, and ArkTS tests hold the same bytes.
		assert_eq!(
			SOME.encode().unwrap()[..],
			[
				2, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0xc0, 0x3f
			]
		);
	}

	#[test]
	fn settings_reject_malformed_messages() {
		let bytes = SOME.encode().unwrap().to_vec();

		for word in 0..5 {
			let mut unknown = bytes.clone();
			unknown[word * 4] = 3;
			assert_eq!(Settings::decode(&unknown), Err(Error::InvalidArgument));
		}

		for scale in [f32::NAN, f32::INFINITY, -1.0, -0.0] {
			let mut invalid = bytes.clone();
			invalid[20..].copy_from_slice(&scale.to_bits().to_le_bytes());
			assert_eq!(Settings::decode(&invalid), Err(Error::InvalidArgument));
			let settings = Settings {
				text_scale: Some(scale),
				..SOME
			};
			assert_eq!(settings.encode(), Err(Error::InvalidArgument));
		}

		for length in 0..bytes.len() {
			assert_eq!(
				Settings::decode(&bytes[..length]),
				Err(Error::InvalidArgument)
			);
		}

		let mut trailing = bytes;
		trailing.push(0);
		assert_eq!(Settings::decode(&trailing), Err(Error::InvalidArgument));
	}

	#[test]
	fn announcements_round_trip_through_the_wire_format() {
		let saved = Announcement {
			text: "Gespeichert ✓".into(),
			urgency: Urgency::Polite,
		};
		let ending = Announcement {
			text: "Hi".into(),
			urgency: Urgency::Assertive,
		};
		assert_eq!(Announcement::decode(&saved.encode().unwrap()), Ok(saved));
		assert_eq!(
			ending.encode().unwrap()[..],
			[1, 0, 0, 0, 2, 0, 0, 0, b'H', b'i']
		);
	}

	#[test]
	fn announcements_need_words_and_an_end() {
		let say = |text: String| Announcement {
			text,
			urgency: Urgency::Polite,
		};

		for silent in ["", " \n"] {
			assert_eq!(say(silent.into()).encode(), Err(Error::InvalidArgument));
		}

		assert!(say("a".repeat(MAX_ANNOUNCEMENT_BYTES)).encode().is_ok());
		assert_eq!(
			say("a".repeat(MAX_ANNOUNCEMENT_BYTES + 1)).encode(),
			Err(Error::TooLarge)
		);

		let bytes = say("Hi".into()).encode().unwrap().to_vec();
		let mut urgency = bytes.clone();
		urgency[0] = 2;
		assert_eq!(Announcement::decode(&urgency), Err(Error::InvalidArgument));
		let mut utf8 = bytes.clone();
		utf8[8] = 0xff;
		assert_eq!(Announcement::decode(&utf8), Err(Error::InvalidArgument));
		assert_eq!(
			Announcement::decode(&bytes[..bytes.len() - 1]),
			Err(Error::InvalidArgument)
		);

		let mut trailing = bytes;
		trailing.push(0);
		assert_eq!(Announcement::decode(&trailing), Err(Error::InvalidArgument));
	}
}

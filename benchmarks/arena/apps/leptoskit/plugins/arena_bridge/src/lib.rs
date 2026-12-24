//! The arena's native plugin contract and its guest client.
//!
//! The native side lives in `apple/ArenaPlugin.swift`,
//! `android/ArenaPlugin.kt`, and, for Linux, [`desktop`]. Every payload is
//! raw bytes: integers are little-endian, strings are UTF-8, and the echo
//! object is JSON.

use leptoskit_bridge::MethodId;

/// The runtime name listed in `leptoskit.toml`.
pub const NAME: &str = "arena";

/// Returns the launch scenario as UTF-8, empty when there is none.
pub const SCENARIO: MethodId = MethodId(0);
/// Writes each `\n`-separated UTF-8 line to the system log.
pub const REPORT: MethodId = MethodId(1);
/// Resolves at the next display frame with its timestamp and refresh period,
/// both little-endian `u64` nanoseconds.
pub const NEXT_FRAME: MethodId = MethodId(2);
/// `echo()`: no payload, no reply.
pub const ECHO_NONE: MethodId = MethodId(10);
/// `addOne(i32) -> i32`.
pub const ADD_ONE: MethodId = MethodId(11);
/// Echoes a UTF-8 string.
pub const ECHO_STRING: MethodId = MethodId(12);
/// Echoes raw bytes.
pub const ECHO_BYTES: MethodId = MethodId(13);
/// Decodes a JSON object natively and returns it re-encoded.
pub const ECHO_OBJECT: MethodId = MethodId(14);

/// Every method the native side answers.
pub const METHODS: &[MethodId] = &[
	SCENARIO,
	REPORT,
	NEXT_FRAME,
	ECHO_NONE,
	ADD_ONE,
	ECHO_STRING,
	ECHO_BYTES,
	ECHO_OBJECT,
];

/// One display frame, as the native frame clock reported it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Frame {
	/// The frame's timestamp on the platform's display clock.
	pub timestamp_ns: u64,
	/// The display's refresh period.
	pub period_ns: u64,
}

/// The guest client for the native plugin.
#[cfg(all(target_arch = "wasm32", feature = "guest"))]
pub mod guest {
	use leptoskit_bridge::Bytes;
	use leptoskit_bridge::Error;
	use leptoskit_bridge::guest::Client;

	use super::*;

	/// A resolved handle to the host's `arena` plugin.
	#[derive(Debug, Clone, Copy)]
	pub struct Arena(Client);

	impl Arena {
		/// Resolves the plugin the host registered.
		pub fn new() -> Result<Self, Error> {
			Client::new(NAME).map(Self)
		}

		/// The scenario the platform launched the app with, if any.
		pub async fn scenario(self) -> Result<Option<String>, Error> {
			let reply = self.0.call(SCENARIO, &[])?.await?;
			let scenario = String::from_utf8(reply.to_vec()).map_err(|_| Error::InvalidArgument)?;
			Ok((!scenario.is_empty()).then_some(scenario))
		}

		/// Writes lines to the platform's system log.
		pub async fn report(self, lines: &str) -> Result<(), Error> {
			self.0.call(REPORT, lines.as_bytes())?.await.map(drop)
		}

		/// Waits for the next display frame.
		pub async fn next_frame(self) -> Result<Frame, Error> {
			let reply = self.0.call(NEXT_FRAME, &[])?.await?;
			let bytes: [u8; 16] = reply
				.as_ref()
				.try_into()
				.map_err(|_| Error::InvalidArgument)?;
			let mut timestamp = [0; 8];
			let mut period = [0; 8];
			timestamp.copy_from_slice(&bytes[..8]);
			period.copy_from_slice(&bytes[8..]);
			Ok(Frame {
				timestamp_ns: u64::from_le_bytes(timestamp),
				period_ns: u64::from_le_bytes(period),
			})
		}

		/// `echo()`.
		pub async fn echo(self) -> Result<(), Error> {
			let reply = self.0.call(ECHO_NONE, &[])?.await?;

			if reply.is_empty() {
				Ok(())
			} else {
				Err(Error::InvalidArgument)
			}
		}

		/// `addOne(value)`.
		pub async fn add_one(self, value: i32) -> Result<i32, Error> {
			let reply = self.0.call(ADD_ONE, &value.to_le_bytes())?.await?;
			let bytes: [u8; 4] = reply
				.as_ref()
				.try_into()
				.map_err(|_| Error::InvalidArgument)?;
			Ok(i32::from_le_bytes(bytes))
		}

		/// Echoes a string.
		pub async fn echo_string(self, value: &str) -> Result<String, Error> {
			let reply = self.0.call(ECHO_STRING, value.as_bytes())?.await?;
			String::from_utf8(reply.to_vec()).map_err(|_| Error::InvalidArgument)
		}

		/// Echoes bytes, which cross the bridge as binary.
		pub async fn echo_bytes(self, value: &[u8]) -> Result<Bytes, Error> {
			self.0.call(ECHO_BYTES, value)?.await
		}

		/// Echoes an encoded JSON object through the native JSON codec.
		pub async fn echo_object(self, json: &[u8]) -> Result<Bytes, Error> {
			self.0.call(ECHO_OBJECT, json)?.await
		}
	}
}

/// The Linux side, a quick Rust handler the runner answers on its own
/// thread, as the Swift and Kotlin modules answer on theirs.
///
/// The guest waits on leptoskit's own frame clock, which the runner drives
/// from GTK's, so [`NEXT_FRAME`] answers `Unavailable` here.
#[cfg(not(target_arch = "wasm32"))]
pub mod desktop {
	use leptoskit_bridge::Bytes;
	use leptoskit_bridge::Error;
	use leptoskit_bridge::MethodId;

	use super::*;

	/// The `arena` plugin for desktop runners.
	#[derive(Debug, Default)]
	pub struct Arena;

	impl leptoskit_bridge::Plugin for Arena {
		fn name(&self) -> &'static str {
			NAME
		}

		fn methods(&self) -> &'static [MethodId] {
			METHODS
		}

		fn invoke(&mut self, method: MethodId, payload: Bytes) -> Result<Bytes, Error> {
			match method {
				SCENARIO => Ok(Bytes::from(scenario(std::env::args()).into_bytes())),
				REPORT => {
					let lines =
						std::str::from_utf8(&payload).map_err(|_| Error::InvalidArgument)?;
					report(lines);
					Ok(Bytes::new())
				}

				ECHO_NONE if payload.is_empty() => Ok(Bytes::new()),
				ADD_ONE => {
					let value: [u8; 4] = payload
						.as_ref()
						.try_into()
						.map_err(|_| Error::InvalidArgument)?;
					let next = i32::from_le_bytes(value).wrapping_add(1);
					Ok(Bytes::copy_from_slice(&next.to_le_bytes()))
				}
				ECHO_STRING => {
					let value =
						std::str::from_utf8(&payload).map_err(|_| Error::InvalidArgument)?;
					Ok(Bytes::copy_from_slice(value.as_bytes()))
				}
				ECHO_BYTES => Ok(payload),
				ECHO_OBJECT => echo_object(&payload).map(Bytes::from),
				ECHO_NONE => Err(Error::InvalidArgument),
				_ => Err(Error::Unavailable),
			}
		}
	}

	/// The value after `--scenario` in `arguments`, or nothing.
	fn scenario(arguments: impl Iterator<Item = String>) -> String {
		let mut arguments = arguments.skip_while(|argument| argument != "--scenario");
		arguments.next();
		arguments.next().unwrap_or_default()
	}

	/// Standard output, where the harness reads desktop reports.
	fn report(lines: &str) {
		use std::io::Write;

		let mut out = std::io::stdout().lock();
		// The harness polls the pipe, so each report goes out at once. A
		// closed pipe leaves no one to read it.
		let _ = writeln!(out, "{lines}").and_then(|()| out.flush());
	}

	/// Decodes a JSON object and encodes it again.
	fn echo_object(json: &[u8]) -> Result<Vec<u8>, Error> {
		let object: serde_json::Map<String, serde_json::Value> =
			serde_json::from_slice(json).map_err(|_| Error::InvalidArgument)?;
		serde_json::to_vec(&object).map_err(|_| Error::Native)
	}

	#[cfg(test)]
	mod tests {
		use leptoskit_bridge::Plugin;

		use super::*;

		fn call(method: MethodId, payload: &[u8]) -> Result<Vec<u8>, Error> {
			Arena
				.invoke(method, Bytes::copy_from_slice(payload))
				.map(|bytes| bytes.to_vec())
		}

		#[test]
		fn the_scenario_follows_its_flag() {
			fn arguments(list: &[&str]) -> std::vec::IntoIter<String> {
				list.iter()
					.map(|argument| (*argument).to_owned())
					.collect::<Vec<_>>()
					.into_iter()
			}

			assert_eq!(
				scenario(arguments(&["arena", "--scenario", "ticker", "--lane", "a"])),
				"ticker"
			);
			assert_eq!(scenario(arguments(&["arena"])), "");
			assert_eq!(scenario(arguments(&["arena", "--scenario"])), "");
		}

		#[test]
		fn the_echo_methods_answer_like_the_native_modules() {
			assert_eq!(call(ECHO_NONE, b""), Ok(vec![]));
			assert_eq!(call(ECHO_NONE, b"x"), Err(Error::InvalidArgument));
			assert_eq!(
				call(ADD_ONE, &41_i32.to_le_bytes()),
				Ok(42_i32.to_le_bytes().to_vec())
			);
			assert_eq!(call(ADD_ONE, b"no"), Err(Error::InvalidArgument));
			assert_eq!(
				call(ECHO_STRING, "héllo".as_bytes()),
				Ok("héllo".as_bytes().to_vec())
			);
			assert_eq!(call(ECHO_BYTES, &[0, 255, 7]), Ok(vec![0, 255, 7]));
			assert_eq!(
				call(ECHO_OBJECT, br#"{"id":7,"tags":["a"]}"#),
				Ok(br#"{"id":7,"tags":["a"]}"#.to_vec())
			);
			assert_eq!(call(ECHO_OBJECT, b"[1]"), Err(Error::InvalidArgument));

			assert_eq!(call(NEXT_FRAME, b""), Err(Error::Unavailable));
		}
	}
}

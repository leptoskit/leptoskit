//! The app's lifecycle: whether the person can see and use it.
//!
//! A host that knows its app's lifecycle tells two readers about it:
//!
//! - Rust plugins read [`AppLifecycle`], from [`AppContext::lifecycle`]. The
//!   host writes it on the platform's own callback, before anything else runs,
//!   so a plugin that must not use a device while nobody sees the app (the
//!   camera, above all) asks it at the moment it matters.
//! - The guest asks the reserved [`LIFECYCLE_PLUGIN`] for the state, or waits
//!   for it to change. Like the display frame clock in [`crate::frame`], this
//!   is a plugin on the ordinary bridge rather than a new Wasm import: a bundle
//!   that uses it still loads on a host built before it existed, where the
//!   plugin does not resolve and the guest receives
//!   [`Error::Unavailable`](crate::Error::Unavailable).
//!
//! [`AppContext::lifecycle`]: crate::AppContext::lifecycle

use std::sync::Arc;
use std::sync::atomic::AtomicU8;
use std::sync::atomic::Ordering;

use leptoskit_log::target;

use crate::MethodId;

/// The reserved plugin name a host that knows its lifecycle registers.
pub const LIFECYCLE_PLUGIN: &str = "leptoskit.lifecycle";

/// Answers with the current [`AppState`].
pub const STATE: MethodId = MethodId(0);

/// Takes an [`AppState`] and answers with the first state that isn't it: at
/// once when the app is already in another, or when it next changes.
pub const CHANGED: MethodId = MethodId(1);

/// Whether the person can see and use the app.
///
/// | State                    | iOS                              | Android           | Browser           |
/// | ------------------------ | -------------------------------- | ----------------- | ----------------- |
/// | [`AppState::Active`]     | the scene is active              | activity resumed  | the page is shown |
/// | [`AppState::Inactive`]   | foreground, but not active       | activity paused   | (never)           |
/// | [`AppState::Background`] | background, or no longer a scene | activity stopped  | the page is hidden |
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum AppState {
	/// On screen and receiving input.
	#[default]
	Active = 0,
	/// On screen, at least in part, but not receiving input: behind a system
	/// permission dialog, in the app switcher, or beside another app.
	Inactive = 1,
	/// Not on screen.
	Background = 2,
}

impl AppState {
	/// Whether any of the app is on screen: every state but
	/// [`AppState::Background`].
	#[must_use]
	pub const fn is_visible(self) -> bool {
		!matches!(self, Self::Background)
	}

	/// The wire form, also the number platform hosts pass.
	#[must_use]
	pub const fn code(self) -> u8 {
		self as u8
	}

	/// Reads [`AppState::code`] back, or `None` for a number that isn't a
	/// state.
	#[must_use]
	pub const fn from_code(code: u8) -> Option<Self> {
		match code {
			0 => Some(Self::Active),
			1 => Some(Self::Inactive),
			2 => Some(Self::Background),
			_ => None,
		}
	}

	/// Reads a payload of one [`AppState::code`].
	#[must_use]
	pub const fn decode(bytes: &[u8]) -> Option<Self> {
		match bytes {
			[code] => Self::from_code(*code),
			_ => None,
		}
	}
}

/// One app's lifecycle state, shared by its host, which writes it, and its Rust
/// plugins, which read it from any thread.
///
/// A host that never writes it leaves it [`AppState::Active`]: plugins there
/// behave as they did before it existed.
#[derive(Debug, Clone, Default)]
pub struct AppLifecycle(Arc<AtomicU8>);

impl AppLifecycle {
	/// The newest state the host reported.
	#[must_use]
	pub fn state(&self) -> AppState {
		// Only `set` writes it, so it always holds a state; anything else
		// counts as not visible.
		AppState::from_code(self.0.load(Ordering::Acquire)).unwrap_or(AppState::Background)
	}

	/// Records the platform's state, and logs the change. Returns whether it
	/// is a change.
	pub fn set(&self, state: AppState) -> bool {
		let before = self.0.swap(state.code(), Ordering::AcqRel);
		let changed = before != state.code();

		if changed {
			log::info!(
				target: target::BRIDGE,
				"app lifecycle: {:?} -> {state:?}",
				AppState::from_code(before).unwrap_or(AppState::Background)
			);
		}

		changed
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn every_state_round_trips_and_nothing_else_decodes() {
		for state in [AppState::Active, AppState::Inactive, AppState::Background] {
			assert_eq!(AppState::decode(&[state.code()]), Some(state));
		}

		assert_eq!(AppState::decode(&[3]), None);
		assert_eq!(AppState::decode(&[]), None);
		assert_eq!(AppState::decode(&[0, 0]), None);
	}

	#[test]
	fn only_the_background_is_out_of_sight() {
		assert!(AppState::Active.is_visible());
		assert!(AppState::Inactive.is_visible());
		assert!(!AppState::Background.is_visible());
	}

	#[test]
	fn an_unreported_lifecycle_is_active_and_clones_share_one_state() {
		let host = AppLifecycle::default();
		let plugin = host.clone();
		assert_eq!(plugin.state(), AppState::Active);
		assert!(host.set(AppState::Background));
		assert!(!host.set(AppState::Background));
		assert_eq!(plugin.state(), AppState::Background);
	}
}

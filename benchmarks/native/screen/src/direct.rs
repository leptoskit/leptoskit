//! Direct-native entry points for the screen benchmark: mounts the exact same
//! `ticker`, `cards`, and `feed` views directly onto [`DirectHost`] with zero
//! WebAssembly runtime or wire serialization.

use leptoskit_native::DirectHost;
use leptoskit_native::HeadlessBackend;

use crate::Screen;
use crate::Step;

/// Resets the screen state to the initial ticker frame and returns a fresh
/// [`DirectHost`] ready for [`DirectHost::start`].
#[must_use]
pub fn mount() -> DirectHost<HeadlessBackend> {
	crate::SCREEN.with_borrow_mut(|screen| *screen = Screen::Ticker(0));
	DirectHost::headless(crate::screen)
}

/// Applies `step` and renders the updated tree on `host`, mirroring
/// `abi::leptoskit_event`.
pub fn step(host: &mut DirectHost<HeadlessBackend>, step: Step) {
	assert!(crate::apply(step), "direct screen rejected benchmark step");
	host.render().expect("direct screen renders cleanly");
}

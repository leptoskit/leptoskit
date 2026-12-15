//! The screen guest: the arena's `ticker`, `mount`, and `autoscroll` screens
//! rendered through the element tree a shipped app uses, on a device and in
//! the browser alike.
//!
//! The hand-written guest beside it calls the rendering ABI directly, so it
//! measures the ABI. This one measures the layer above: `Element` builders,
//! Tailwind resolution, the retained tree, reconciliation, and the wire
//! format — the work a real leptoskit app does per frame.
//!
//! Two Wasm builds share [`scenes`]:
//!
//! - `guest` (the default) is the native Wasm guest the native-layer bench
//!   embeds. Events drive the steps, so the harness needs no second entry
//!   point: `Press` ticks the ticker one frame (300 tiles rewritten), `Change`
//!   creates 1,000 cards, `Submit` marks every tenth card, `Focus` clears the
//!   cards, and `Blur` shows the feed, 10,000 items in a virtual list. A
//!   `Scroll` reaches the feed's own scroll handler, the way a platform's
//!   scroll view reports a move, and the feed renders the window at the new
//!   offset.
//! - `web` renders the same screens through the `leptoskit_web` DOM renderer, with a
//!   `step` export the browser harness calls by name.
//!
//! `benchmarks/native` also compiles [`scenes`] straight into the native host
//! binary on `DirectHost` without altering this crate's `cdylib` LTO profile.
#![cfg(target_arch = "wasm32")]
#![cfg_attr(feature = "guest", allow(unsafe_code))] // Exported C names form the interpreter's entry points.

#[cfg(feature = "guest")]
mod abi;
mod scenes;
#[cfg(feature = "web")]
mod web;

pub use scenes::FEED_ITEM_HEIGHT;
pub use scenes::FEED_ITEMS;
pub use scenes::FEED_OVERSCAN;
pub use scenes::Step;
pub use scenes::apply;
pub(crate) use scenes::screen;

pub(crate) fn host_unchanged() {
	#[cfg(feature = "guest")]
	leptoskit_native::guest::unchanged();
}

pub(crate) fn host_viewport_height() -> Option<f64> {
	#[cfg(feature = "web")]
	{
		web::viewport_height()
	}
	#[cfg(not(feature = "web"))]
	{
		leptoskit_native::guest::viewport().map(|(_, height)| f64::from(height))
	}
}

pub(crate) fn host_changed() {
	#[cfg(feature = "web")]
	web::changed();
}

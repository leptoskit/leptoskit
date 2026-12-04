//! The browser extension: the popup opens the home screen, and the
//! background worker answers messages from it.
//!
//! `[extension]` in `leptoskit.toml` lists the surfaces; each opens one of the
//! app's routes. `leptoskit build --platform extension` packages them for
//! Chromium and Firefox.

use leptoskit::extension::Background;
use leptoskit::extension::Surface;
use leptoskit::prelude::Element;

use crate::Counter;

/// Renders a surface. This app has one screen, so every surface shows it.
pub fn main(_surface: Surface) -> impl Fn() -> Element + Send + Sync + 'static {
	use leptoskit::reactive::Get as _;
	use leptoskit::reactive::RwSignal;
	use leptoskit::reactive::Update as _;

	let changed = RwSignal::new(0_u32);
	let state = Counter::default()
		.on_change(move || changed.update(|value| *value = value.wrapping_add(1)));
	let navigation = crate::routes::Navigation::new(crate::routes::Route::Home);

	move || {
		changed.get();
		leptoskit::reactive::provide_context(state.clone());
		navigation.render()
	}
}

/// Registers the worker's handlers. Any surface can ask it something with
/// `leptoskit::extension::runtime::send`.
pub fn background(worker: &Background) {
	worker.on_message(
		|message: String, _sender| async move { format!("The worker heard: {message}") },
	);
}

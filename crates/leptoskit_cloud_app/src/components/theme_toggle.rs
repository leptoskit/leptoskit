//! The top bar's light and dark switch (`docs/agents/cloud-design.md` §3).
//!
//! One press flips the console between light and dark. Until someone
//! presses it, the console follows the device. The icon is the appearance
//! you're looking at, a sun on paper and a moon on ink, chosen with `dark:`
//! classes, so it is right from the server's first page on. The button's name
//! says what pressing it does, which needs the device's setting while the
//! choice is the device's, and only the browser knows that.
//!
//! The browser remembers the choice in local storage ([`start`]) and puts it
//! back once the page is live. The server can't know it, so a page whose
//! choice differs from the device shows the device's appearance until the
//! console's Wasm loads (§19, gap 14).

use leptoskit::appearance::Appearance;
use leptoskit::native::Role;
use leptoskit::prelude::*;
use leptoskit::reactive::Signal;
use leptoskit::reactive::use_context;

use super::focus_ring;
use super::icon;
use crate::console::Console;
use crate::style;

/// Light: a sun, drawn by hand, its rays uneven.
pub const ICON_SUN: &str = "M12 7.7c2.5-.1 4.4 1.9 4.3 4.4-.1 2.4-2 4.3-4.4 4.2-2.4 \
                            0-4.3-2-4.2-4.4.1-2.3 1.9-4.1 4.6-4.3|M12 2.6v2.2|M12.1 19.3v2.1|M2.7 \
                            12.1h2.1|M19.2 11.9h2.2|M5.3 5.4l1.5 1.5|M17.2 17.1l1.6 1.6|M5.4 \
                            18.7l1.5-1.5|M17.3 6.8l1.5-1.6";

/// Dark: a crescent moon and a small star, drawn by hand.
pub const ICON_MOON: &str = "M9.4 3.3C5.8 4.5 3.2 7.9 3.2 12c0 5 4 8.9 8.9 8.9 3.8 0 7-2.3 \
                             8.3-5.6c-1 .4-2.1.6-3.2.6-4.6 0-8.3-3.7-8.3-8.3 0-1.6.2-3.1 \
                             1.1-4.4|M17.2 3.6v2.6|M15.9 4.9h2.6";

/// Where the browser keeps the choice: a namespace of its local storage and
/// the key in it.
const STORAGE: (&str, &str) = ("leptoskit-cloud", "appearance");

/// What the console shows: dark when the choice says so, or when the choice
/// is the device's and the device is dark.
#[must_use]
pub const fn shows_dark(chosen: Appearance, device_dark: bool) -> bool {
	chosen.is_dark(device_dark)
}

/// The choice one press makes from `showing_dark`: always one appearance or
/// the other, never back to the device's.
#[must_use]
pub const fn next(showing_dark: bool) -> Appearance {
	if showing_dark {
		Appearance::Light
	} else {
		Appearance::Dark
	}
}

/// The button's name: what pressing it does.
#[must_use]
pub const fn label(showing_dark: bool) -> &'static str {
	if showing_dark {
		"Switch to light appearance"
	} else {
		"Switch to dark appearance"
	}
}

/// Whether the device is dark, once the page is live in a browser: never
/// before, so the server's page and the browser's first render agree.
#[derive(Clone, Copy)]
struct DeviceDark(Signal<bool>);

/// What only the browser can do: follow the device's setting, and put back
/// the choice it remembered. Call it once, in the browser, inside the
/// console's reactive owner.
pub fn start(console: &Console) {
	#[cfg(all(target_arch = "wasm32", feature = "hydrate"))]
	{
		use leptoskit::reactive::Effect;
		use leptoskit::reactive::provide_context;

		let mounted = console.mounted;
		let preferred = leptoskit_use::web::use_preferred_dark();
		provide_context(DeviceDark(Signal::derive(move || {
			mounted.get() && preferred.get()
		})));

		// After the first render, which has to match the server's page.
		Effect::new(move |_| {
			if let Some(chosen) = remembered() {
				leptoskit::appearance::set(chosen);
			}
		});

		// A phone's browser bar takes the top bar's surface in the appearance
		// on screen, the switch's choice included, not only the device's.
		Effect::new(move |_| {
			let dark = shows_dark(leptoskit::appearance::get(), mounted.get() && preferred.get());
			let surface = style::surface(if dark {
				style::Appearance::Dark
			} else {
				style::Appearance::Light
			});
			if let Some(document) = web_sys::window().and_then(|window| window.document()) {
				for scheme in ["light", "dark"] {
					let selector = format!("meta[name=theme-color][media*={scheme}]");
					if let Ok(Some(meta)) = document.query_selector(&selector) {
						let _ = meta.set_attribute("content", surface);
					}
				}
			}
		});

		touch_feedback();
	}

	#[cfg(not(all(target_arch = "wasm32", feature = "hydrate")))]
	let _ = console;
}

/// Safari on iOS draws `:active` (a press's feedback) only on a page that
/// listens for touches: a passive listener that does nothing turns it on.
#[cfg(all(target_arch = "wasm32", feature = "hydrate"))]
fn touch_feedback() {
	use wasm_bindgen::JsCast as _;

	let Some(document) = web_sys::window().and_then(|window| window.document()) else {
		return;
	};
	let nothing = wasm_bindgen::closure::Closure::<dyn Fn()>::new(|| {});
	let options = web_sys::AddEventListenerOptions::new();
	options.set_passive(true);
	let _ = document.add_event_listener_with_callback_and_add_event_listener_options(
		"touchstart",
		nothing.as_ref().unchecked_ref(),
		&options,
	);
	nothing.forget();
}

#[cfg(all(target_arch = "wasm32", feature = "hydrate"))]
fn storage() -> Option<leptoskit_use::LocalStorage<String>> {
	leptoskit_use::LocalStorage::new(STORAGE.0).ok()
}

/// The choice this browser remembered, if it has one it can read.
#[cfg(all(target_arch = "wasm32", feature = "hydrate"))]
fn remembered() -> Option<Appearance> {
	use leptoskit_use::Storage as _;

	storage()?.get(STORAGE.1).ok()??.parse().ok()
}

/// Keeps `chosen` for this browser's next visit. Storage can be off (a
/// private window, a full quota); then the choice lasts until the page
/// reloads, as it would without storage, and there's nothing more to tell
/// the person.
fn remember(chosen: Appearance) {
	#[cfg(all(target_arch = "wasm32", feature = "hydrate"))]
	{
		use leptoskit_use::Storage as _;

		if let Some(storage) = storage() {
			let _ = storage.set(STORAGE.1, &chosen.as_str().to_owned());
		}
	}

	#[cfg(not(all(target_arch = "wasm32", feature = "hydrate")))]
	let _ = (chosen, STORAGE);
}

/// The switch, for the top bar: a 44px target with the console's focus ring.
pub fn theme_toggle(console: &Console) -> Element {
	let device_dark = use_context::<DeviceDark>().is_some_and(|DeviceDark(dark)| dark.get());
	let showing_dark = shows_dark(leptoskit::appearance::get(), device_dark);

	let button = Pressable(label(showing_dark))
		.role(Role::Button)
		.class(style::TARGET)
		.class(
			"rounded-lg text-[var(--cloud-ink-2)] cursor-pointer hover:bg-[var(--cloud-sunken)] \
			 active:bg-[var(--cloud-sunken)]",
		)
		.on_press(move || {
			let chosen = next(showing_dark);
			leptoskit::appearance::set(chosen);
			remember(chosen);
		})
		.child(View().class("flex dark:hidden").child(icon(ICON_SUN)))
		.child(View().class("hidden dark:flex").child(icon(ICON_MOON)));

	// Centred in the top bar, like the chips and the avatar beside it.
	View()
		.class("self-center")
		.child(focus_ring(console.focus, "theme-toggle", button))
}

/// The switch with its words, for a page's own list: what it does, beside
/// the sun or moon.
pub fn theme_switch(console: &Console) -> Element {
	let device_dark = use_context::<DeviceDark>().is_some_and(|DeviceDark(dark)| dark.get());
	let showing_dark = shows_dark(leptoskit::appearance::get(), device_dark);

	let button = Pressable(label(showing_dark))
		.role(Role::Button)
		.class(style::BUTTON_SECONDARY)
		.class("self-start")
		.on_press(move || {
			let chosen = next(showing_dark);
			leptoskit::appearance::set(chosen);
			remember(chosen);
		})
		.child(View().class("flex dark:hidden").child(icon(ICON_SUN)))
		.child(View().class("hidden dark:flex").child(icon(ICON_MOON)))
		.child(Text(label(showing_dark)));

	focus_ring(console.focus, "theme-switch", button)
}

#[cfg(test)]
mod tests {
	use leptoskit::appearance::Appearance;
	use leptoskit::native::PathData;

	use super::*;

	#[test]
	fn both_icons_parse() {
		for icon in [ICON_SUN, ICON_MOON] {
			for part in icon.split('|') {
				assert!(PathData::parse(part).is_ok(), "{part}");
			}
		}
	}

	#[test]
	fn one_press_flips_what_shows() {
		for (chosen, device_dark, showing_dark) in [
			(Appearance::System, false, false),
			(Appearance::System, true, true),
			(Appearance::Light, true, false),
			(Appearance::Dark, false, true),
		] {
			assert_eq!(shows_dark(chosen, device_dark), showing_dark);
			assert_eq!(
				shows_dark(next(showing_dark), device_dark),
				!showing_dark,
				"{chosen:?} on a {} device",
				if device_dark { "dark" } else { "light" }
			);
		}
	}

	#[test]
	fn the_name_says_what_pressing_does() {
		assert_eq!(label(false), "Switch to dark appearance");
		assert_eq!(label(true), "Switch to light appearance");
	}
}

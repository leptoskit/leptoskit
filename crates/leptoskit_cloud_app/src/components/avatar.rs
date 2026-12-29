//! `avatar`: a project's or an organisation's logo, or a person's picture,
//! wherever the console shows one, with the first letter of its name when
//! there's none.
//!
//! It's always beside the name it stands for, so it's hidden from screen
//! readers and never the only label. The letter is drawn under the
//! picture, and in the browser [`hide_broken_pictures`] hides a picture
//! that doesn't load, so the letter shows instead of the browser's broken
//! image. A picture sits on a white plate in both appearances, so a logo
//! drawn in dark ink on a clear ground reads on the dark theme too.

use leptoskit::prelude::*;

/// What an avatar stands for, which gives it its shape.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Subject {
	/// A project or an organisation: a rounded square.
	Logo,
	/// A person: a circle.
	Person,
}

/// The first letter of `name`, as an avatar draws it: in capitals, or a
/// middle dot for a name with no letters.
#[must_use]
pub fn initial(name: &str) -> String {
	name.chars()
		.find(|character| character.is_alphanumeric())
		.map_or_else(|| "·".to_owned(), |first| first.to_uppercase().collect())
}

/// The avatar of `name`, `size` pixels a side: `picture` when there is one,
/// over the first letter of `name`.
#[must_use]
pub fn avatar(subject: Subject, name: &str, picture: Option<&str>, size: u16) -> Element {
	// Corners in proportion: a 20px rail tile keeps the 4px it had.
	let corners = match subject {
		Subject::Logo => format!("rounded-[{}px]", (size / 5).max(4)),
		Subject::Person => "rounded-full".to_owned(),
	};
	// The letter a little over half the side, as the top bar's was.
	let letter = format!("text-[{}px] leading-none", (size * 11 / 20).max(11));

	View()
		.class(format!(
			"relative h-[{size}px] w-[{size}px] shrink-0 items-center justify-center overflow-hidden"
		))
		.class(corners.clone())
		.class("border border-[var(--cloud-line-strong)] bg-[var(--cloud-sunken)]")
		.aria_hidden(true)
		.test_id("avatar")
		.child(
			Text(initial(name))
				.class(letter)
				.class("text-[var(--cloud-ink)]")
				.test_id("avatar-letter"),
		)
		.children(picture.map(|picture| {
			Image(picture.to_owned())
				.class("absolute inset-0 h-full w-full bg-[#ffffff]")
				.class(corners)
				.test_id("avatar-picture")
		}))
}

/// Once the page is live, hides every decorative picture (`alt=""`) that
/// fails to load, and shows it again when a new one loads in its place:
/// a browser draws a broken picture's icon over what's behind it, and
/// nothing in a picture with no words is worth that. Off the browser,
/// nothing happens.
pub fn hide_broken_pictures() {
	#[cfg(all(target_arch = "wasm32", feature = "hydrate"))]
	browser::hide_broken_pictures();
}

#[cfg(all(target_arch = "wasm32", feature = "hydrate"))]
mod browser {
	use wasm_bindgen::JsCast as _;
	use wasm_bindgen::closure::Closure;

	fn shown(image: &web_sys::HtmlImageElement, shown: bool) {
		let style = image.style();
		let _ = if shown {
			style.remove_property("visibility").map(drop)
		} else {
			style.set_property("visibility", "hidden")
		};
	}

	fn decorative(target: Option<web_sys::EventTarget>) -> Option<web_sys::HtmlImageElement> {
		target?
			.dyn_into::<web_sys::HtmlImageElement>()
			.ok()
			.filter(|image| image.alt().is_empty())
	}

	pub(super) fn hide_broken_pictures() {
		let Some(document) = web_sys::window().and_then(|window| window.document()) else {
			return;
		};

		// Those that failed before the page went live.
		if let Ok(images) = document.query_selector_all("img[alt='']") {
			for index in 0..images.length() {
				let image = images
					.item(index)
					.and_then(|node| node.dyn_into::<web_sys::HtmlImageElement>().ok());

				if let Some(image) =
					image.filter(|image| image.complete() && image.natural_width() == 0)
				{
					shown(&image, false);
				}
			}
		}

		// Neither event bubbles, so they're caught on their way down.
		let on_event = Closure::<dyn FnMut(web_sys::Event)>::new(|event: web_sys::Event| {
			if let Some(image) = decorative(event.target()) {
				shown(&image, event.type_() == "load");
			}
		});

		for kind in ["error", "load"] {
			let _ = document.add_event_listener_with_callback_and_bool(
				kind,
				on_event.as_ref().unchecked_ref(),
				true,
			);
		}

		// The page's for as long as it's open.
		on_event.forget();
	}
}

#[cfg(test)]
mod tests {
	use super::initial;

	#[test]
	fn the_letter_is_the_first_one_in_capitals() {
		assert_eq!(initial("acme"), "A");
		assert_eq!(initial("  émile"), "É");
		assert_eq!(initial("2048 games"), "2");
		assert_eq!(initial("—"), "·");
		assert_eq!(initial(""), "·");
	}
}

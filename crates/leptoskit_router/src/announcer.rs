//! Saying where a person has got to when the page changes without loading.
//!
//! A browser has a screen reader say the title of a page it loads. When the
//! router swaps the screen instead, nothing is loaded and nothing is said, so
//! someone who doesn't see the screen can't tell that the link worked.

use std::cell::Cell;

use wasm_bindgen::JsCast;
use wasm_bindgen::closure::Closure;
use web_sys::Document;
use web_sys::HtmlElement;

use crate::Href;

/// How long to wait before each look at the page, in milliseconds. A screen
/// reader also has to know the region before its words change.
const LOOK_AFTER: i32 = 100;

/// How often to look for the new screen, which may be waiting for its data.
const LOOKS: u32 = 10;

/// What names a screen besides its title.
const HEADING: &str = "h1, [role=heading][aria-level='1']";

/// The polite region, shared with `leptoskit_plugin_accessibility`.
const REGION: &str = "lk-announcer-polite";

/// Out of sight, and still in what a screen reader reads.
const UNSEEN: [(&str, &str); 8] = [
	("position", "absolute"),
	("width", "1px"),
	("height", "1px"),
	("margin", "-1px"),
	("overflow", "hidden"),
	("clip-path", "inset(50%)"),
	("white-space", "nowrap"),
	("border", "0"),
];

thread_local! {
	/// Counts navigations, so only the last of several is said.
	static LATEST: Cell<u64> = const { Cell::new(0) };

	/// Counts looks, so a test knows how far the last navigation has got.
	#[cfg(test)]
	static LOOKED: Cell<u32> = const { Cell::new(0) };
}

/// What a page calls itself.
struct Names {
	title: String,
	heading: Option<String>,
}

impl Names {
	fn of(document: &Document) -> Self {
		let heading = document
			.query_selector(HEADING)
			.ok()
			.flatten()
			.and_then(|heading| {
				heading
					.get_attribute("aria-label")
					.or_else(|| heading.text_content())
			})
			.map(|words| words.split_whitespace().collect::<Vec<_>>().join(" "))
			.filter(|words| !words.is_empty());

		Self {
			title: document.title(),
			heading,
		}
	}

	/// The name of the page someone came to from `left`: its title if it has
	/// one of its own, else its heading. A page that waits for its data may
	/// have neither yet.
	fn new_since(&self, left: &Self) -> Option<&str> {
		if self.title != left.title {
			return Some(&self.title);
		}

		self.heading
			.as_deref()
			.filter(|_| self.heading != left.heading)
	}
}

/// Has a screen reader say the name of the screen at `to` once it shows. Call
/// it before the route changes from `from`. A change of the query alone, such
/// as a filter, stays on the screen and says nothing.
pub(crate) fn announce(from: &Href, to: &Href) {
	if from.path() == to.path() {
		return;
	}

	let Some(document) = document() else {
		return;
	};
	let latest = LATEST.get() + 1;
	LATEST.set(latest);

	if let Some(region) = region(&document) {
		region.set_text_content(None);
	}

	look(latest, Names::of(&document), LOOKS, false);
}

/// Waits, and says the name of the new screen once it had one of its own at
/// two looks. That leaves an app the time to focus the screen's heading, which
/// a screen reader says too, so nothing is said twice. The last look says what
/// there is, because two screens may share a name.
fn look(latest: u64, left: Names, looks: u32, found: bool) {
	let again = Closure::once_into_js(move || {
		let Some(document) = document().filter(|_| LATEST.get() == latest) else {
			return;
		};
		#[cfg(test)]
		LOOKED.set(LOOKED.get() + 1);
		let names = Names::of(&document);
		let name = names.new_since(&left);

		if looks > 1 && !(found && name.is_some()) {
			let found = name.is_some();
			return look(latest, left, looks - 1, found);
		}

		if heading_has_focus(&document) {
			return;
		}

		let name = name.unwrap_or_else(|| names.heading.as_ref().unwrap_or(&names.title));

		if let Some(region) = region(&document) {
			region.set_text_content(Some(name));
		}
	});

	if let Some(window) = web_sys::window() {
		let _ = window.set_timeout_with_callback_and_timeout_and_arguments_0(
			again.unchecked_ref(),
			LOOK_AFTER,
		);
	}
}

fn heading_has_focus(document: &Document) -> bool {
	document
		.active_element()
		.is_some_and(|focused| focused.matches(HEADING).unwrap_or(false))
}

/// The region, made the first time and at the end of the page.
fn region(document: &Document) -> Option<HtmlElement> {
	let body = document.body()?;

	if let Some(region) = document.get_element_by_id(REGION) {
		if region.parent_element().as_ref() == Some(&body) {
			return region.dyn_into().ok();
		}

		// It was in a dialog, which the navigation closes.
		region.remove();
	}

	let region: HtmlElement = document.create_element("div").ok()?.dyn_into().ok()?;
	region.set_id(REGION);
	region.set_attribute("aria-live", "polite").ok()?;

	for (name, value) in UNSEEN {
		region.style().set_property(name, value).ok()?;
	}

	body.append_child(&region).ok()?;

	Some(region)
}

fn document() -> Option<Document> {
	web_sys::window()?.document()
}

#[cfg(test)]
mod tests {
	use wasm_bindgen_futures::JsFuture;
	use wasm_bindgen_test::wasm_bindgen_test;
	use wasm_bindgen_test::wasm_bindgen_test_configure;

	use super::*;

	wasm_bindgen_test_configure!(run_in_browser);

	/// How long until a test asks again whether the page was looked at. The
	/// next look comes later than that, however slow the machine is.
	const ASK_AFTER: i32 = LOOK_AFTER / 10;

	async fn sleep(milliseconds: i32) {
		let time = js_sys::Promise::new(&mut |done, _| {
			web_sys::window()
				.unwrap()
				.set_timeout_with_callback_and_timeout_and_arguments_0(&done, milliseconds)
				.unwrap();
		});
		JsFuture::from(time).await.unwrap();
	}

	/// Lets the page be looked at this many times more.
	async fn wait(looks: u32) {
		let until = LOOKED.get() + looks;

		for _ in 0..1000 {
			if LOOKED.get() >= until {
				return;
			}

			sleep(ASK_AFTER).await;
		}

		panic!("the page was looked at {} times, not {until}", LOOKED.get());
	}

	fn href(path: &str, query: &[(&str, String)]) -> Href {
		Href::from_parts(crate::Pattern::new(&[]), &[path.to_owned()], query)
	}

	fn said() -> String {
		let region = document().unwrap().get_element_by_id(REGION);

		region
			.and_then(|region| region.text_content())
			.unwrap_or_default()
	}

	/// One test, because it changes the page it runs in.
	#[wasm_bindgen_test]
	async fn a_screen_reader_hears_which_screen_shows() {
		let document = document().unwrap();
		let heading = document.create_element("h1").unwrap();
		heading.set_text_content(Some("Rooms"));
		document.body().unwrap().append_child(&heading).unwrap();
		document.set_title("Hotel");
		let (rooms, room, bill) = (href("rooms", &[]), href("room", &[]), href("bill", &[]));

		// The title stays, so the heading names the screen. It takes a while
		// to arrive.
		announce(&rooms, &room);
		heading.set_text_content(None);
		wait(2).await;
		assert_eq!(said(), "");
		heading.set_text_content(Some("Room 12,\n\tsea view"));
		wait(1).await;
		assert_eq!(said(), "");
		wait(1).await;
		assert_eq!(said(), "Room 12, sea view");

		// A title of its own comes first, and only the last of two
		// navigations is said.
		announce(&room, &rooms);
		announce(&rooms, &bill);
		assert_eq!(said(), "");
		heading.set_text_content(Some("Your bill"));
		document.set_title("Bill – Hotel");
		wait(2).await;
		assert_eq!(said(), "Bill – Hotel");

		// A filter stays on the screen.
		announce(&bill, &href("bill", &[("paid", "yes".to_owned())]));
		sleep(3 * LOOK_AFTER).await;
		assert_eq!(said(), "Bill – Hotel");

		// Two screens with one name: it is said once it can't change any more.
		announce(&bill, &room);
		wait(2).await;
		assert_eq!(said(), "");
		wait(LOOKS - 2).await;
		assert_eq!(said(), "Your bill");

		// An app that moves focus to the heading has it said already.
		announce(&room, &rooms);
		heading.set_text_content(Some("Rooms"));
		wait(1).await;
		heading.set_attribute("tabindex", "-1").unwrap();
		let focused: HtmlElement = heading.clone().dyn_into().unwrap();
		focused.focus().unwrap();
		wait(1).await;
		assert_eq!(said(), "");

		// Nobody sees the region, and there is one.
		let region = document.get_element_by_id(REGION).unwrap();
		assert_eq!(region.client_width(), 1);
		assert_eq!(
			document.query_selector_all("[aria-live]").unwrap().length(),
			1
		);
		heading.remove();
	}
}

//! The settings a browser tells a page, and announcements through two live
//! regions at the end of the page.
//!
//! A browser never says whether a screen reader is running, or that someone
//! prefers bold text. The text scale is the browser's own font size setting,
//! which zooming doesn't change.

use std::cell::RefCell;
use std::convert::Infallible;
use std::rc::Rc;

use futures::channel::oneshot;
use wasm_bindgen::JsCast;
use web_sys::Document;
use web_sys::HtmlElement;
use web_sys::MediaQueryList;
use web_sys::Window;

use super::*;

const REDUCE_MOTION: &str = "all and (prefers-reduced-motion: reduce)";
const INCREASE_CONTRAST: &str = "all and (prefers-contrast: more)";
const REDUCE_TRANSPARENCY: &str = "all and (prefers-reduced-transparency: reduce)";

/// The font size browsers start with, in CSS pixels.
const USUAL_FONT_SIZE: f32 = 16.0;

/// A screen reader has to know a region before what it says changes, and
/// hears a sentence it was just told only once the region was empty.
const SETTLE_MILLISECONDS: u32 = 100;

/// Out of sight, and still in what a screen reader reads.
const HIDDEN: [(&str, &str); 8] = [
	("position", "absolute"),
	("width", "1px"),
	("height", "1px"),
	("margin", "-1px"),
	("overflow", "hidden"),
	("clip-path", "inset(50%)"),
	("white-space", "nowrap"),
	("border", "0"),
];

fn window() -> Result<Window, Error> {
	web_sys::window().ok_or(Error::Unavailable)
}

fn query(window: &Window, query: &str) -> Option<MediaQueryList> {
	window.match_media(query).ok().flatten()
}

/// Whether a preference is on, or `None` in a browser without it, where
/// neither the query nor its opposite holds.
fn prefers(window: &Window, preference: &str) -> Option<bool> {
	let holds = |media: &str| query(window, media).is_some_and(|list| list.matches());

	if holds(preference) {
		return Some(true);
	}

	holds(&format!("not {preference}")).then_some(false)
}

/// Measures the browser's font size setting, which the page's own styles
/// don't change.
fn text_scale(window: &Window) -> Option<f32> {
	let document = window.document()?;
	let probe = document
		.create_element("span")
		.ok()?
		.dyn_into::<HtmlElement>()
		.ok()?;
	probe.style().set_property("font-size", "medium").ok()?;
	document.body()?.append_child(&probe).ok()?;
	let size = window
		.get_computed_style(&probe)
		.ok()
		.flatten()
		.and_then(|style| style.get_property_value("font-size").ok());
	probe.remove();
	let size: f32 = size?.strip_suffix("px")?.parse().ok()?;

	Some(size / USUAL_FONT_SIZE).filter(|scale| is_scale(*scale))
}

/// Reads the current settings.
pub fn snapshot() -> Result<Settings, Error> {
	let window = window()?;

	Ok(Settings {
		screen_reader: None,
		reduce_motion: prefers(&window, REDUCE_MOTION),
		bold_text: None,
		increase_contrast: prefers(&window, INCREASE_CONTRAST),
		reduce_transparency: prefers(&window, REDUCE_TRANSPARENCY),
		text_scale: text_scale(&window),
	})
}

/// Waits for settings that differ from `previous`. Dropping this future
/// removes the listeners. A new font size shows with the next change of
/// another setting, because browsers don't tell pages about it.
pub async fn wait_for_change(previous: &Settings) -> Result<Settings, Error> {
	let window = window()?;
	let (sender, receiver) = oneshot::channel();
	let sender = Rc::new(RefCell::new(Some(sender)));
	let changed = {
		let previous = *previous;
		move || {
			let current = snapshot();

			if current.as_ref() != Ok(&previous)
				&& let Some(sender) = sender.borrow_mut().take()
			{
				// A dispatched callback can outlive a cancelled receiver.
				let _ = sender.send(current);
			}
		}
	};
	let listeners: Vec<_> = [REDUCE_MOTION, INCREASE_CONTRAST, REDUCE_TRANSPARENCY]
		.into_iter()
		.filter_map(|preference| query(&window, preference))
		.map(|list| {
			let changed = changed.clone();
			gloo_events::EventListener::new(&list, "change", move |_| changed())
		})
		.collect();

	// Listen before sampling so a change between the two is not missed.
	changed();
	let result = receiver.await.map_err(|_| Error::Cancelled)?;
	drop(listeners);
	result
}

/// Calls `on_change` with the current settings and again after every change.
/// Drop the future to stop watching.
pub async fn watch(mut on_change: impl FnMut(&Settings)) -> Result<Infallible, Error> {
	let mut current = snapshot()?;
	on_change(&current);

	loop {
		current = wait_for_change(&current).await?;
		on_change(&current);
	}
}

/// Has a screen reader say `text`, whether or not one is running.
///
/// The words go into a live region that nobody sees. While a modal dialog is
/// open the region is inside it, because a screen reader ignores the rest of
/// the page.
pub fn announce(text: &str, urgency: Urgency) -> Result<(), Error> {
	check(text)?;
	let document = window()?.document().ok_or(Error::Unavailable)?;
	let region = region(&document, urgency)?;
	region.set_text_content(None);
	let text = text.to_owned();
	gloo_timers::callback::Timeout::new(SETTLE_MILLISECONDS, move || {
		region.set_text_content(Some(&text));
	})
	.forget();

	Ok(())
}

/// The live region for `urgency`, made the first time.
fn region(document: &Document, urgency: Urgency) -> Result<HtmlElement, Error> {
	let live = match urgency {
		Urgency::Polite => "polite",
		Urgency::Assertive => "assertive",
	};

	let id = format!("lk-announcer-{live}");
	let page = document.body().ok_or(Error::Unavailable)?;
	// Of several dialogs, the last in the page is taken to be in front. A
	// browser that can't read the selector answers with an error.
	let front = document
		.query_selector_all("dialog:modal")
		.ok()
		.and_then(|dialogs| dialogs.item(dialogs.length().checked_sub(1)?))
		.and_then(|dialog| dialog.dyn_into::<HtmlElement>().ok())
		.unwrap_or(page);

	if let Some(region) = document.get_element_by_id(&id) {
		let region = region
			.dyn_into::<HtmlElement>()
			.map_err(|_| Error::Native)?;

		if region.parent_element().as_ref() == Some(&front) {
			return Ok(region);
		}

		region.remove();
	}

	let region = document
		.create_element("div")
		.map_err(|_| Error::Native)?
		.dyn_into::<HtmlElement>()
		.map_err(|_| Error::Native)?;
	region.set_id(&id);
	region
		.set_attribute("aria-live", live)
		.map_err(|_| Error::Native)?;

	for (name, value) in HIDDEN {
		region
			.style()
			.set_property(name, value)
			.map_err(|_| Error::Native)?;
	}

	front.append_child(&region).map_err(|_| Error::Native)?;

	Ok(region)
}

#[cfg(test)]
mod tests {
	use std::time::Duration;

	use futures::FutureExt;
	use wasm_bindgen_test::wasm_bindgen_test;
	use wasm_bindgen_test::wasm_bindgen_test_configure;

	use super::*;

	wasm_bindgen_test_configure!(run_in_browser);

	fn document() -> Document {
		web_sys::window().unwrap().document().unwrap()
	}

	fn said(live: &str) -> Option<String> {
		document()
			.get_element_by_id(&format!("lk-announcer-{live}"))?
			.text_content()
	}

	async fn settle() {
		gloo_timers::future::sleep(Duration::from_millis(u64::from(SETTLE_MILLISECONDS) * 2)).await;
	}

	#[wasm_bindgen_test]
	fn a_browser_tells_what_it_can() {
		let settings = snapshot().unwrap();
		assert_eq!(settings.screen_reader, None);
		assert_eq!(settings.bold_text, None);
		assert_eq!(settings.reduce_motion, Some(false));
		assert_eq!(settings.increase_contrast, Some(false));
		assert_eq!(settings.text_scale, Some(1.0));
		assert_eq!(
			prefers(&window().unwrap(), "all and (no-such-setting: on)"),
			None
		);
	}

	#[wasm_bindgen_test]
	fn the_pages_own_font_size_is_not_the_persons() {
		let root = document()
			.document_element()
			.unwrap()
			.dyn_into::<HtmlElement>()
			.unwrap();
		root.style().set_property("font-size", "10px").unwrap();
		assert_eq!(snapshot().unwrap().text_scale, Some(1.0));
		root.style().remove_property("font-size").unwrap();
	}

	#[wasm_bindgen_test]
	fn a_wait_answers_at_once_when_settings_already_differ() {
		let current = snapshot().unwrap();
		assert_eq!(wait_for_change(&current).now_or_never(), None);
		assert_eq!(
			wait_for_change(&Settings::default()).now_or_never(),
			Some(Ok(current))
		);
	}

	#[wasm_bindgen_test]
	async fn announcements_repeat_and_keep_their_urgency() {
		assert_eq!(announce(" ", Urgency::Polite), Err(Error::InvalidArgument));

		for _ in 0..2 {
			announce("Saved", Urgency::Polite).unwrap();
			// Empty first, so the same words are news again.
			assert_eq!(said("polite").as_deref(), Some(""));
			settle().await;
			assert_eq!(said("polite").as_deref(), Some("Saved"));
		}

		assert_eq!(said("assertive"), None);
		announce("Signing out", Urgency::Assertive).unwrap();
		settle().await;
		let region = document()
			.get_element_by_id("lk-announcer-assertive")
			.unwrap();
		assert_eq!(
			region.get_attribute("aria-live").as_deref(),
			Some("assertive")
		);
		assert_eq!(region.text_content().as_deref(), Some("Signing out"));
		assert_eq!(said("polite").as_deref(), Some("Saved"));
	}

	#[wasm_bindgen_test]
	async fn a_modal_dialog_speaks_for_the_page_behind_it() {
		let page = document().body().unwrap();
		let dialog = document().create_element("dialog").unwrap();
		page.append_child(&dialog).unwrap();
		let show = js_sys::Reflect::get(&dialog, &"showModal".into()).unwrap();
		show.unchecked_into::<js_sys::Function>()
			.call0(&dialog)
			.unwrap();
		announce("Copied", Urgency::Polite).unwrap();
		let region = document().get_element_by_id("lk-announcer-polite").unwrap();
		assert!(dialog.contains(Some(&region)));

		settle().await;
		assert_eq!(said("polite").as_deref(), Some("Copied"));

		dialog.remove();
		announce("Closed", Urgency::Polite).unwrap();
		settle().await;
		assert_eq!(said("polite").as_deref(), Some("Closed"));
	}
}

//! Where keyboard focus goes when the console moves it: to the page's
//! heading after a move between pages, and from "Skip to the page".

/// "Skip to the page": focus goes to the page's heading, past the top bar
/// and the rail, and the heading shows the focus ring where it lands.
pub fn skip_to_page() {
	focus_heading(true, 0);
}

/// Once the page has drawn, focuses its `h1`, made focusable by script
/// only so it's never a Tab stop. A screen reader then says where the
/// person is, and the next Tab starts on the page. A page still loading
/// has no heading yet, or one it's about to replace: it's looked for again
/// for a couple of seconds.
pub fn heading_soon() {
	focus_heading(false, 0);
}

/// Whether the page itself has focus: a blur while it doesn't is the
/// window losing focus (another app, a notification), not the person
/// moving on in the page, so a landing it would end is kept. Off the
/// browser, always.
#[must_use]
pub fn page_has_focus() -> bool {
	#[cfg(all(target_arch = "wasm32", feature = "hydrate"))]
	{
		web_sys::window()
			.and_then(|window| window.document())
			.and_then(|document| document.has_focus().ok())
			.unwrap_or(true)
	}
	#[cfg(not(all(target_arch = "wasm32", feature = "hydrate")))]
	{
		true
	}
}

/// How many times a heading is looked for, 120ms apart.
#[cfg(all(target_arch = "wasm32", feature = "hydrate"))]
const TRIES: u32 = 16;

#[cfg_attr(
	not(all(target_arch = "wasm32", feature = "hydrate")),
	expect(unused_variables, reason = "only the browser has a heading to focus")
)]
fn focus_heading(landed: bool, attempt: u32) {
	#[cfg(all(target_arch = "wasm32", feature = "hydrate"))]
	{
		// Where focus was when the move began: if it's somewhere else by the
		// time the heading draws, the person (or a field that asked for it)
		// has moved it, and it stays where it is.
		let before = (!landed).then(active).flatten();
		look(landed, attempt, before);
	}
}

/// The focused element, unless focus is on nothing in particular.
#[cfg(all(target_arch = "wasm32", feature = "hydrate"))]
fn active() -> Option<web_sys::Element> {
	let document = web_sys::window()?.document()?;
	let element = document.active_element()?;
	let body = document.body().map(web_sys::Element::from);
	(Some(&element) != body.as_ref()).then_some(element)
}

#[cfg(all(target_arch = "wasm32", feature = "hydrate"))]
fn look(landed: bool, attempt: u32, before: Option<web_sys::Element>) {
	use wasm_bindgen::JsCast as _;

	let Some(window) = web_sys::window() else {
		return;
	};
	let focus = wasm_bindgen::closure::Closure::once_into_js(move || {
		let Some(document) = web_sys::window().and_then(|window| window.document()) else {
			return;
		};

		if !landed {
			let now = active();
			if now.is_some() && now != before {
				return;
			}
		}

		// A page still loading may draw a stand-in heading that its own
		// replaces, as the organisation's settings do, and focus on the
		// stand-in would be lost with it: it waits for the page.
		let loading = !landed
			&& attempt + 1 < TRIES
			&& matches!(
				document.query_selector("main [role=group][aria-busy=true]"),
				Ok(Some(_))
			);

		if loading {
			look(landed, attempt + 1, before);
			return;
		}

		match document.query_selector("main h1, h1") {
			Ok(Some(heading)) => {
				let _ = heading.set_attribute("tabindex", "-1");
				if landed {
					let _ = heading.set_attribute("data-landed", "");
				} else {
					let _ = heading.remove_attribute("data-landed");
				}

				if let Some(heading) = heading.dyn_ref::<web_sys::HtmlElement>() {
					let _ = heading.focus();
				}
			}
			_ if attempt + 1 < TRIES => look(landed, attempt + 1, before),
			_ => {}
		}
	});
	let _ =
		window.set_timeout_with_callback_and_timeout_and_arguments_0(focus.unchecked_ref(), 120);
}

/// Focus for a press that was refused: to the field whose problem it is,
/// or to the button pressed when the refusal is the form's
/// (`components::problem_kept`), where the field or the button reads the
/// problem as focus arrives. When focus is there already, as after Enter
/// in the field or a press of the button, nothing moves and so nothing
/// would be said: the problem is said once, as an alert, instead. Focus is
/// never taken away and given back, so a phone's keyboard stays up.
pub fn again(request: leptoskit::native::FocusRequest) {
	#[cfg(all(target_arch = "wasm32", feature = "hydrate"))]
	{
		// Safari leaves focus on the page's `main` (it can take focus, for
		// the skip link) after a tap there: that's the page, as the body is.
		let before = active().filter(|element| element.id() != "page");
		request.request();
		say_if_still(before);
	}
	#[cfg(not(all(target_arch = "wasm32", feature = "hydrate")))]
	request.request();
}

/// After the page has drawn the problem and the request has landed: if
/// focus is still on `before`, a field or a button, or `before` was the
/// page and focus has landed on a button, its problem goes to the alert.
#[cfg(all(target_arch = "wasm32", feature = "hydrate"))]
fn say_if_still(before: Option<web_sys::Element>) {
	use wasm_bindgen::JsCast as _;

	let Some(window) = web_sys::window() else {
		return;
	};
	let check = wasm_bindgen::closure::Closure::once_into_js(move || {
		// Safari never focuses a button that's clicked or tapped: focus was
		// on the page, and a screen reader's cursor already on the button
		// may not read it again as focus lands there, so a button's problem
		// is said then too.
		let now = active();
		let before = match before {
			Some(before) if now.as_ref() == Some(&before) => before,
			None => match now {
				Some(button) if button.tag_name().eq_ignore_ascii_case("button") => button,
				_ => return,
			},
			Some(_) => return,
		};

		let Some(document) = web_sys::window().and_then(|window| window.document()) else {
			return;
		};
		// The field's own problem: what describes it, by the ids the console
		// gives a problem.
		let problem: Vec<String> = before
			.get_attribute("aria-describedby")
			.unwrap_or_default()
			.split_whitespace()
			.filter(|id| id.ends_with("-error") || id.ends_with("-problem"))
			.filter_map(|id| document.get_element_by_id(id)?.text_content())
			.map(|text| text.trim().to_owned())
			.filter(|text| !text.is_empty())
			.collect();

		if !problem.is_empty() {
			announce(&document, &problem.join(" "));
		}
	});
	// Long enough for the page to draw the problem and the request to land.
	let _ =
		window.set_timeout_with_callback_and_timeout_and_arguments_0(check.unchecked_ref(), 250);
}

#[cfg(all(target_arch = "wasm32", feature = "hydrate"))]
const ANNOUNCER: &str = "cloud-announcer";

/// Puts the alert that [`again`] speaks through on the page, empty, as the
/// page starts: a screen reader may not hear a live region that's added
/// at the moment it speaks. It sits outside the page the console draws, so
/// no redraw touches it.
#[cfg(all(target_arch = "wasm32", feature = "hydrate"))]
pub fn prepare_announcer() {
	let Some(document) = web_sys::window().and_then(|window| window.document()) else {
		return;
	};
	let _ = announcer(&document);
}

/// The alert, made if it isn't there yet.
#[cfg(all(target_arch = "wasm32", feature = "hydrate"))]
fn announcer(document: &web_sys::Document) -> Option<web_sys::Element> {
	if let Some(region) = document.get_element_by_id(ANNOUNCER) {
		return Some(region);
	}

	let region = document.create_element("div").ok()?;
	let _ = region.set_attribute("id", ANNOUNCER);
	let _ = region.set_attribute("role", "alert");
	let _ = region.set_attribute(
		"style",
		"position:absolute;width:1px;height:1px;overflow:hidden;clip-path:inset(50%);\
		 white-space:nowrap",
	);
	document.body()?.append_child(&region).ok()?;
	Some(region)
}

/// Says `words` once, through the alert, emptied first so the same words
/// are said again, and emptied after, so reading the page through later
/// doesn't come on a stale line.
#[cfg(all(target_arch = "wasm32", feature = "hydrate"))]
fn announce(document: &web_sys::Document, words: &str) {
	use wasm_bindgen::JsCast as _;

	let Some(region) = announcer(document) else {
		return;
	};
	region.set_text_content(None);
	let Some(window) = web_sys::window() else {
		return;
	};
	let words = words.to_owned();
	let speak = wasm_bindgen::closure::Closure::once_into_js(move || {
		region.set_text_content(Some(&words));
		let quiet = wasm_bindgen::closure::Closure::once_into_js(move || {
			if region.text_content().as_deref() == Some(words.as_str()) {
				region.set_text_content(None);
			}
		});
		if let Some(window) = web_sys::window() {
			let _ = window.set_timeout_with_callback_and_timeout_and_arguments_0(
				quiet.unchecked_ref(),
				5_000,
			);
		}
	});
	let _ = window.set_timeout_with_callback_and_timeout_and_arguments_0(speak.unchecked_ref(), 60);
}

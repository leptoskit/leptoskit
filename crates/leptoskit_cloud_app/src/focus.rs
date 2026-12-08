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
/// has no heading yet: it's looked for again for a couple of seconds.
pub fn heading_soon() {
	focus_heading(false, 0);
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
		use wasm_bindgen::JsCast as _;

		let Some(window) = web_sys::window() else {
			return;
		};
		let focus = wasm_bindgen::closure::Closure::once_into_js(move || {
			let Some(document) = web_sys::window().and_then(|window| window.document()) else {
				return;
			};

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
				_ if attempt + 1 < TRIES => focus_heading(landed, attempt + 1),
				_ => {}
			}
		});
		let _ = window
			.set_timeout_with_callback_and_timeout_and_arguments_0(focus.unchecked_ref(), 120);
	}
}

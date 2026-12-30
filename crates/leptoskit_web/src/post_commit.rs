//! Browser post-commit effects for rendered [`leptoskit_native::Element`] trees:
//! top-layer `Modal` and `Popover` synchronization, Tab trapping, focus and
//! focus-request handling, programmatic scroll and reveal requests, and
//! per-root `Radio` group name scoping.

use std::cell::Cell;

use leptoskit_native::Placement;
use wasm_bindgen::JsCast as _;
use wasm_bindgen::closure::Closure;

use crate::vdom::TreeScan;

pub(crate) const MODAL_ATTR: &str = "data-lk-modal";
pub(crate) const POPOVER_ATTR: &str = "data-lk-popover";
const OPEN: &str = "open";
const RADIO_SCOPE_ATTR: &str = "data-lk-radio-scope";

/// Elements that can take keyboard focus inside a modal or popover.
const FOCUSABLE: &str = "a[href],button:not([disabled]),input:not([disabled]),select:\
                         not([disabled]),textarea:not([disabled]),[tabindex]:not([tabindex=\"\
                         -1\"])";

#[wasm_bindgen::prelude::wasm_bindgen]
extern "C" {
	#[wasm_bindgen(js_name = queueMicrotask)]
	fn js_queue_microtask(callback: &js_sys::Function);
}

fn queue_microtask(cb: impl FnOnce() + 'static) {
	let closure = Closure::once_into_js(cb);
	js_queue_microtask(closure.unchecked_ref());
}

fn request_animation_frame(cb: impl FnOnce() + 'static) {
	if let Some(window) = web_sys::window() {
		let closure = Closure::once_into_js(cb);
		let _ = window.request_animation_frame(closure.unchecked_ref());
	}
}

/// Runs all browser-side post-commit work flagged by `scan` for `root`.
pub(crate) fn run(root: &web_sys::Node, scan: TreeScan) {
	if scan.has_radios {
		scope_radios(root);
	}

	if scan.has_overlays {
		sync_overlays_after_render();
	}

	if scan.scrolls {
		scroll_after_render();
	}

	if scan.reveals {
		reveal_after_render();
	}

	if scan.wants_focus {
		focus_after_render();
	}
}

/// Whether the browser closed an overlay that the app still wants open.
pub(crate) fn closed_by_browser(event: &web_sys::Event, attribute: &str) -> bool {
	let Some(element) = event
		.target()
		.and_then(|target| target.dyn_into::<web_sys::Element>().ok())
	else {
		return false;
	};
	let showing = if attribute == MODAL_ATTR {
		element.has_attribute("open")
	} else {
		element.matches(":popover-open").unwrap_or(false)
	};

	if attribute == POPOVER_ATTR
		&& !showing
		&& FOLLOWING.get()
		&& let Some(window) = web_sys::window()
		&& let Some(document) = window.document()
		&& document
			.query_selector("[data-lk-popover]:popover-open")
			.ok()
			.flatten()
			.is_none()
	{
		unfollow_the_viewport(&window);
	}

	!showing && element.get_attribute(attribute).as_deref() == Some(OPEN)
}

/// Wraps Tab inside a modal dialog from its last focusable control to its
/// first (and Shift+Tab in reverse).
pub(crate) fn keep_tab_inside(event: &web_sys::KeyboardEvent) {
	if event.key() != "Tab" || event.alt_key() || event.ctrl_key() || event.meta_key() {
		return;
	}

	let Some(dialog) = event
		.current_target()
		.and_then(|target| target.dyn_into::<web_sys::Element>().ok())
	else {
		return;
	};
	let Ok(found) = dialog.query_selector_all(FOCUSABLE) else {
		return;
	};
	let stops = (0..found.length())
		.filter_map(|index| found.item(index))
		.filter_map(|node| node.dyn_into::<web_sys::HtmlElement>().ok())
		.filter(|element| {
			let size = element.get_bounding_client_rect();
			size.width() > 0.0 || size.height() > 0.0
		})
		.collect::<Vec<_>>();

	let (Some(first), Some(last)) = (stops.first(), stops.last()) else {
		return;
	};
	let Some(active) = dialog
		.owner_document()
		.and_then(|document| document.active_element())
	else {
		return;
	};

	let target = if event.shift_key() {
		let before = active.is_same_node(Some(first))
			|| active.is_same_node(Some(&dialog))
			|| active.compare_document_position(first) & web_sys::Node::DOCUMENT_POSITION_FOLLOWING
				!= 0;
		before.then_some(last)
	} else {
		let after = active.is_same_node(Some(last))
			|| active.compare_document_position(last) & web_sys::Node::DOCUMENT_POSITION_PRECEDING
				!= 0;
		after.then_some(first)
	};

	if let Some(target) = target {
		event.prevent_default();
		let _ = target.focus();
	}
}

/// Assigns root-scoped `name` attributes to unnamed radio inputs carrying
/// `data-lk-radio-group`, then restores controlled `checked` state across the
/// group.
fn scope_radios(root: &web_sys::Node) {
	thread_local! {
		static NEXT_SCOPE_ID: Cell<u64> = const { Cell::new(1) };
	}

	let Some(element) = root.dyn_ref::<web_sys::Element>() else {
		return;
	};
	let scope_id = if let Some(existing) = element.get_attribute(RADIO_SCOPE_ATTR) {
		existing
	} else {
		let id = NEXT_SCOPE_ID.with(|cell| {
			let current = cell.get();
			cell.set(current.saturating_add(1));
			current
		});
		let value = id.to_string();
		let _ = element.set_attribute(RADIO_SCOPE_ATTR, &value);

		value
	};

	let Ok(nodes) = element.query_selector_all("input[type=radio][data-lk-radio-group]") else {
		return;
	};

	let mut radios = Vec::new();

	if let Some(self_radio) = element.dyn_ref::<web_sys::HtmlInputElement>()
		&& self_radio.type_() == "radio"
		&& self_radio.has_attribute("data-lk-radio-group")
	{
		radios.push(self_radio.clone());
	}

	for index in 0..nodes.length() {
		if let Some(radio) = nodes
			.item(index)
			.and_then(|node| node.dyn_into::<web_sys::HtmlInputElement>().ok())
			&& radio
				.closest("[data-lk-radio-scope]")
				.ok()
				.flatten()
				.as_ref() == Some(element)
		{
			radios.push(radio);
		}
	}

	for radio in &radios {
		if let Some(group) = radio.get_attribute("data-lk-radio-group") {
			let existing_name = radio.get_attribute("name");

			if existing_name.is_none()
				|| existing_name
					.as_deref()
					.is_some_and(|name| name.starts_with("lk-radio-"))
			{
				radio.set_name(&format!("lk-radio-{scope_id}-{group}"));
			}
		}
	}

	for checked in [false, true] {
		let expected = if checked { "true" } else { "false" };

		for radio in &radios {
			if radio.get_attribute("data-lk-checked").as_deref() == Some(expected) {
				radio.set_checked(checked);
			}
		}
	}
}

/// Restores every sibling radio sharing `input.name()` to its committed
/// `data-lk-checked` state after a controlled browser input event.
pub(crate) fn restore_radio_group(input: &web_sys::HtmlInputElement) {
	let target_name = input.name();

	if target_name.is_empty() {
		return;
	}
	let nodes = if let Ok(Some(root)) = input.closest("[data-lk-radio-scope]") {
		root.query_selector_all("input[type=radio]").ok()
	} else {
		input
			.owner_document()
			.and_then(|doc| doc.query_selector_all("input[type=radio]").ok())
	};

	let Some(radios) = nodes else {
		return;
	};

	for checked in [false, true] {
		let expected = if checked { "true" } else { "false" };

		for index in 0..radios.length() {
			if let Some(radio) = radios
				.item(index)
				.and_then(|node| node.dyn_into::<web_sys::HtmlInputElement>().ok())
				&& radio.name() == target_name
				&& radio.get_attribute("data-lk-checked").as_deref() == Some(expected)
			{
				radio.set_checked(checked);
			}
		}
	}
}

fn sync_overlays_after_render() {
	queue_microtask(sync_overlays);
	// A screen that is still being mounted has no attached DOM at the microtask.
	request_animation_frame(sync_overlays);
}

fn each<T: wasm_bindgen::JsCast>(
	document: &web_sys::Document,
	selector: &str,
	mut visit: impl FnMut(T),
) {
	let Ok(found) = document.query_selector_all(selector) else {
		return;
	};

	for index in 0..found.length() {
		if let Some(element) = found.item(index).and_then(|node| node.dyn_into::<T>().ok()) {
			visit(element);
		}
	}
}

fn sync_overlays() {
	let Some(window) = web_sys::window() else {
		return;
	};
	let Some(document) = window.document() else {
		return;
	};

	each(
		&document,
		"dialog[data-lk-modal]",
		|dialog: web_sys::HtmlDialogElement| {
			let wanted = dialog.get_attribute(MODAL_ATTR).as_deref() == Some(OPEN);
			let modal = dialog.matches(":modal").unwrap_or(false);

			if wanted && !modal {
				// A server-rendered `<dialog open>` is on screen but not modal:
				// reopen it in the browser's top layer.
				if dialog.open() {
					dialog.close();
				}
				if dialog.show_modal().is_ok() {
					focus_initial(&document, &dialog, false);
				}
			} else if !wanted && dialog.open() {
				dialog.close();
			}
		},
	);

	let mut open_popovers = Vec::new();
	let mut newly_opened = Vec::new();
	each(
		&document,
		"[data-lk-popover]",
		|popover: web_sys::HtmlElement| {
			let wanted = popover.get_attribute(POPOVER_ATTR).as_deref() == Some(OPEN);
			let shown = popover.matches(":popover-open").unwrap_or(false);
			let anchor = popover_anchor(&document, &popover);

			if let Some(button) = anchor
				.as_ref()
				.and_then(|el| el.dyn_ref::<web_sys::HtmlButtonElement>())
			{
				button.set_popover_target_element(Some(&popover));
				button.set_popover_target_action("hide");
			}

			if !wanted {
				if shown {
					let _ = popover.hide_popover();
				}
				return;
			}

			if !shown && popover.show_popover().is_err() {
				return;
			}

			if !shown {
				newly_opened.push(popover.clone());
			}

			open_popovers.push((popover, anchor));
		},
	);

	if open_popovers.is_empty() {
		unfollow_the_viewport(&window);
		return;
	}

	place_popovers(&window, &document, &open_popovers);

	for popover in &newly_opened {
		focus_initial(&document, popover, true);
	}

	follow_the_viewport(&window);
}

fn popover_anchor(
	document: &web_sys::Document,
	popover: &web_sys::Element,
) -> Option<web_sys::Element> {
	popover
		.get_attribute("data-lk-anchor")
		.and_then(|id| document.get_element_by_id(&id))
}

fn focus_initial(document: &web_sys::Document, overlay: &web_sys::Element, first: bool) {
	let named = overlay
		.get_attribute("data-lk-initial-focus")
		.and_then(|id| document.get_element_by_id(&id));

	let target = match named {
		Some(named) => Some(named),

		None if first => overlay.query_selector(FOCUSABLE).ok().flatten(),
		None => None,
	};

	if let Some(target) = target.and_then(|target| target.dyn_into::<web_sys::HtmlElement>().ok()) {
		let _ = target.focus();
	}
}

struct PopoverPlacement {
	popover: web_sys::HtmlElement,
	x: f32,
	y: f32,
}

/// Positions every open popover in two phases — all layout/style reads first,
/// then all inline style writes — so N overlays trigger one layout pass
/// instead of N interleaved reflows.
fn place_popovers(
	window: &web_sys::Window,
	document: &web_sys::Document,
	popovers: &[(web_sys::HtmlElement, Option<web_sys::Element>)],
) {
	if popovers.is_empty() {
		return;
	}

	let Some(root) = document.document_element() else {
		return;
	};

	let viewport = (root.client_width() as f32, root.client_height() as f32);
	let mut placements = Vec::with_capacity(popovers.len());

	// Phase 1: perform all DOM layout/style reads together.
	for (popover, anchor) in popovers {
		let mut placement = popover
			.get_attribute("data-lk-placement")
			.and_then(|name| Placement::from_name(&name))
			.unwrap_or_default();
		let direction = window
			.get_computed_style(popover)
			.ok()
			.flatten()
			.and_then(|style| style.get_property_value("direction").ok());

		if direction.as_deref() == Some("rtl") {
			placement = placement.mirrored();
		}

		let size = popover.get_bounding_client_rect();
		let anchor_rect = anchor.as_ref().map_or((0.0, 0.0, 0.0, 0.0), |anchor| {
			let rect = anchor.get_bounding_client_rect();
			(
				rect.left() as f32,
				rect.top() as f32,
				rect.width() as f32,
				rect.height() as f32,
			)
		});
		let (x, y) = placement.position(
			anchor_rect,
			(size.width() as f32, size.height() as f32),
			viewport,
		);
		placements.push(PopoverPlacement {
			popover: popover.clone(),
			x,
			y,
		});
	}

	// Phase 2: apply all inline style writes together with no intervening reads.
	for PopoverPlacement { popover, x, y } in placements {
		let style = popover.style();
		let _ = style.set_property("left", &format!("{x}px"));
		let _ = style.set_property("top", &format!("{y}px"));
	}
}

thread_local! {
	static FOLLOW_LISTENER: Closure<dyn Fn()> = Closure::new(schedule_viewport_sync);
	static FOLLOW_RAF_CALLBACK: Closure<dyn Fn()> = Closure::new(run_viewport_sync);
	static FOLLOWING: Cell<bool> = const { Cell::new(false) };
	static PENDING_RAF_ID: Cell<Option<i32>> = const { Cell::new(None) };
}

fn schedule_viewport_sync() {
	if PENDING_RAF_ID.get().is_some() {
		return;
	}

	let Some(window) = web_sys::window() else {
		return;
	};

	FOLLOW_RAF_CALLBACK.with(|callback| {
		if let Ok(id) = window.request_animation_frame(callback.as_ref().unchecked_ref()) {
			PENDING_RAF_ID.set(Some(id));
		}
	});
}

fn run_viewport_sync() {
	PENDING_RAF_ID.set(None);

	let Some(window) = web_sys::window() else {
		return;
	};
	let Some(document) = window.document() else {
		return;
	};

	let mut open = Vec::new();
	each(
		&document,
		"[data-lk-popover]:popover-open",
		|popover: web_sys::HtmlElement| {
			let anchor = popover_anchor(&document, &popover);
			open.push((popover, anchor));
		},
	);

	if open.is_empty() {
		unfollow_the_viewport(&window);
		return;
	}

	place_popovers(&window, &document, &open);
}

fn follow_the_viewport(window: &web_sys::Window) {
	if FOLLOWING.replace(true) {
		return;
	}

	FOLLOW_LISTENER.with(|follow| {
		let options = web_sys::AddEventListenerOptions::new();
		options.set_passive(true);
		options.set_capture(true);

		for event in ["scroll", "resize"] {
			let _ = window.add_event_listener_with_callback_and_add_event_listener_options(
				event,
				follow.as_ref().unchecked_ref(),
				&options,
			);
		}
	});
}

fn unfollow_the_viewport(window: &web_sys::Window) {
	if let Some(id) = PENDING_RAF_ID.take() {
		let _ = window.cancel_animation_frame(id);
	}

	if !FOLLOWING.replace(false) {
		return;
	}

	FOLLOW_LISTENER.with(|follow| {
		for event in ["scroll", "resize"] {
			let _ = window.remove_event_listener_with_callback_and_bool(
				event,
				follow.as_ref().unchecked_ref(),
				true,
			);
		}
	});
}

fn scroll_after_render() {
	queue_microtask(scroll_requested);
}

fn reveal_after_render() {
	queue_microtask(|| {
		thread_local! {
			static ANSWERED: Cell<f64> = const { Cell::new(0.0) };
		}

		ANSWERED.set(reveal_newest(ANSWERED.get()));
	});
}

fn focus_after_render() {
	request_animation_frame(|| {
		thread_local! {
			static ANSWERED: Cell<f64> = const { Cell::new(0.0) };
		}

		ANSWERED.set(focus_newest(ANSWERED.get()));
	});
}

// Scroll, reveal and focus requests, in script: as `web_sys` calls they
// would cost the download several times their size.
//
// `scroll()` scrolls each `data-lk-scroll` element ("<x> <y> [smooth]") to
// its offset once per request, marking it with `data-lk-scrolled`.
//
// `reveal(answered)` reveals the element with the newest `data-lk-reveal`
// request ("<serial> <align>") past `answered`, and answers the newest serial
// seen. It scrolls the element into view in its nearest scroller on each
// axis, and in nothing else, aligned on the vertical axis by the request
// ("start", "center", "end", or nearest), at once when the person asks for
// reduced motion. `scrollIntoView` would scroll every ancestor, including one
// with `overflow: hidden`, which a pointer can't scroll back: a pane that
// clips its content would hide what sits above the target, such as a
// toolbar, for good. Where no element scrolls on an axis, the page does.
//
// `focus(answered)` focuses the element with the newest `data-lk-focus-request`
// serial past `answered` (making it focusable when it isn't) and answers that
// serial. With no new request it focuses the last `data-lk-focus` element
// unless it already has focus, and answers `answered`.
#[wasm_bindgen::prelude::wasm_bindgen(inline_js = r#"
export function scroll(){for(const e of document.querySelectorAll("[data-lk-scroll]")){const t=e.getAttribute("data-lk-scroll"),[x,y,s]=t.split(" ");if(t!=e.getAttribute("data-lk-scrolled")){e.scrollTo({left:getComputedStyle(e).direction=="rtl"?-x:+x,top:+y,behavior:s?"smooth":"instant"});e.setAttribute("data-lk-scrolled",t)}}}
export function reveal(n){let t,a,m=n;for(const e of document.querySelectorAll("[data-lk-reveal]")){const[k,l]=e.getAttribute("data-lk-reveal").split(" ");if(+k>m&&l){m=+k;t=e;a=l}}if(!t)return n;
const p=document.scrollingElement,r=t.getBoundingClientRect(),b=matchMedia("(prefers-reduced-motion: reduce)").matches?"instant":"smooth";
for(const d of[1,0]){const k=d?"Height":"Width";let o=t.parentElement;while(o&&!(o["scroll"+k]>o["client"+k]&&/auto|scroll/.test(getComputedStyle(o)[d?"overflowY":"overflowX"])))o=o.parentElement;o=o||p;if(!o)continue;
const q=o.getBoundingClientRect(),s=o==p?0:d?q.top+o.clientTop:q.left+o.clientLeft,z=o["client"+k],c=d?o.scrollTop:o.scrollLeft,l=(d?r.top:r.left)-s,h=(d?r.bottom:r.right)-s,g=h-l,w=d?a:"",
v=w=="start"?c+l:w=="center"?c+l-(z-g)/2:w=="end"?c+h-z:l<0||g>z?c+l:h>z?c+h-z:null;if(v!=null)o.scrollTo({[d?"top":"left"]:v,behavior:b})}return m}
export function focus(n){let t,m=n;for(const e of document.querySelectorAll("[data-lk-focus-request]")){const k=+e.getAttribute("data-lk-focus-request");if(k>n&&k>=m){m=k;t=e}}
if(t){t.tabIndex<0&&!t.hasAttribute("tabindex")&&t.setAttribute("tabindex","-1");t.focus();return m}const f=document.querySelectorAll("[data-lk-focus]"),l=f[f.length-1];l&&l!=document.activeElement&&l.focus();return n}
"#)]
extern "C" {
	#[wasm_bindgen(js_name = scroll)]
	fn scroll_requested();
	#[wasm_bindgen(js_name = reveal)]
	fn reveal_newest(answered: f64) -> f64;
	#[wasm_bindgen(js_name = focus)]
	fn focus_newest(answered: f64) -> f64;
}

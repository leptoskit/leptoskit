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

	let mut showing = false;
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

			showing = true;
			place_popover(&document, &popover, anchor.as_ref());

			if !shown {
				focus_initial(&document, &popover, true);
			}
		},
	);

	if showing {
		follow_the_viewport(&window);
	}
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

fn place_popover(
	document: &web_sys::Document,
	popover: &web_sys::HtmlElement,
	anchor: Option<&web_sys::Element>,
) {
	let Some(root) = document.document_element() else {
		return;
	};
	let mut placement = popover
		.get_attribute("data-lk-placement")
		.and_then(|name| Placement::from_name(&name))
		.unwrap_or_default();
	let direction = web_sys::window()
		.and_then(|window| window.get_computed_style(popover).ok().flatten())
		.and_then(|style| style.get_property_value("direction").ok());

	if direction.as_deref() == Some("rtl") {
		placement = placement.mirrored();
	}

	let size = popover.get_bounding_client_rect();
	let anchor_rect = anchor.map_or((0.0, 0.0, 0.0, 0.0), |anchor| {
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
		(root.client_width() as f32, root.client_height() as f32),
	);
	let style = popover.style();
	let _ = style.set_property("left", &format!("{x}px"));
	let _ = style.set_property("top", &format!("{y}px"));
}

fn follow_the_viewport(window: &web_sys::Window) {
	thread_local! {
		static FOLLOW: Closure<dyn Fn()> = Closure::new(|| {
			let Some(document) = web_sys::window().and_then(|window| window.document()) else {
				return;
			};

			each(&document, "[data-lk-popover]:popover-open", |popover: web_sys::HtmlElement| {
				place_popover(&document, &popover, popover_anchor(&document, &popover).as_ref());
			});
		});
		static FOLLOWING: Cell<bool> = const { Cell::new(false) };
	}

	if FOLLOWING.replace(true) {
		return;
	}

	FOLLOW.with(|follow| {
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

fn scroll_after_render() {
	queue_microtask(|| {
		const APPLIED: &str = "data-lk-scrolled";

		let Some(document) = web_sys::window().and_then(|window| window.document()) else {
			return;
		};
		let Ok(targets) = document.query_selector_all("[data-lk-scroll]") else {
			return;
		};

		for index in 0..targets.length() {
			let Some(element) = targets
				.item(index)
				.and_then(|node| node.dyn_into::<web_sys::Element>().ok())
			else {
				continue;
			};
			let Some(target) = element.get_attribute("data-lk-scroll") else {
				continue;
			};
			if element.get_attribute(APPLIED).as_deref() == Some(target.as_str()) {
				continue;
			}

			let mut parts = target.split(' ');
			let (Some(Ok(x)), Some(Ok(y))) = (
				parts.next().map(str::parse::<f64>),
				parts.next().map(str::parse::<f64>),
			) else {
				continue;
			};
			let options = web_sys::ScrollToOptions::new();
			options.set_left(x);
			options.set_top(y);
			options.set_behavior(if parts.next() == Some("smooth") {
				web_sys::ScrollBehavior::Smooth
			} else {
				web_sys::ScrollBehavior::Instant
			});

			element.scroll_to_with_scroll_to_options(&options);
			let _ = element.set_attribute(APPLIED, &target);
		}
	});
}

fn reveal_after_render() {
	queue_microtask(|| {
		thread_local! {
			static ANSWERED: Cell<u64> = const { Cell::new(0) };
		}

		let Some(window) = web_sys::window() else {
			return;
		};
		let Some(document) = window.document() else {
			return;
		};
		let Ok(candidates) = document.query_selector_all("[data-lk-reveal]") else {
			return;
		};
		let newest = (0..candidates.length())
			.filter_map(|index| candidates.item(index)?.dyn_into::<web_sys::Element>().ok())
			.filter_map(|element| {
				let request = element.get_attribute("data-lk-reveal")?;
				let (serial, align) = request.split_once(' ')?;
				Some((serial.parse::<u64>().ok()?, align.to_owned(), element))
			})
			.max_by_key(|(serial, ..)| *serial);
		let Some((serial, align, target)) = newest.filter(|(serial, ..)| *serial > ANSWERED.get())
		else {
			return;
		};
		ANSWERED.set(serial);

		let still = window
			.match_media("(prefers-reduced-motion: reduce)")
			.ok()
			.flatten()
			.is_some_and(|query| query.matches());
		reveal_in_scrollers(
			&window,
			&target,
			&align,
			if still {
				web_sys::ScrollBehavior::Instant
			} else {
				web_sys::ScrollBehavior::Smooth
			},
		);
	});
}

/// Scrolls `target` into view in its nearest scroller on each axis, and in
/// nothing else. `scrollIntoView` would scroll every ancestor, including
/// one with `overflow: hidden`, which a pointer can't scroll back: a pane
/// that clips its content would hide what sits above the target, such as a
/// toolbar, for good. Where no element scrolls on an axis, the page does.
fn reveal_in_scrollers(
	window: &web_sys::Window,
	target: &web_sys::Element,
	align: &str,
	behavior: web_sys::ScrollBehavior,
) {
	let scrolls = |value: String| value == "auto" || value == "scroll";
	let mut vertical = None;
	let mut horizontal = None;
	let mut node = target.parent_element();
	while let Some(element) = node {
		if vertical.is_some() && horizontal.is_some() {
			break;
		}
		if let Some(style) = window.get_computed_style(&element).ok().flatten() {
			if vertical.is_none()
				&& element.scroll_height() > element.client_height()
				&& scrolls(style.get_property_value("overflow-y").unwrap_or_default())
			{
				vertical = Some(element.clone());
			}
			if horizontal.is_none()
				&& element.scroll_width() > element.client_width()
				&& scrolls(style.get_property_value("overflow-x").unwrap_or_default())
			{
				horizontal = Some(element.clone());
			}
		}
		node = element.parent_element();
	}
	let page = window
		.document()
		.and_then(|document| document.scrolling_element());
	let rect = target.get_bounding_client_rect();

	// Where the scroller's visible box starts and how long it is on an
	// axis: its padding box, or the window for the page.
	let place = |scroller: &web_sys::Element, down: bool| -> (f64, f64, f64) {
		let is_page = page.as_ref() == Some(scroller);
		let bounds = scroller.get_bounding_client_rect();
		if down {
			let start = if is_page {
				0.0
			} else {
				bounds.top() + f64::from(scroller.client_top())
			};
			(
				start,
				f64::from(scroller.client_height()),
				f64::from(scroller.scroll_top()),
			)
		} else {
			let start = if is_page {
				0.0
			} else {
				bounds.left() + f64::from(scroller.client_left())
			};
			(
				start,
				f64::from(scroller.client_width()),
				f64::from(scroller.scroll_left()),
			)
		}
	};
	// The scroll position that brings `low..high` into a view `size` long.
	let next = |low: f64, high: f64, size: f64, current: f64, align: &str| -> Option<f64> {
		let length = high - low;
		match align {
			"start" => Some(current + low),
			"center" => Some(current + low - (size - length) / 2.0),
			"end" => Some(current + high - size),
			_ if low < 0.0 || length > size => Some(current + low),
			_ if high > size => Some(current + high - size),
			_ => None,
		}
	};

	if let Some(scroller) = vertical.or_else(|| page.clone()) {
		let (start, size, current) = place(&scroller, true);
		if let Some(top) = next(
			rect.top() - start,
			rect.bottom() - start,
			size,
			current,
			align,
		) {
			let options = web_sys::ScrollToOptions::new();
			options.set_top(top.max(0.0));
			options.set_behavior(behavior);
			scroller.scroll_to_with_scroll_to_options(&options);
		}
	}
	if let Some(scroller) = horizontal.or_else(|| page.clone()) {
		let (start, size, current) = place(&scroller, false);
		if let Some(left) = next(
			rect.left() - start,
			rect.right() - start,
			size,
			current,
			"nearest",
		) {
			let options = web_sys::ScrollToOptions::new();
			options.set_left(left.max(0.0));
			options.set_behavior(behavior);
			scroller.scroll_to_with_scroll_to_options(&options);
		}
	}
}

fn focus_after_render() {
	request_animation_frame(|| {
		let Some(document) = web_sys::window().and_then(|window| window.document()) else {
			return;
		};
		if focus_requested(&document) {
			return;
		}

		let Ok(candidates) = document.query_selector_all("[data-lk-focus]") else {
			return;
		};
		let target = candidates
			.length()
			.checked_sub(1)
			.and_then(|last| candidates.item(last))
			.and_then(|node| node.dyn_into::<web_sys::HtmlElement>().ok());

		if let Some(target) = target {
			let active = document.active_element();
			if active.as_ref() != Some(target.as_ref()) {
				let _ = target.focus();
			}
		}
	});
}

fn focus_requested(document: &web_sys::Document) -> bool {
	thread_local! {
		static ANSWERED: Cell<u64> = const { Cell::new(0) };
	}

	let Ok(candidates) = document.query_selector_all("[data-lk-focus-request]") else {
		return false;
	};
	let newest = (0..candidates.length())
		.filter_map(|index| {
			candidates
				.item(index)?
				.dyn_into::<web_sys::HtmlElement>()
				.ok()
		})
		.filter_map(|element| {
			let serial = element
				.get_attribute("data-lk-focus-request")?
				.parse::<u64>()
				.ok()?;
			Some((serial, element))
		})
		.max_by_key(|(serial, _)| *serial);
	let Some((serial, target)) = newest.filter(|(serial, _)| *serial > ANSWERED.get()) else {
		return false;
	};
	ANSWERED.set(serial);

	if target.tab_index() < 0 && !target.has_attribute("tabindex") {
		let _ = target.set_attribute("tabindex", "-1");
	}
	let _ = target.focus();
	true
}

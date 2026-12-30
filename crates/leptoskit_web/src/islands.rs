//! Partial hydration islands (`<lk-island>`): server serialization, global
//! registry, eager hydration, and lazy on-demand hydration.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::LazyLock;

use leptoskit_native::Element;
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::sync::Mutex;
use crate::vdom::VIsland;
use crate::vdom::VNode;
use crate::vdom::compile_element;

type IslandFactory = Arc<dyn Fn(&str) -> Result<VNode, String> + Send + Sync>;

static ISLAND_REGISTRY: LazyLock<Mutex<BTreeMap<String, IslandFactory>>> =
	LazyLock::new(|| Mutex::new(BTreeMap::new()));

/// Registers an island component constructor accepting JSON-deserializable
/// props `P` and returning a [`VNode`].
pub fn register_island<P, F>(name: impl Into<String>, render: F)
where
	P: DeserializeOwned + 'static,
	F: Fn(P) -> VNode + Send + Sync + 'static,
{
	let name = name.into();
	let factory: IslandFactory = Arc::new(move |json: &str| {
		let props: P = serde_json::from_str(json)
			.map_err(|err| format!("failed to deserialize island props: {err}"))?;
		Ok(render(props))
	});
	ISLAND_REGISTRY.lock().insert(name, factory);
}

/// Registers an island component whose body returns a shared
/// [`leptoskit_native::Element`].
pub fn register_element_island<P, F>(name: impl Into<String>, render: F)
where
	P: DeserializeOwned + 'static,
	F: Fn(P) -> Element + Send + Sync + 'static,
{
	let name = name.into();
	let style_name = name.clone();
	register_island(name, move |props: P| {
		let compiled = compile_element(render(props));
		#[cfg(all(target_arch = "wasm32", feature = "csr"))]
		if !compiled.stylesheet.is_empty() {
			crate::dom::sync_island_stylesheet(&style_name, &compiled.stylesheet);
		}

		#[cfg(not(all(target_arch = "wasm32", feature = "csr")))]
		let _ = &style_name;
		compiled.root
	});
}

/// Wraps server-rendered island output in a `<lk-island>` boundary carrying
/// JSON-serialized props for selective client hydration.
///
/// # Panics
///
/// Panics if serializing `props` to JSON fails.
#[must_use]
pub fn render_island<P: Serialize>(
	name: impl Into<String>,
	props: &P,
	lazy: bool,
	ssr_content: VNode,
) -> VNode {
	let props_json = serde_json::to_string(props).expect("island props must serialize to JSON");

	let children = match ssr_content {
		VNode::Fragment(nodes) => nodes,
		other => vec![other],
	};

	VNode::Island(Box::new(VIsland {
		name: name.into(),
		props_json,
		lazy,
		key: None,
		children,
	}))
}

/// Instantiates a registered island by name from its serialized JSON props.
///
/// Works on both native hosts (for SSR/tests) and `wasm32` browsers.
///
/// # Errors
///
/// Returns an error if `name` is not registered or `props_json` fails to
/// deserialize into the island's props type.
pub fn hydrate_island_from_json(name: &str, props_json: &str) -> Result<VNode, String> {
	let factory = ISLAND_REGISTRY
		.lock()
		.get(name)
		.cloned()
		.ok_or_else(|| format!("unknown island `{name}`"))?;
	factory(props_json)
}

/// Returns the sorted names of all registered islands.
#[must_use]
pub fn registered_islands() -> Vec<String> {
	ISLAND_REGISTRY.lock().keys().cloned().collect()
}

#[cfg(all(target_arch = "wasm32", feature = "hydrate"))]
type LazyTriggerEntry = (
	web_sys::Element,
	wasm_bindgen::closure::Closure<dyn FnMut(web_sys::Event)>,
);

#[cfg(all(target_arch = "wasm32", feature = "hydrate"))]
thread_local! {
	static LIVE_ISLANDS: std::cell::RefCell<Vec<(web_sys::Element, crate::dom::MountedHandle)>> =
		const { std::cell::RefCell::new(Vec::new()) };
	static LAZY_TRIGGERS: std::cell::RefCell<Vec<LazyTriggerEntry>> =
		const { std::cell::RefCell::new(Vec::new()) };
}

/// Disposes hydrated island owners and pending lazy triggers whose DOM
/// `<lk-island>` elements are no longer connected to the document.
#[cfg(all(target_arch = "wasm32", feature = "hydrate"))]
pub fn unmount_disconnected_islands() {
	use wasm_bindgen::JsCast as _;

	LIVE_ISLANDS.with(|live| {
		live.borrow_mut().retain(|(el, _)| el.is_connected());
	});
	LAZY_TRIGGERS.with(|triggers| {
		triggers.borrow_mut().retain(|(el, cb)| {
			let keep = el.is_connected()
				&& el.get_attribute("data-lk-hydrated").as_deref() != Some("true");
			if !keep {
				let func = cb.as_ref().unchecked_ref();
				let _ = el.remove_event_listener_with_callback("pointerenter", func);
				let _ = el.remove_event_listener_with_callback("focusin", func);
				let _ = el.remove_event_listener_with_callback("click", func);
			}

			keep
		});
	});
}

/// Hydrates all `<lk-island data-lk-island="...">` boundaries present in the
/// active browser document.
///
/// Eager islands mount immediately; islands marked `data-lk-lazy="true"` defer
/// hydration until first pointer/focus interaction or an explicit
/// [`hydrate_island_element`] call.
#[cfg(all(target_arch = "wasm32", feature = "hydrate"))]
pub fn hydrate_islands() {
	use wasm_bindgen::JsCast as _;

	unmount_disconnected_islands();

	let Some(document) = web_sys::window().and_then(|w| w.document()) else {
		return;
	};
	let Ok(nodes) = document.query_selector_all("lk-island[data-lk-island]") else {
		return;
	};

	for index in 0..nodes.length() {
		let Some(element) = nodes
			.item(index)
			.and_then(|n| n.dyn_into::<web_sys::Element>().ok())
		else {
			continue;
		};

		if element.get_attribute("data-lk-hydrated").as_deref() == Some("true") {
			continue;
		}

		if element.get_attribute("data-lk-lazy").as_deref() == Some("true") {
			attach_lazy_trigger(&element);
		} else {
			hydrate_island_element(&element);
		}
	}
}

#[cfg(all(target_arch = "wasm32", feature = "hydrate"))]
fn attach_lazy_trigger(element: &web_sys::Element) {
	use wasm_bindgen::JsCast as _;
	use wasm_bindgen::closure::Closure;

	let el_click = element.clone();
	let cb = Closure::<dyn FnMut(web_sys::Event)>::new(move |_ev: web_sys::Event| {
		if el_click.get_attribute("data-lk-hydrated").as_deref() != Some("true") {
			hydrate_island_element(&el_click);
		}
	});
	let options = web_sys::AddEventListenerOptions::new();
	options.set_once(true);
	let _ = element.add_event_listener_with_callback_and_add_event_listener_options(
		"pointerenter",
		cb.as_ref().unchecked_ref(),
		&options,
	);
	let _ = element.add_event_listener_with_callback_and_add_event_listener_options(
		"focusin",
		cb.as_ref().unchecked_ref(),
		&options,
	);
	let _ = element.add_event_listener_with_callback_and_add_event_listener_options(
		"click",
		cb.as_ref().unchecked_ref(),
		&options,
	);
	LAZY_TRIGGERS.with(|triggers| {
		triggers.borrow_mut().push((element.clone(), cb));
	});
}

/// Immediately hydrates a single `<lk-island>` DOM element.
#[cfg(all(target_arch = "wasm32", feature = "hydrate"))]
pub fn hydrate_island_element(element: &web_sys::Element) {
	LIVE_ISLANDS.with(|live| {
		live.borrow_mut().retain(|(el, _)| el.is_connected());
	});

	let Some(name) = element.get_attribute("data-lk-island") else {
		return;
	};
	let props_json = element
		.get_attribute("data-lk-props")
		.unwrap_or_else(|| "{}".to_owned());

	let _ = element.set_attribute("data-lk-hydrated", "true");
	let handle = crate::dom::hydrate_to(element.clone(), move || {
		hydrate_island_from_json(&name, &props_json).unwrap_or_else(VNode::Text)
	});
	LIVE_ISLANDS.with(|live| {
		live.borrow_mut().push((element.clone(), handle));
	});
}

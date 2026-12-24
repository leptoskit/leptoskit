//! Cloudflare Turnstile in the browser, for the app's bot check: the widget
//! runs in `interaction-only` mode, so most people never see it, and the
//! few it isn't sure about get its box over the page, as Clerk's
//! challenges do. The page's Content Security Policy must allow
//! `https://challenges.cloudflare.com` as a script and frame source.
//!
//! See [client-side rendering](https://developers.cloudflare.com/turnstile/get-started/client-side-rendering/).

use std::cell::RefCell;

use js_sys::Function;
use js_sys::Object;
use js_sys::Promise;
use js_sys::Reflect;
use wasm_bindgen::JsCast;
use wasm_bindgen::JsValue;
use wasm_bindgen::closure::Closure;
use wasm_bindgen_futures::JsFuture;

/// Turnstile's script, which renders only when asked.
const SCRIPT: &str = "https://challenges.cloudflare.com/turnstile/v0/api.js?render=explicit";

/// The box the widget sits in while it works unseen.
const UNSEEN: &str = "position:fixed;inset:0;z-index:2147483647;display:flex;align-items:center;\
                      justify-content:center;pointer-events:none;background:transparent";

/// The box while the widget asks the person something.
const ASKING: &str = "position:fixed;inset:0;z-index:2147483647;display:flex;align-items:center;\
                      justify-content:center;pointer-events:auto;background:rgba(0,0,0,0.45)";

thread_local! {
	/// Turnstile's script loading, once per page.
	static LOADING: RefCell<Option<Promise>> = const { RefCell::new(None) };
}

/// Runs the widget for `action`: its token, or `None` when the script
/// can't load, the widget fails, or the person doesn't finish.
pub(crate) async fn run(site_key: &str, action: &str) -> Option<String> {
	let window = web_sys::window()?;
	let document = window.document()?;
	let turnstile = load(&window, &document).await?;
	let render = method(&turnstile, "render")?;

	let overlay = document.create_element("div").ok()?;
	overlay.set_attribute("style", UNSEEN).ok()?;
	overlay.set_attribute("role", "dialog").ok()?;
	overlay.set_attribute("aria-modal", "true").ok()?;
	overlay
		.set_attribute("aria-label", "Check you're a person")
		.ok()?;
	overlay
		.set_attribute("data-leptoskit-human-check", "")
		.ok()?;
	let slot = document.create_element("div").ok()?;
	overlay.append_child(&slot).ok()?;

	document
		.query_selector("body")
		.ok()??
		.append_child(&overlay)
		.ok()?;

	let mut settle = None;
	let answer = Promise::new(&mut |resolve, _reject| settle = Some(resolve));
	let settle: Function = settle?;

	let finished = {
		let settle = settle.clone();
		Closure::<dyn FnMut(JsValue)>::new(move |token: JsValue| {
			let _ = settle.call1(&JsValue::NULL, &token);
		})
	};
	let failed = {
		let settle = settle.clone();
		Closure::<dyn FnMut(JsValue) -> JsValue>::new(move |_code: JsValue| {
			let _ = settle.call1(&JsValue::NULL, &JsValue::NULL);
			// Handled: the widget needn't log it or try again.
			JsValue::TRUE
		})
	};
	let gave_up = Closure::<dyn FnMut()>::new(move || {
		let _ = settle.call1(&JsValue::NULL, &JsValue::NULL);
	});
	let asking = {
		let overlay = overlay.clone();
		Closure::<dyn FnMut()>::new(move || {
			let _ = overlay.set_attribute("style", ASKING);
		})
	};
	let answered = {
		let overlay = overlay.clone();
		Closure::<dyn FnMut()>::new(move || {
			let _ = overlay.set_attribute("style", UNSEEN);
		})
	};

	let options = Object::new();
	let set = |name: &str, value: &JsValue| Reflect::set(&options, &name.into(), value).is_ok();
	let ready = set("sitekey", &site_key.into())
		&& set("action", &action.into())
		&& set("appearance", &"interaction-only".into())
		&& set("callback", finished.as_ref())
		&& set("error-callback", failed.as_ref())
		&& set("timeout-callback", gave_up.as_ref())
		&& set("unsupported-callback", gave_up.as_ref())
		&& set("before-interactive-callback", asking.as_ref())
		&& set("after-interactive-callback", answered.as_ref());

	let token = if ready {
		match render.call2(&turnstile, &slot, &options) {
			Ok(widget) => {
				let token = JsFuture::from(answer)
					.await
					.ok()
					.and_then(|token| token.as_string());

				if let Some(remove) = method(&turnstile, "remove") {
					let _ = remove.call1(&turnstile, &widget);
				}

				token
			}
			Err(_) => None,
		}
	} else {
		None
	};

	overlay.remove();
	drop((finished, failed, gave_up, asking, answered));
	token
}

/// `window.turnstile`, loading its script the first time.
async fn load(window: &web_sys::Window, document: &web_sys::Document) -> Option<JsValue> {
	if let Some(turnstile) = present(window) {
		return Some(turnstile);
	}

	let loading = LOADING.with(|loading| {
		loading
			.borrow_mut()
			.get_or_insert_with(|| inject(document))
			.clone()
	});

	if JsFuture::from(loading).await.is_err() {
		// Let a later check try again.
		LOADING.with(|loading| loading.borrow_mut().take());

		return None;
	}

	present(window)
}

/// Adds Turnstile's script to the page: a promise that settles when it
/// loads or fails to.
fn inject(document: &web_sys::Document) -> Promise {
	Promise::new(&mut |resolve, reject| {
		let added = (|| {
			let script = document.create_element("script").ok()?;
			script.set_attribute("src", SCRIPT).ok()?;
			script.set_attribute("async", "").ok()?;
			let loaded = Closure::once_into_js(move || {
				let _ = resolve.call0(&JsValue::NULL);
			});
			let failed = {
				let reject = reject.clone();
				Closure::once_into_js(move || {
					let _ = reject.call0(&JsValue::NULL);
				})
			};
			script
				.add_event_listener_with_callback("load", loaded.unchecked_ref())
				.ok()?;
			script
				.add_event_listener_with_callback("error", failed.unchecked_ref())
				.ok()?;
			document
				.query_selector("head")
				.ok()??
				.append_child(&script)
				.ok()
		})();

		if added.is_none() {
			let _ = reject.call0(&JsValue::NULL);
		}
	})
}

/// `window.turnstile`, once its script has run.
fn present(window: &web_sys::Window) -> Option<JsValue> {
	Reflect::get(window, &"turnstile".into())
		.ok()
		.filter(JsValue::is_object)
}

/// `turnstile[name]`, as a function.
fn method(turnstile: &JsValue, name: &str) -> Option<Function> {
	Reflect::get(turnstile, &name.into())
		.ok()?
		.dyn_into::<Function>()
		.ok()
}

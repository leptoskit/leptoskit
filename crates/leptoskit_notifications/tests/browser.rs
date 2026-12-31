//! Browser-side behavior of the notifications push client: what real
//! Chrome answers about availability and a page with no worker, and what
//! the receiver script — the exact bytes an app serves — does with the
//! envelope the service sends and with a click.
//!
//! The script runs in this page the way a build runs it: its text is
//! injected as a script element, which defines `window.lkn` and no
//! listeners. Its handlers are then driven with plain objects standing in
//! for push and click events, and `window.registration` and
//! `window.clients` stand in for the worker global's own. That is
//! **simulated service-worker machinery around real script execution**:
//! the parsing, the fallback, the tagging, the URL rules, and the
//! waitUntil lifetimes are the shipped script's real behavior, while the
//! browser's own `push` dispatch, notification rendering, and coalescing
//! stay unexercised here — those need a registered worker and a real
//! push service, and the enrolled-push half of this suite stops at the
//! browser's own refusals.
//!
//! Runs under `wasm-bindgen-test-runner` with a webdriver, as
//! `test:browser` does.

#![cfg(all(target_arch = "wasm32", target_os = "unknown"))]

use leptoskit_notifications::browser as lkn;
use wasm_bindgen::JsCast;
use wasm_bindgen::JsValue;
use wasm_bindgen_test::wasm_bindgen_test;

wasm_bindgen_test::wasm_bindgen_test_configure!(run_in_browser);

/// The route the suite's scripts are built with.
const ROUTE: &str = "/inbox";

/// The scopes the lifecycle suite's real workers register under. The
/// runner serves files from the package root, so these are the browser's
/// own registrations on its own origin — real install, activation, and
/// scope matching — not mocks.
const FIXTURE_SCRIPT: &str = "/tests/fixtures/sw.js";
const FIXTURE_SCOPE: &str = "/tests/fixtures/";
const SLOW_SCRIPT: &str = "/tests/fixtures/slow/sw.js";
const SLOW_SCOPE: &str = "/tests/fixtures/slow/";
const BAD_SCRIPT: &str = "/tests/fixtures/bad/sw.js";
const BAD_SCOPE: &str = "/tests/fixtures/bad/";
/// The receiver template itself, served from source: registering it runs
/// the exact bytes an app ships.
const RECEIVER_SCRIPT_URL: &str = "/src/browser/receiver.js";
const RECEIVER_SCOPE: &str = "/src/browser/";

/// Where the mocked network answers the service the enrollment calls
/// really go to.
const SERVICE_PREFIX: &str = "/_leptoskit/services/notifications/rpc";

fn window() -> web_sys::Window {
	web_sys::window().expect("the test runs in a window")
}

/// Injects the built script as a page script, the way a build would
/// evaluate it, so `window.lkn` is the shipped code and nothing attaches
/// listeners.
fn install_script() {
	let script = lkn::receiver_script(ROUTE).expect("the route builds");
	let element = window()
		.document()
		.expect("a document")
		.create_element("script")
		.expect("a script element");
	element.set_text_content(Some(&script));
	window()
		.document()
		.expect("a document")
		.body()
		.expect("a body")
		.append_child(&element)
		.expect("script appended");
}

/// Puts one same-origin window client and one foreign one in the click
/// handler's way, each recording what it is asked to do.
fn install_clients() {
	eval(
		r#"
		(() => {
			const foreign = {
				url: "https://evil.test/app",
				focus: async () => { window.__lknFocused.push("foreign"); },
				navigate: async (url) => { window.__lknNavigated.push(url); },
			};
			const mine = {
				url: window.location.origin + "/app",
				focus: async () => { window.__lknFocused.push("mine"); },
				navigate: async (url) => { window.__lknNavigated.push(url); },
			};
			window.__lknClients.push(foreign, mine);
		})();
	"#,
	);
}

/// The page's `lkn` namespace, as the injected script defined it.
fn lkn_namespace() -> js_sys::Object {
	js_sys::Reflect::get(&window().into(), &JsValue::from_str("lkn"))
		.expect("the script defined lkn")
		.dyn_into()
		.expect("lkn is an object")
}

/// Installs the stand-ins for a worker global: a registration that
/// records what it is told to show, a clients list the click reads, and
/// the counters the assertions read.
fn install_fakes() {
	eval(
		r#"
		(() => {
			const w = window;
			w.__lknShown = [];
			w.__lknOpened = [];
			w.__lknFocused = [];
			w.__lknNavigated = [];
			w.__lknClosed = 0;
			w.__lknPending = [];
			w.__lknClients = [];
			w.__lknBadges = [];
			w.__lknRegistration = {
				// One microtask of real asynchrony, so the banner lands
				// inside the lifetime rather than during the call.
				showNotification: async (title, options) => {
					await Promise.resolve();
					w.__lknShown.push({ title, options });
				},
			};
			w.registration = w.__lknRegistration;
			w.__lknClaimed = 0;
			w.clients = {
				// Recorded after one microtask, so a caller that doesn't
				// wait for the claim is caught not waiting.
				claim: async () => {
					await Promise.resolve();
					w.__lknClaimed += 1;
				},
				matchAll: async () => w.__lknClients,
				openWindow: async (url) => {
					w.__lknOpened.push(url);
					return null;
				},
			};
			// The badge API, recorded: setAppBadge answers the count it
			// was asked to set, and a zero is the clear the receiver
			// translates it to.
			try {
				navigator.setAppBadge = (count) => {
					w.__lknBadges.push(count);
					return Promise.resolve();
				};
				navigator.clearAppBadge = () => {
					w.__lknBadges.push(0);
					return Promise.resolve();
				};
			} catch (_error) {
				// A browser that locks its navigator down leaves the
				// badge untested, never the banner.
			}
			w.__lknPushEvent = (text, byteLength) => {
				const pending = [];
				const event = {
					data: byteLength == null ? null : {
						arrayBuffer: () => new ArrayBuffer(byteLength),
						text: () => text,
					},
					waitUntil: (promise) => {
						pending.push(promise);
						w.__lknPending.push(promise);
					},
				};
				return event;
			};
			w.__lknDispatchPush = (text, byteLength) => {
				// The registered listener, driven the way the browser
				// drives it: a dispatchable event carrying the payload
				// and the waitUntil the wiring registers with.
				const event = w.__lknPushEvent(text, byteLength);
				const dispatchable = new Event("push");
				dispatchable.data = event.data;
				dispatchable.waitUntil = event.waitUntil;
				w.dispatchEvent(dispatchable);
			};
			w.__lknClickEvent = (data, action) => {
				const pending = [];
				const event = {
					// The browser's own: the pressed button's id, and the
					// empty string for a click on the banner's body.
					action: action == null ? "" : action,
					notification: {
						// The browser hands the click a structured clone
						// of the options' data: an object, not text.
						data: data == null ? undefined : JSON.parse(data),
						close: () => {
							w.__lknClosed += 1;
						},
					},
					waitUntil: (promise) => {
						pending.push(promise);
						w.__lknPending.push(promise);
					},
				};
				return event;
			};
		})();
	"#,
	);
}

/// Restores the page to its no-worker state between tests.
fn remove_fakes() {
	eval(
		r#"
		(() => {
			const w = window;
			for (const name of [
				"__lknShown", "__lknOpened", "__lknFocused", "__lknNavigated",
				"__lknClosed", "__lknPending", "__lknClients", "__lknBadges",
				"__lknRegistration", "__lknPushEvent", "__lknClickEvent",
				"__lknClaimed", "__lknPosted",
			]) {
				delete w[name];
			}
			delete w.registration;
			delete w.clients;
			try {
				delete navigator.setAppBadge;
				delete navigator.clearAppBadge;
			} catch (_error) {}
		})();
	"#,
	);
}

fn eval(script: &str) {
	js_sys::eval(script).expect("the page helpers evaluate");
}

fn counter(name: &str) -> js_sys::Array {
	js_sys::Reflect::get(&window().into(), &JsValue::from_str(name))
		.expect("the counter exists")
		.dyn_into()
		.expect("the counter is an array")
}

/// The number counters the click fakes keep: banners closed, so far.
fn count(name: &str) -> u32 {
	js_sys::Reflect::get(&window().into(), &JsValue::from_str(name))
		.expect("the count exists")
		.as_f64()
		.expect("a number") as u32
}

async fn wait_for_handlers() {
	let pending = counter("__lknPending");
	let all = js_sys::Promise::all(&pending.into());
	as_promise(all.into()).await.expect("the handlers settled");
}

fn as_promise(value: JsValue) -> wasm_bindgen_futures::JsFuture {
	wasm_bindgen_futures::JsFuture::from(value.dyn_into::<js_sys::Promise>().expect("a promise"))
}

fn shown() -> Vec<js_sys::Object> {
	counter("__lknShown")
		.iter()
		.map(|value| value.dyn_into().expect("a shown record"))
		.collect()
}

/// The last shown record's `title` and `options` as readable values.
fn shown_title(record: &js_sys::Object) -> String {
	js_sys::Reflect::get(record, &JsValue::from_str("title"))
		.expect("a title")
		.as_string()
		.expect("a title string")
}

fn shown_options(record: &js_sys::Object) -> js_sys::Object {
	js_sys::Reflect::get(record, &JsValue::from_str("options"))
		.expect("options")
		.dyn_into()
		.expect("an options object")
}

fn option(options: &js_sys::Object, name: &str) -> JsValue {
	js_sys::Reflect::get(options, &JsValue::from_str(name)).unwrap_or(JsValue::UNDEFINED)
}

fn push_event(text: &str, byte_length: Option<u32>) -> js_sys::Object {
	let make = js_sys::Reflect::get(&window().into(), &JsValue::from_str("__lknPushEvent"))
		.expect("the push factory")
		.dyn_into::<js_sys::Function>()
		.expect("a function");
	let call = make
		.call2(
			&JsValue::UNDEFINED,
			&JsValue::from_str(text),
			&byte_length.map_or(JsValue::UNDEFINED, |length| {
				JsValue::from_f64(f64::from(length))
			}),
		)
		.expect("an event");
	call.dyn_into().expect("an event object")
}

fn click_event(data: &str) -> js_sys::Object {
	action_click_event(data, None)
}

/// A click on one of the banner's action buttons, or on its body when
/// `action` is `None`.
fn action_click_event(data: &str, action: Option<&str>) -> js_sys::Object {
	let make = js_sys::Reflect::get(&window().into(), &JsValue::from_str("__lknClickEvent"))
		.expect("the click factory")
		.dyn_into::<js_sys::Function>()
		.expect("a function");
	let call = make
		.call2(
			&JsValue::UNDEFINED,
			&JsValue::from_str(data),
			&action.map_or(JsValue::UNDEFINED, JsValue::from_str),
		)
		.expect("an event");
	call.dyn_into().expect("an event object")
}

async fn deliver(text: &str, byte_length: Option<u32>) {
	let deliver = js_sys::Reflect::get(&lkn_namespace(), &JsValue::from_str("deliver"))
		.expect("deliver")
		.dyn_into::<js_sys::Function>()
		.expect("a function");
	let promise = deliver
		.call1(
			&lkn_namespace().into(),
			&push_event(text, byte_length).into(),
		)
		.expect("a promise");
	as_promise(promise).await.expect("the push shown");
}

async fn click(data: &str) {
	let open = js_sys::Reflect::get(&lkn_namespace(), &JsValue::from_str("open"))
		.expect("open")
		.dyn_into::<js_sys::Function>()
		.expect("a function");
	let promise = open
		.call1(&lkn_namespace().into(), &click_event(data).into())
		.expect("a promise");
	as_promise(promise).await.expect("the click settled");
}

async fn click_action(data: &str, action: &str) {
	let open = js_sys::Reflect::get(&lkn_namespace(), &JsValue::from_str("open"))
		.expect("open")
		.dyn_into::<js_sys::Function>()
		.expect("a function");
	let promise = open
		.call1(
			&lkn_namespace().into(),
			&action_click_event(data, Some(action)).into(),
		)
		.expect("a promise");
	as_promise(promise).await.expect("the click settled");
}

fn opened() -> Vec<String> {
	counter("__lknOpened")
		.iter()
		.map(|value| value.as_string().expect("a url"))
		.collect()
}

fn focused_markers() -> Vec<String> {
	counter("__lknFocused")
		.iter()
		.map(|value| value.as_string().expect("a marker"))
		.collect()
}

fn navigated() -> Vec<String> {
	counter("__lknNavigated")
		.iter()
		.map(|value| value.as_string().expect("a url"))
		.collect()
}

fn origin() -> String {
	window().location().origin().expect("an origin")
}

/// A UUID v7 the service would have minted, for envelope tests.
fn notification_id() -> String {
	"0198c0de-7ead-7ec0-9dbe-c0ffee000001".to_owned()
}

#[wasm_bindgen_test]
async fn a_secure_chrome_reports_ready() {
	let available = lkn::availability();
	assert_eq!(available, lkn::Availability::Ready);
}

#[wasm_bindgen_test]
async fn enrolling_without_a_worker_answers_no_worker_and_prompts_nothing() {
	// This harness page has no registration: the whole enrollment stops
	// before a permission prompt or a subscription could exist.
	let error = lkn::enroll(&lkn::EnrollOptions::new("BNc6fWb6vUjEow7md8yuWQ")).await;
	assert_eq!(error, Err(lkn::EnrollError::NoWorker));
}

#[wasm_bindgen_test]
async fn a_full_envelope_shows_its_text_tag_and_data() {
	install_fakes();
	install_script();

	let id = notification_id();
	let envelope = format!(
		r#"{{"title":"Invoice paid","body":"See the inbox","lkn":"{id}","lk":{{"order":"7"}}}}"#
	);
	deliver(&envelope, Some(envelope.len() as u32)).await;

	let records = shown();
	assert_eq!(records.len(), 1, "one push, one banner");
	assert_eq!(shown_title(&records[0]), "Invoice paid");
	let options = shown_options(&records[0]);
	assert_eq!(
		option(&options, "body").as_string().expect("a body"),
		"See the inbox"
	);
	assert_eq!(option(&options, "tag").as_string().expect("a tag"), id);
	let data = option(&options, "data")
		.dyn_into::<js_sys::Object>()
		.expect("data");
	assert_eq!(
		js_sys::Reflect::get(&data, &JsValue::from_str("lkn"))
			.expect("lkn")
			.as_string()
			.expect("an id"),
		id
	);
	assert_eq!(
		js_sys::Reflect::get(
			&js_sys::Reflect::get(&data, &JsValue::from_str("lk"))
				.expect("lk")
				.dyn_into::<js_sys::Object>()
				.expect("an object"),
			&JsValue::from_str("order")
		)
		.expect("order")
		.as_string()
		.expect("a string"),
		"7"
	);

	// The same notification pushed again carries the same tag, so
	// wherever the platform coalesces, the repeat replaces.
	deliver(&envelope, Some(envelope.len() as u32)).await;
	assert_eq!(shown().len(), 2);
	assert_eq!(
		option(&shown_options(&shown()[1]), "tag")
			.as_string()
			.expect("a tag"),
		id,
		"the tag is stable across repeats"
	);

	remove_fakes();
}

#[wasm_bindgen_test]
async fn the_id_only_envelope_shows_without_data() {
	install_fakes();
	install_script();

	// The sender's minimal envelope: title and body, the id, and no data.
	let id = notification_id();
	let envelope = format!(r#"{{"title":"t","body":"b","lkn":"{id}"}}"#);
	deliver(&envelope, Some(envelope.len() as u32)).await;

	let records = shown();
	assert_eq!(records.len(), 1);
	let options = shown_options(&records[0]);
	assert_eq!(option(&options, "tag").as_string().expect("a tag"), id);
	let data = option(&options, "data")
		.dyn_into::<js_sys::Object>()
		.expect("the id rides on the banner's data for the click");
	assert_eq!(
		js_sys::Reflect::get(&data, &JsValue::from_str("lkn"))
			.expect("lkn")
			.as_string()
			.expect("an id"),
		id
	);
	assert!(
		js_sys::Reflect::get(&data, &JsValue::from_str("lk"))
			.unwrap_or(JsValue::UNDEFINED)
			.is_undefined(),
		"an envelope without data leaves none on the banner"
	);

	remove_fakes();
}

/// A data message shows nothing while a page is in view — the one case
/// a browser lets a push stay silent — and sets the badge it asked for;
/// a zero clears. Without a page in view it must not stay silent, which
/// `a_data_message_that_arrives_anyway_is_never_a_silent_push` covers.
#[wasm_bindgen_test]
async fn a_data_message_shows_nothing_but_sets_the_badge() {
	install_fakes();
	install_script();
	install_page(true, "visible");

	let id = notification_id();
	let envelope = format!(
		r#"{{"title":"Sync","body":"quiet","lkn":"{id}","lk":{{"since":"42"}},"lkdata":true,"lkbadge":3}}"#
	);
	deliver(&envelope, Some(envelope.len() as u32)).await;

	assert_eq!(shown().len(), 0, "a data message shows no banner");
	let badges = counter("__lknBadges");
	assert_eq!(badges.length(), 1, "the badge was asked for");
	assert_eq!(badges.get(0).as_f64(), Some(3.0));

	// A zero is a clear.
	let cleared = format!(r#"{{"lkn":"{id}","lkdata":true,"lkbadge":0}}"#);
	deliver(&cleared, Some(cleared.len() as u32)).await;
	assert_eq!(shown().len(), 0, "still nothing shows");
	let badges = counter("__lknBadges");
	assert_eq!(badges.get(1).as_f64(), Some(0.0), "a zero clears");

	// A badge the platform wouldn't set — negative, fractional, a
	// string — is ignored, not invented into one.
	let junk = format!(r#"{{"lkn":"{id}","lkdata":true,"lkbadge":-1,"lk":{{}},"silent":"yes"}}"#);
	deliver(&junk, Some(junk.len() as u32)).await;
	assert_eq!(
		counter("__lknBadges").length(),
		2,
		"junk badges change nothing"
	);

	remove_fakes();
}

/// The options shape the banner the receiver shows: the silent flag,
/// the image, and the web presentation set, each passed through only
/// when it is the shape the service would have sent.
#[wasm_bindgen_test]
async fn options_shape_the_banner() {
	install_fakes();
	install_script();

	let id = notification_id();
	let envelope = format!(
		r#"{{"title":"Invoice paid","body":"See it","lkn":"{id}","silent":true,"image":"https://cdn.example.test/paid.png","lkw":{{"icon":"https://cdn.example.test/icon.png","badge":"/badge.png","actions":[{{"action":"open","title":"Open"}}],"require_interaction":true,"dir":"rtl","lang":"de"}}}}"#
	);
	deliver(&envelope, Some(envelope.len() as u32)).await;

	let records = shown();
	assert_eq!(records.len(), 1);
	let options = shown_options(&records[0]);
	assert_eq!(option(&options, "silent"), JsValue::from_bool(true));
	assert_eq!(
		option(&options, "image").as_string().expect("an image"),
		"https://cdn.example.test/paid.png"
	);
	assert_eq!(
		option(&options, "icon").as_string().expect("an icon"),
		"https://cdn.example.test/icon.png"
	);
	assert_eq!(
		option(&options, "badge")
			.as_string()
			.expect("a badge shape"),
		"/badge.png"
	);
	assert_eq!(
		option(&options, "requireInteraction"),
		JsValue::from_bool(true)
	);
	assert_eq!(
		option(&options, "dir").as_string().expect("a direction"),
		"rtl"
	);
	assert_eq!(
		option(&options, "lang").as_string().expect("a language"),
		"de"
	);
	let actions = option(&options, "actions")
		.dyn_into::<js_sys::Array>()
		.expect("actions");
	assert_eq!(actions.length(), 1);
	let action =
		js_sys::Reflect::get(&actions.get(0), &JsValue::from_str("action")).expect("an action id");
	assert_eq!(action.as_string().expect("text"), "open");

	// A mistyped presentation set is dropped whole, never partly
	// honored: the banner still shows with what survived.
	let junk = format!(
		r#"{{"title":"T","body":"b","lkn":"{id}","lkw":{{"dir":"diagonal","actions":"no","lang":42}}}}"#
	);
	deliver(&junk, Some(junk.len() as u32)).await;
	let options = shown_options(&shown()[1]);
	assert!(
		option(&options, "dir").is_undefined(),
		"an unknown direction is dropped"
	);
	assert!(
		option(&options, "actions").is_undefined(),
		"junk actions are dropped"
	);
	assert!(
		option(&options, "lang").is_undefined(),
		"a mistyped language is dropped"
	);
	assert_eq!(
		option(&options, "tag").as_string().expect("a tag"),
		id,
		"the banner itself is unaffected"
	);

	remove_fakes();
}

/// A click opens the send's own link when it resolves to this origin,
/// and falls back to the inbox route for anything off it.
#[wasm_bindgen_test]
async fn a_click_opens_the_links_own_origin_and_refuses_foreign_ones() {
	install_fakes();
	install_script();
	install_clients();

	let id = notification_id();

	// A path on this origin: opened as itself.
	click(&format!(r#"{{"lkn":"{id}","lklink":"/invoice/42"}}"#)).await;
	wait_for_handlers().await;
	assert_eq!(
		navigated(),
		vec![format!("{}/invoice/42?lkn={id}", origin())],
		"the link is the click's own address, naming the notification"
	);

	// An absolute URL of this origin: itself too.
	let absolute = format!("{}/invoices?paid=1", origin());
	click(&format!(r#"{{"lkn":"{id}","lklink":"{absolute}"}}"#)).await;
	wait_for_handlers().await;
	assert_eq!(
		navigated()[1],
		format!("{absolute}&lkn={id}"),
		"an absolute same-origin link opens"
	);

	// A foreign authority — scheme-relative, absolute, or a scheme the
	// platform would navigate — falls back to the route with the id,
	// never off this origin.
	for foreign in [
		"//evil.test/invoice",
		"https://evil.test/invoice",
		"javascript:alert(1)",
	] {
		let data = serde_json::to_string(&serde_json::json!({
			"lkn": id,
			"lklink": foreign,
		}))
		.expect("a click's data");
		click(&data).await;
		wait_for_handlers().await;
	}

	let last = navigated().last().cloned().unwrap_or_default();
	assert_eq!(
		last,
		format!("{}/inbox?lkn={id}", origin()),
		"a foreign link falls back to the route"
	);
	assert!(
		opened().is_empty(),
		"no window ever opens off-origin: {:?}",
		opened()
	);
	assert!(
		focused_markers().len() >= 3,
		"the same-origin window is reused"
	);

	remove_fakes();
}

#[wasm_bindgen_test]
async fn a_missing_title_still_shows_a_truthful_banner() {
	install_fakes();
	install_script();

	// The id alone: nothing trustworthy to display, one generic banner.
	let id = notification_id();
	let envelope = format!(r#"{{"lkn":"{id}"}}"#);
	deliver(&envelope, Some(envelope.len() as u32)).await;

	let records = shown();
	assert_eq!(records.len(), 1, "the delivery is never swallowed");
	assert_eq!(shown_title(&records[0]), "New notification");
	let options = shown_options(&records[0]);
	assert_eq!(option(&options, "body").as_string().expect("a body"), "");
	assert_eq!(option(&options, "tag").as_string().expect("a tag"), id);

	// An empty title is the same refusal to invent content.
	let empty = format!(r#"{{"title":"","body":"x","lkn":"{id}"}}"#);
	deliver(&empty, Some(empty.len() as u32)).await;
	assert_eq!(shown_title(&shown()[1]), "New notification");
	assert_eq!(
		option(&shown_options(&shown()[1]), "body")
			.as_string()
			.expect("a body"),
		"",
		"an unattributable body is not shown under a generic title"
	);

	remove_fakes();
}

/// A push whose send chose a collapse key is shown under that key, so a
/// later push with the same key replaces the banner; the click still
/// carries the notification's own id. A key that isn't plain short text
/// is ignored for the id.
#[wasm_bindgen_test]
async fn a_collapse_key_is_the_banners_tag() {
	install_fakes();
	install_script();

	let id = "0198a3c2-1111-7222-8333-444455556666";
	let envelope = format!(r#"{{"title":"2 : 1","body":"b","lkn":"{id}","lktag":"match-7"}}"#);
	deliver(&envelope, Some(envelope.len() as u32)).await;
	let odd = format!(r#"{{"title":"2 : 1","body":"b","lkn":"{id}","lktag":7}}"#);
	deliver(&odd, Some(odd.len() as u32)).await;

	let records = shown();
	assert_eq!(records.len(), 2);
	assert_eq!(
		option(&shown_options(&records[0]), "tag")
			.as_string()
			.expect("a tag"),
		"match-7"
	);
	assert_eq!(
		option(&shown_options(&records[1]), "tag")
			.as_string()
			.expect("a tag"),
		id,
		"a key that is not text falls back to the id"
	);

	remove_fakes();
}

#[wasm_bindgen_test]
async fn broken_envelopes_still_show_one_banner_under_the_fallback_tag() {
	install_fakes();
	install_script();

	for (text, length) in [
		("not json at all", Some(15_u32)),
		("[1, 2, 3]", Some(9)),
		(r#"{"title":42,"body":{},"lkn":7}"#, Some(30)),
		(r#"{"title":"late","body":"b","lkn":"id"}"#, Some(5_000)),
		("", Some(0)),
	] {
		deliver(text, length).await;
	}

	let records = shown();
	assert_eq!(records.len(), 5, "every push answers one banner");

	for record in &records {
		assert_eq!(shown_title(record), "New notification");
		assert_eq!(
			option(&shown_options(record), "tag")
				.as_string()
				.expect("a tag"),
			"leptoskit",
			"broken pushes collapse under the fallback tag"
		);
	}

	// The oversized one is not parsed at all, so its honest-looking text
	// never shows.
	assert_eq!(
		option(&shown_options(&records[3]), "body")
			.as_string()
			.expect("a body"),
		""
	);

	remove_fakes();
}

#[wasm_bindgen_test]
async fn long_text_is_clipped_not_dropped() {
	install_fakes();
	install_script();

	let long_title = "x".repeat(300);
	let long_body = "y".repeat(2_500);
	let envelope = format!(
		r#"{{"title":"{long_title}","body":"{long_body}","lkn":"{}"}}"#,
		notification_id()
	);
	deliver(&envelope, Some(envelope.len() as u32)).await;

	let record = &shown()[0];
	let title = shown_title(record);
	assert_eq!(title.chars().count(), 200, "the title clips to its bound");
	assert!(title.ends_with('…'), "the clip is visible");
	let body = option(&shown_options(record), "body")
		.as_string()
		.expect("a body");
	assert_eq!(body.chars().count(), 2_000, "the body clips to its bound");

	remove_fakes();
}

#[wasm_bindgen_test]
async fn a_click_focuses_the_same_origin_window_on_the_inbox_route() {
	install_fakes();
	install_script();
	install_clients();

	let id = notification_id();
	click(&format!(r#"{{"lkn":"{id}"}}"#)).await;
	wait_for_handlers().await;

	assert_eq!(count("__lknClosed"), 1, "the banner closes");
	let focused = focused_markers();
	assert_eq!(focused, vec!["mine"], "the same-origin window focuses");
	assert!(opened().is_empty(), "no second window opens");
	assert_eq!(
		navigated(),
		vec![format!("{}/inbox?lkn={}", origin(), id)],
		"the focused window lands on the inbox route with the id"
	);

	remove_fakes();
}

#[wasm_bindgen_test]
async fn a_click_without_a_window_opens_the_route_with_the_id() {
	install_fakes();
	install_script();

	let id = notification_id();
	click(&format!(r#"{{"lkn":"{id}"}}"#)).await;
	wait_for_handlers().await;

	assert_eq!(count("__lknClosed"), 1);
	assert_eq!(opened(), vec![format!("{}/inbox?lkn={}", origin(), id)]);

	remove_fakes();
}

/// A worker a page has just registered doesn't control that page until
/// its next load, and `WindowClient.navigate` is refused for a page the
/// worker doesn't control: the tab a person enrolled from would be
/// focused by a click and left where it was. Claiming on activation is
/// what puts that tab within the click's reach.
#[wasm_bindgen_test]
async fn activating_claims_the_pages_already_open() {
	install_fakes();
	install_script();

	let activate = js_sys::Reflect::get(&lkn_namespace(), &JsValue::from_str("activate"))
		.expect("the namespace")
		.dyn_into::<js_sys::Function>()
		.expect("the receiver exports its activate handler");
	let promise = activate.call0(&lkn_namespace().into()).expect("a promise");
	assert_eq!(count("__lknClaimed"), 0, "the claim is asynchronous");
	as_promise(promise).await.expect("activation settled");
	assert_eq!(
		count("__lknClaimed"),
		1,
		"the open pages are claimed inside the activation's lifetime"
	);

	// The registered listener hands that same work to `waitUntil`, so the
	// browser keeps the worker alive until the claim lands.
	eval(
		r#"
		(() => {
			const event = new Event("activate");
			event.waitUntil = (promise) => { window.__lknPending.push(promise); };
			window.dispatchEvent(event);
		})();
	"#,
	);
	let lifetime = counter("__lknPending")
		.pop()
		.dyn_into::<js_sys::Promise>()
		.expect("the activation registered a lifetime");
	as_promise(lifetime.into())
		.await
		.expect("the lifetime resolves");
	assert!(count("__lknClaimed") >= 2, "the listener claims too");

	remove_fakes();
}

/// A banner's action buttons are not the banner's body: the click says
/// which one was pressed, and the page the click opens is told — as
/// `lka` beside the notification's id — instead of every button behaving
/// like a plain click.
#[wasm_bindgen_test]
async fn an_action_button_click_carries_its_action_to_the_page() {
	install_fakes();
	install_script();
	install_clients();

	let id = notification_id();
	click_action(&format!(r#"{{"lkn":"{id}"}}"#), "approve").await;
	wait_for_handlers().await;
	assert_eq!(
		navigated(),
		vec![format!("{}/inbox?lkn={id}&lka=approve", origin())],
		"the pressed action rides the route"
	);

	// The send's own link carries it too, and the value is encoded: an
	// action id is the sender's text, never a second query parameter.
	click_action(
		&format!(r#"{{"lkn":"{id}","lklink":"/invoice/42?tab=pay"}}"#),
		"a&b=c",
	)
	.await;
	wait_for_handlers().await;
	assert_eq!(
		navigated()[1],
		format!("{}/invoice/42?tab=pay&lkn={id}&lka=a%26b%3Dc", origin())
	);

	// A click on the body — the browser's empty action — adds nothing,
	// and neither does an action longer than any the service sends.
	click(&format!(r#"{{"lkn":"{id}"}}"#)).await;
	click_action(&format!(r#"{{"lkn":"{id}"}}"#), &"x".repeat(101)).await;
	wait_for_handlers().await;
	let plain = format!("{}/inbox?lkn={id}", origin());
	assert_eq!(navigated()[2..], [plain.clone(), plain]);

	remove_fakes();
}

#[wasm_bindgen_test]
async fn payload_content_cannot_choose_where_a_click_goes() {
	install_fakes();
	install_script();
	install_clients();

	// The envelope's data carries URLs and routes of its own; the id is
	// not a UUID; a `link` is smuggled in. None of it may reach the
	// address line.
	click(
		r#"{"lkn":"not-a-uuid","lk":{"url":"https://evil.test/x","route":"/elsewhere","link":"javascript:alert(1)"}}"#,
	)
	.await;
	wait_for_handlers().await;

	assert_eq!(focused_markers(), vec!["mine"]);
	assert_eq!(
		navigated(),
		vec![format!("{}/inbox", origin())],
		"no id on the address line, and no foreign route"
	);
	assert_eq!(opened(), Vec::<String>::new());

	remove_fakes();
}

#[wasm_bindgen_test]
async fn foreign_windows_are_never_focused() {
	install_fakes();
	install_script();
	install_clients();

	click(r#"{"lkn":"0198c0de-7ead-7ec0-9dbe-c0ffee000001"}"#).await;
	wait_for_handlers().await;

	assert_eq!(
		focused_markers(),
		vec!["mine"],
		"only this origin's window is used, foreign first or not"
	);
	assert_eq!(navigated().len(), 1, "one navigation, on this origin");

	remove_fakes();
}

#[wasm_bindgen_test]
async fn a_mis_built_route_is_refused_at_click_time() {
	// The builder refuses these routes; this simulates a hand-edited
	// build that baked one in anyway, so the script's own origin check is
	// what stands.
	for baked in [
		"//evil.test/inbox",
		"javascript:alert(1)",
		"https://evil.test/x",
	] {
		install_fakes();
		let script = lkn::RECEIVER_SCRIPT.replace(
			"\"__LKN_INBOX_ROUTE__\"",
			&serde_json::to_string(baked).expect("a literal"),
		);
		let element = window()
			.document()
			.expect("a document")
			.create_element("script")
			.expect("a script element");
		element.set_text_content(Some(&script));
		window()
			.document()
			.expect("a document")
			.body()
			.expect("a body")
			.append_child(&element)
			.expect("appended");

		click(r#"{"lkn":"0198c0de-7ead-7ec0-9dbe-c0ffee000001"}"#).await;
		wait_for_handlers().await;

		assert_eq!(count("__lknClosed"), 1, "{baked}: the banner closes");
		assert!(opened().is_empty(), "{baked}: nothing opens");
		assert!(navigated().is_empty(), "{baked}: nothing navigates");

		remove_fakes();
	}
}

#[wasm_bindgen_test]
async fn the_wait_until_promise_covers_the_whole_show() {
	install_fakes();
	install_script();

	let id = notification_id();
	let envelope = format!(r#"{{"title":"t","body":"b","lkn":"{id}"}}"#);

	// Dispatch through the registered listener, as the browser would, so
	// the wiring's `event.waitUntil(deliver(event))` is what registers
	// the lifetime.
	let dispatch = js_sys::Reflect::get(&window().into(), &JsValue::from_str("__lknDispatchPush"))
		.expect("the dispatch helper")
		.dyn_into::<js_sys::Function>()
		.expect("a function");
	dispatch
		.call2(
			&JsValue::UNDEFINED,
			&JsValue::from_str(&envelope),
			&JsValue::from_f64(f64::from(envelope.len() as u32)),
		)
		.expect("dispatched");

	let event_promise = counter("__lknPending")
		.pop()
		.dyn_into::<js_sys::Promise>()
		.expect("the registered lifetime");

	assert!(
		shown().is_empty(),
		"nothing is shown before the lifetime resolves"
	);
	as_promise(event_promise.into())
		.await
		.expect("the lifetime resolves");
	assert_eq!(shown().len(), 1, "the banner is inside the lifetime");

	remove_fakes();
}

// ---------------------------------------------------------------------------
// Receiving: what the worker tells open pages, and what the page's own
// `Receiver` makes of it.
// ---------------------------------------------------------------------------

/// Puts one same-origin window client in the handlers' way that can be
/// posted to, recording what it is sent. `answers` makes it a page with a
/// listening app: it acknowledges a tap the way the page-side receiver
/// does, by posting the token back to the worker's message handler.
fn install_page(answers: bool, visibility: &str) {
	eval(&format!(
		r#"
		(() => {{
			window.__lknPosted = [];
			window.__lknClients.push({{
				url: window.location.origin + "/app",
				visibilityState: "{visibility}",
				focus: async () => {{ window.__lknFocused.push("page"); }},
				navigate: async (url) => {{ window.__lknNavigated.push(url); }},
				postMessage: (message) => {{
					window.__lknPosted.push(JSON.stringify(message));
					const token = message.lkn_event && message.lkn_event.token;
					if ({answers} && token) {{
						setTimeout(() => window.lkn.message({{ data: {{ lkn_ack: token }} }}), 0);
					}}
				}},
			}});
		}})();
	"#
	));
}

/// What the posted-to page was sent, in order, each without the token
/// the worker mints per message.
fn posted() -> Vec<serde_json::Value> {
	counter("__lknPosted")
		.iter()
		.map(|value| {
			let mut message: serde_json::Value =
				serde_json::from_str(&value.as_string().expect("a posted message"))
					.expect("posted JSON");
			if let Some(event) = message
				.get_mut("lkn_event")
				.and_then(serde_json::Value::as_object_mut)
			{
				event.remove("token");
			}
			message
		})
		.collect()
}

/// A page whose app is listening takes the tap itself — the id, the
/// link as a path, the pressed action, and the send's data — and is not
/// reloaded.
#[wasm_bindgen_test]
async fn a_click_hands_the_tap_to_a_listening_page_instead_of_reloading_it() {
	install_fakes();
	install_script();
	install_page(true, "visible");

	let id = notification_id();
	let absolute = format!("{}/invoice/42?tab=pay", origin());
	click_action(
		&format!(r#"{{"lkn":"{id}","lklink":"{absolute}","lk":{{"invoice":42}}}}"#),
		"approve",
	)
	.await;
	wait_for_handlers().await;

	assert_eq!(count("__lknClosed"), 1, "the banner closes");
	assert_eq!(focused_markers(), vec!["page"], "the page is focused");
	assert_eq!(
		posted(),
		vec![serde_json::json!({ "lkn_event": {
			"kind": "opened",
			"id": id,
			"link": "/invoice/42?tab=pay",
			"action": "approve",
			"data": { "invoice": 42 },
		} })],
		"the page is told what was tapped"
	);
	assert!(
		navigated().is_empty() && opened().is_empty(),
		"a page that took the tap is not reloaded: {:?}",
		navigated()
	);

	// A link off this origin never reaches the page as a link.
	click(&format!(
		r#"{{"lkn":"{id}","lklink":"https://evil.test/a"}}"#
	))
	.await;
	wait_for_handlers().await;
	assert_eq!(posted()[1]["lkn_event"]["link"], serde_json::Value::Null);
	assert_eq!(posted()[1]["lkn_event"]["action"], serde_json::Value::Null);

	remove_fakes();
}

/// A page that can be posted to but never answers — an app that doesn't
/// listen, or a page still loading — is brought to the address as before.
#[wasm_bindgen_test]
async fn a_click_reloads_a_page_that_never_answers() {
	install_fakes();
	install_script();
	install_page(false, "visible");

	let id = notification_id();
	click(&format!(r#"{{"lkn":"{id}","lklink":"/invoice/42"}}"#)).await;
	wait_for_handlers().await;

	assert_eq!(posted().len(), 1, "the page was offered the tap");
	assert_eq!(
		navigated(),
		vec![format!("{}/invoice/42?lkn={id}", origin())],
		"an unanswered tap falls back to opening the address, which names the notification"
	);

	remove_fakes();
}

/// A push that shows a banner also tells the pages that are open, so an
/// open inbox can refresh.
#[wasm_bindgen_test]
async fn a_shown_push_tells_the_open_pages() {
	install_fakes();
	install_script();
	install_page(true, "visible");

	let id = notification_id();
	let envelope = format!(r#"{{"title":"Paid","body":"b","lkn":"{id}","lk":{{"invoice":42}}}}"#);
	deliver(&envelope, Some(envelope.len() as u32)).await;

	assert_eq!(shown().len(), 1, "the banner still shows");
	assert_eq!(
		posted(),
		vec![serde_json::json!({ "lkn_event": {
			"kind": "shown",
			"id": id,
			"data": { "invoice": 42 },
		} })]
	);

	remove_fakes();
}

/// The service never pushes a data message to a browser. One that
/// arrives anyway must not be a push that shows nothing: with a page in
/// view the page gets the data and nothing shows, and with none the
/// worker shows one banner rather than letting the browser show its own
/// or drop the subscription.
#[wasm_bindgen_test]
async fn a_data_message_that_arrives_anyway_is_never_a_silent_push() {
	install_fakes();
	install_script();

	let id = notification_id();
	let envelope = format!(
		r#"{{"title":"Sync","lkn":"{id}","lk":{{"since":"42"}},"lkdata":true,"lkbadge":3}}"#
	);

	// No page in view: one banner, under the notification's tag.
	deliver(&envelope, Some(envelope.len() as u32)).await;
	assert_eq!(
		shown().len(),
		1,
		"a push with no page in view shows a banner"
	);
	assert_eq!(shown_title(&shown()[0]), "Sync");
	assert_eq!(
		option(&shown_options(&shown()[0]), "tag").as_string(),
		Some(id.clone())
	);

	// A page that is open but hidden doesn't count as in view.
	install_page(true, "hidden");
	deliver(&envelope, Some(envelope.len() as u32)).await;
	assert_eq!(shown().len(), 2, "a hidden page is not a page in view");

	// A page in view: the data reaches it and nothing shows.
	eval("window.__lknClients.length = 0;");
	install_page(true, "visible");
	deliver(&envelope, Some(envelope.len() as u32)).await;
	assert_eq!(shown().len(), 2, "with a page in view nothing shows");
	assert_eq!(
		posted(),
		vec![serde_json::json!({ "lkn_event": {
			"kind": "data",
			"id": id,
			"data": { "since": "42" },
			"badge": 3,
		} })],
		"the page in view gets the data"
	);

	remove_fakes();
}

/// The badge is set inside the push's lifetime: the handler's promise
/// doesn't settle before the platform has answered the badge call, so
/// the browser can't stop the worker with the badge still unset.
#[wasm_bindgen_test]
async fn the_badge_is_set_before_the_push_settles() {
	install_fakes();
	install_script();
	eval(
		r"
		navigator.setAppBadge = (count) =>
			new Promise((resolve) => setTimeout(() => {
				window.__lknBadges.push(count);
				resolve();
			}, 20));
	",
	);

	let id = notification_id();
	let envelope = format!(r#"{{"title":"t","body":"b","lkn":"{id}","lkbadge":7}}"#);
	deliver(&envelope, Some(envelope.len() as u32)).await;

	let badges = counter("__lknBadges");
	assert_eq!(badges.length(), 1, "the badge landed inside the lifetime");
	assert_eq!(badges.get(0).as_f64(), Some(7.0));
	assert_eq!(shown().len(), 1, "and the banner shows as always");

	remove_fakes();
}

/// Runs `script` and awaits the promise it evaluates to.
async fn settle(script: &str) {
	as_promise(js_sys::eval(script).expect("the script evaluates"))
		.await
		.expect("the script's promise resolves");
}

/// The whole round trip on one page: the shipped worker script hands a
/// tap to a page, the page's own `Receiver` — the API an app uses —
/// delivers it as a typed event and answers, and the worker, answered,
/// leaves the page where it is.
#[wasm_bindgen_test]
async fn the_page_receiver_takes_a_tap_from_the_worker_and_answers_it() {
	install_fakes();
	install_script();
	// A client that delivers the worker's message the way the browser
	// does: as a `message` event on `navigator.serviceWorker`, whose
	// source the page answers through.
	eval(
		r#"
		(() => {
			const channel = new MessageChannel();
			channel.port2.onmessage = (event) => window.lkn.message({ data: event.data });
			window.__lknChannel = channel;
			window.__lknClients.push({
				url: window.location.origin + "/app",
				visibilityState: "visible",
				focus: async () => { window.__lknFocused.push("page"); },
				navigate: async (url) => { window.__lknNavigated.push(url); },
				postMessage: (message) => {
					navigator.serviceWorker.dispatchEvent(new MessageEvent("message", {
						data: message,
						source: channel.port1,
					}));
				},
			});
		})();
	"#,
	);

	let mut receiver = lkn::Receiver::new();
	let id = notification_id();
	click_action(
		&format!(r#"{{"lkn":"{id}","lklink":"/invoice/42","lk":{{"invoice":42}}}}"#),
		"approve",
	)
	.await;
	wait_for_handlers().await;

	let delivered = receiver.next().await.expect("the tap is delivered");
	let lkn::Received::Opened(opened) = delivered else {
		panic!("a tap, not {delivered:?}");
	};
	assert_eq!(opened.notification, Some(id.parse().expect("a uuid")));
	assert_eq!(opened.link.as_deref(), Some("/invoice/42"));
	assert_eq!(opened.action.as_deref(), Some("approve"));
	assert_eq!(opened.data.get("invoice"), Some(&serde_json::json!(42)));
	assert!(!opened.launched, "the page was already open");
	assert_eq!(opened.route("/inbox"), "/invoice/42");
	assert!(
		navigated().is_empty(),
		"the worker heard the page's answer and did not reload it: {:?}",
		navigated()
	);

	// A push that shows while the page is open arrives the same way.
	let envelope = format!(r#"{{"title":"Paid","lkn":"{id}","lk":{{"invoice":43}}}}"#);
	deliver(&envelope, Some(envelope.len() as u32)).await;
	let delivered = receiver.next().await.expect("the arrival is delivered");
	let lkn::Received::Shown(arrived) = delivered else {
		panic!("an arrival, not {delivered:?}");
	};
	assert_eq!(arrived.notification, Some(id.parse().expect("a uuid")));
	assert_eq!(
		receiver.pending().await.expect("nothing else"),
		Vec::new(),
		"nothing else is waiting"
	);

	// Another worker's messages are not the receiver's.
	settle(
		r#"
		navigator.serviceWorker.dispatchEvent(new MessageEvent("message", {
			data: { type: "cache-updated" },
		}));
		Promise.resolve()
	"#,
	)
	.await;
	assert_eq!(receiver.pending().await.expect("still nothing"), Vec::new());

	drop(receiver);
	eval("window.__lknChannel.port1.close(); delete window.__lknChannel;");
	remove_fakes();
}

/// A page the worker opened for a click reads the tap from its own
/// address — the tap that launched it — and cleans the address, so a
/// reload doesn't report the tap again.
#[wasm_bindgen_test]
async fn a_page_opened_by_a_click_reads_the_tap_from_its_address() {
	let before = window().location().href().expect("an address");
	let id = notification_id();
	eval(&format!(
		r#"history.replaceState(history.state, "", "/invoice/42?tab=pay&lkn={id}&lka=approve#top");"#
	));

	let mut receiver = lkn::Receiver::new();
	let delivered = receiver.pending().await.expect("the launch tap");
	let [lkn::Received::Opened(opened)] = delivered.as_slice() else {
		panic!("one tap, not {delivered:?}");
	};
	assert!(opened.launched, "the tap is the one that opened the page");
	assert_eq!(opened.notification, Some(id.parse().expect("a uuid")));
	assert_eq!(opened.action.as_deref(), Some("approve"));
	assert_eq!(opened.route("/inbox"), "/invoice/42?tab=pay#top");

	let after = window().location();
	assert_eq!(after.pathname().expect("a path"), "/invoice/42");
	assert_eq!(after.search().expect("a query"), "?tab=pay");
	assert_eq!(after.hash().expect("a fragment"), "#top");

	// A second receiver on the cleaned address reports nothing.
	drop(receiver);
	let mut again = lkn::Receiver::new();
	assert_eq!(again.pending().await.expect("nothing"), Vec::new());

	eval(&format!(
		r#"history.replaceState(history.state, "", {});"#,
		serde_json::to_string(&before).expect("a string")
	));
}

// ---------------------------------------------------------------------------
// The enrollment lifecycle: real workers, mocked boundaries.
//
// Two boundaries stand between this suite and a live push setup, and
// both are replaced here, clearly marked:
//
// - **The provider boundary.** `ServiceWorkerRegistration.prototype
//   .pushManager` answers a fake keyed by registration scope: behind the real
//   one stand a permission prompt and a push service this suite has no provider
//   for. The fake answers the same calls (`getSubscription`, `subscribe`,
//   per-subscription `unsubscribe`) with scripted results and records what was
//   asked.
// - **The network boundary.** `window.fetch` answers a recorder that scripts
//   the RPC routes the enrollment calls really go to — the app's
//   `rpc.service_token`, and the notifications service's register, list, and
//   revoke operations — with the JSON the real ones give. The calls themselves
//   are the browser client's real ones: same-origin fetch, the service's route
//   prefix, the typed credential, the forwarded identity's bearer token.
//
// Everything between those boundaries is the browser's real machinery:
// the workers are registered, installed, activated, and matched by scope
// by the browser itself, over the runner's own localhost origin.
// ---------------------------------------------------------------------------

/// Installs both boundaries and their helpers, from the browser's own
/// zero: any registration a previous test left behind — a panic can skip
/// its cleanup — is unregistered first, and the client's service
/// identity is forgotten, so the app is asked for the person's token
/// again exactly as a fresh launch would be.
async fn install_boundaries() {
	let _ = js("navigator.serviceWorker
			.getRegistrations()
			.then((all) => Promise.all(all.map((registration) => registration.unregister())))")
	.await;
	leptoskit_rpc::client::reauthenticate();
	install_fake_push_manager();
	install_fake_fetch();
}

/// The provider boundary: a fake `pushManager` keyed by registration
/// scope.
fn install_fake_push_manager() {
	eval(
		r#"
		(() => {
			const w = window;

			// The suite's application server key: 65 bytes, exposed as the
			// base64url the enroll options take.
			const keyBytes = new Uint8Array(65);
			keyBytes[0] = 4;
			for (let i = 1; i < 65; i += 1) {
				keyBytes[i] = (i * 31 + 7) & 255;
			}
			const otherKey = new Uint8Array(65);
			otherKey[0] = 4;
			for (let i = 1; i < 65; i += 1) {
				otherKey[i] = (i * 13 + 5) & 255;
			}
			w.__lknVapidKey = btoa(String.fromCharCode(...keyBytes))
				.replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");

			// The fake PushManager's state, keyed by the registration's
			// absolute scope, so every read of `pushManager` on one
			// registration sees the same subscription.
			w.__lknPushStates = new Map();
			w.__lknUnsubscribed = [];
			let serial = 0;
			const state = (scope) => {
				if (!w.__lknPushStates.has(scope)) {
					w.__lknPushStates.set(scope, { subscription: null, subscribes: 0 });
				}
				return w.__lknPushStates.get(scope);
			};
			const bytes = (array) => new Uint8Array(array).buffer;
			const subscription = (endpoint, appKeyBytes) => {
				const p256dh = new Uint8Array(65);
				p256dh[0] = 2;
				const auth = new Uint8Array(16).fill(7);
				return {
					endpoint,
					expirationTime: null,
					options: {
						userVisibleOnly: true,
						applicationServerKey: bytes(appKeyBytes),
					},
					getKey: (name) =>
						name === "p256dh" ? p256dh.slice().buffer
						: name === "auth" ? auth.slice().buffer
						: null,
					unsubscribe: async () => {
						w.__lknUnsubscribed.push(endpoint);
						return true;
					},
				};
			};
			const decode = (keyB64Url) => {
				const binary = atob(keyB64Url.replace(/-/g, "+").replace(/_/g, "/"));
				const key = new Uint8Array(binary.length);
				for (let i = 0; i < binary.length; i += 1) {
					key[i] = binary.charCodeAt(i);
				}
				return key;
			};
			w.__lknSeed = (scope, endpoint, keyB64Url) => {
				state(scope).subscription = subscription(endpoint, decode(keyB64Url));
			};
			w.__lknSeedOtherKey = (scope, endpoint) => {
				state(scope).subscription = subscription(endpoint, otherKey);
			};
			w.__lknSubscriptionAt = (scope) =>
				state(scope).subscription && state(scope).subscription.endpoint;
			w.__lknSubscribesAt = (scope) => state(scope).subscribes;

			if (!w.__lknRestorePushManager) {
				const descriptor = Object.getOwnPropertyDescriptor(
					ServiceWorkerRegistration.prototype,
					"pushManager",
				);
				Object.defineProperty(ServiceWorkerRegistration.prototype, "pushManager", {
					configurable: true,
					get() {
						const held = state(this.scope);
						return {
							getSubscription: async () => held.subscription,
							subscribe: async (options) => {
								held.subscribes += 1;
								if (w.__lknSubscribeRefusal) {
									throw w.__lknSubscribeRefusal;
								}
								serial += 1;
								held.subscription = subscription(
									`https://push.test/push/${serial}`,
									new Uint8Array(options.applicationServerKey),
								);
								return held.subscription;
							},
						};
					},
				});
				w.__lknRestorePushManager = () => {
					Object.defineProperty(
						ServiceWorkerRegistration.prototype,
						"pushManager",
						descriptor,
					);
				};
			}
		})();
	"#,
	);
}

/// The network boundary: a recording `fetch` that answers the RPC routes
/// the enrollment calls really go to.
fn install_fake_fetch() {
	eval(
		r#"
		(() => {
			const w = window;
			const real = w.fetch.bind(w);
			const json = (status, value) => new Response(JSON.stringify(value), { status });
			const summary = {
				id: "6ec0f4b1-0000-7000-8000-0000000000f1",
				platform: "web_push",
				created_at: "2026-11-15T00:00:00Z",
				invalidated_at: null,
			};
			w.__lknRequests = [];
			w.__lknRouteAnswers = {};
			const defaults = {
				"/rpc/rpc.service_token": () =>
					json(200, { token: "lkn-test-token", expires_in: 300 }),
				"/_leptoskit/services/notifications/rpc/register_push_endpoint": () =>
					json(200, summary),
				"/_leptoskit/services/notifications/rpc/push_endpoints": () =>
					json(200, { items: [], end: null, has_more: false }),
				"/_leptoskit/services/notifications/rpc/revoke_push_endpoint": () =>
					new Response("null", { status: 200 }),
			};
			w.fetch = async (input, init) => {
				const url = typeof input === "string" ? input : input.url;
				const headers = init && init.headers;
				// The RPC client sends its JSON as bytes.
				const sent = init && init.body;
				const body = sent instanceof Uint8Array ? new TextDecoder().decode(sent) : sent;
				w.__lknRequests.push({
					url,
					method: init && init.method,
					authorization: headers && headers.get
						? headers.get("authorization")
						: undefined,
					idempotency_key: headers && headers.get
						? headers.get("idempotency-key")
						: undefined,
					body,
				});
				// A query carries its arguments after the route.
				const route = url.split("?")[0];
				const answer = w.__lknRouteAnswers[route] || defaults[route];
				return answer ? answer(body) : real(input, init);
			};
			w.__lknRestoreFetch = () => {
				w.fetch = real;
			};
		})();
	"#,
	);
}

/// Restores the page between lifecycle tests: both boundaries off, the
/// recorded state gone, and every registration the suite made
/// unregistered, so the next test starts from the browser's own zero.
async fn remove_boundaries() {
	eval("window.__lknRestorePushManager(); window.__lknRestoreFetch();");
	let _ = js("navigator.serviceWorker
			.getRegistrations()
			.then((all) => Promise.all(all.map((registration) => registration.unregister())))")
	.await;
	eval(
		r#"
		for (const name of [
			"__lknVapidKey", "__lknPushStates", "__lknUnsubscribed",
			"__lknSeed", "__lknSeedOtherKey", "__lknSubscriptionAt",
			"__lknSubscribesAt", "__lknRestorePushManager", "__lknRequests",
			"__lknRouteAnswers", "__lknRestoreFetch", "__lknSubscribeRefusal",
		]) {
			delete window[name];
		}
	"#,
	);
}

/// The suite's application server key, as the enroll options take it.
fn vapid_key() -> String {
	eval_string("window.__lknVapidKey")
}

/// One script's absolute scope on this origin.
fn at(path: &str) -> String {
	format!("{}{}", origin(), path)
}

/// A synchronous page expression's string.
fn eval_string(script: &str) -> String {
	js_sys::eval(script)
		.expect("the expression evaluates")
		.as_string()
		.expect("a string")
}

/// A page expression that settles: the script must evaluate to a promise.
async fn js(script: &str) -> JsValue {
	let value = js_sys::eval(script).expect("the script evaluates");
	as_promise(value).await.expect("the script settles")
}

/// Registers a real worker from the served fixtures.
async fn register_fixture(script_url: &str) -> lkn::Registration {
	lkn::register(script_url, lkn::RegisterOptions::default())
		.await
		.expect("the fixture registers")
}

/// Seeds a fake subscription holding `endpoint` under this app's key at
/// `scope` (the registration's absolute scope URL).
fn seed(scope: &str, endpoint: &str) {
	eval(&format!(
		"window.__lknSeed({}, {}, window.__lknVapidKey);",
		serde_json::to_string(scope).expect("a scope literal"),
		serde_json::to_string(endpoint).expect("an endpoint literal"),
	));
}

/// The recorded requests, parsed.
fn requests() -> serde_json::Value {
	serde_json::from_str(&eval_string("JSON.stringify(window.__lknRequests)"))
		.expect("the recorder holds JSON")
}

/// The recorded requests to one route. A query's arguments follow it.
fn requests_to(route: &str) -> Vec<serde_json::Value> {
	let path = format!("{SERVICE_PREFIX}/{route}");
	requests()
		.as_array()
		.expect("an array")
		.iter()
		.filter(|request| {
			request["url"]
				.as_str()
				.and_then(|url| url.split('?').next())
				== Some(path.as_str())
		})
		.cloned()
		.collect()
}

/// Scripts a revoke acknowledgement or explicit failure.
fn answer_revoke(status: u16, body: &str) {
	eval(&format!(
		r#"window.__lknRouteAnswers["{SERVICE_PREFIX}/revoke_push_endpoint"] = async () =>
		new Response({body:?}, {{ status: {status} }});"#,
	));
}

/// Scripts the service's answer to the request for its Web Push key.
fn answer_web_push_key(status: u16, body: &str) {
	eval(&format!(
		r#"window.__lknRouteAnswers["{SERVICE_PREFIX}/web_push_key"] = async () =>
		new Response({body:?}, {{ status: {status} }});"#,
	));
}

/// Enrollment over a real registration, a real activation wait, and the
/// real browser transport: the typed credential reaches the service's
/// own route same-origin, signed with the identity the app's server
/// minted for the signed-in person.
#[wasm_bindgen_test]
async fn enrollment_rides_a_real_worker_and_reaches_the_service_over_rpc() {
	install_boundaries().await;
	let registration = register_fixture(FIXTURE_SCRIPT).await;

	let mut options = lkn::EnrollOptions::new(vapid_key()).app_version("2.1.0");
	options.worker_scope = Some(FIXTURE_SCOPE.to_owned());
	let enrollment = lkn::enroll(&options).await.expect("the browser enrolls");

	assert_eq!(
		enrollment.endpoint.to_string(),
		"6ec0f4b1-0000-7000-8000-0000000000f1"
	);

	// The app minted the person's token first, then the service's own
	// route took the typed credential, signed with it.
	let token: Vec<_> = requests()
		.as_array()
		.expect("an array")
		.iter()
		.filter(|request| request["url"].as_str() == Some("/rpc/rpc.service_token"))
		.cloned()
		.collect();
	assert_eq!(token.len(), 1, "the app was asked for one service token");
	assert_eq!(token[0]["method"], "POST");

	let register = requests_to("register_push_endpoint");
	assert_eq!(register.len(), 1);
	assert_eq!(register[0]["method"], "POST");
	assert_eq!(register[0]["authorization"], "Bearer lkn-test-token");
	assert!(
		register[0]["idempotency_key"]
			.as_str()
			.is_some_and(|key| !key.is_empty())
	);
	let body: serde_json::Value =
		serde_json::from_str(register[0]["body"].as_str().expect("a body")).expect("JSON");
	assert_eq!(
		body["credential"]["web_push"]["endpoint"],
		"https://push.test/push/1"
	);
	let keys = body["credential"]["web_push"]["keys"]
		.as_object()
		.expect("keys");
	assert!(keys.contains_key("p256dh") && keys.contains_key("auth"));

	// The browser's own details rode along with no app code — its
	// language in canonical case, its `Intl` time zone — beside the
	// version the app named.
	let language = eval_string("navigator.language");
	let time_zone = eval_string("Intl.DateTimeFormat().resolvedOptions().timeZone");
	assert_eq!(
		body["device"],
		serde_json::to_value(lkn::device_details(
			Some(language),
			Some(time_zone),
			Some("2.1.0".to_owned())
		))
		.expect("JSON"),
		"{body}"
	);
	assert_eq!(body["device"]["app_version"], "2.1.0");
	assert!(body["device"]["locale"].is_string(), "{body}");
	assert!(body["device"]["time_zone"].is_string(), "{body}");

	// The browser was asked to subscribe exactly once, with this app's
	// key, and the registration's worker is the active one waited for.
	assert_eq!(
		eval_string(&format!(
			"String(window.__lknSubscribesAt({}))",
			serde_json::to_string(&at(FIXTURE_SCOPE)).expect("a scope literal")
		)),
		"1"
	);
	assert!(registration.active().expect("readable").is_some());

	remove_boundaries().await;
}

/// The browser asks the service for its public key as the signed-in
/// person, and the subscription is made for the key it was given.
#[wasm_bindgen_test]
async fn enrollment_uses_the_key_the_service_answers() {
	install_boundaries().await;
	let _registration = register_fixture(FIXTURE_SCRIPT).await;
	answer_web_push_key(200, &serde_json::json!(vapid_key()).to_string());

	let mut options = lkn::EnrollOptions::from_service()
		.await
		.expect("the service answers its key");
	assert_eq!(options, lkn::EnrollOptions::new(vapid_key()));

	let asked = requests_to("web_push_key");
	assert_eq!(asked.len(), 1, "one call for one key: {asked:?}");
	assert_eq!(asked[0]["authorization"], "Bearer lkn-test-token");
	assert!(
		requests_to("register_push_endpoint").is_empty(),
		"asking for the key enrolls nothing"
	);

	options.worker_scope = Some(FIXTURE_SCOPE.to_owned());
	let first = lkn::enroll(&options).await.expect("the browser enrolls");
	// The browser holds a subscription for that key now, so this reuses it.
	// One made for any other key answers `KeyMismatch`.
	let second = lkn::enroll(&options).await.expect("the replay enrolls");
	assert_eq!(first, second);
	assert_eq!(
		eval_string(&format!(
			"String(window.__lknSubscribesAt({}))",
			serde_json::to_string(&at(FIXTURE_SCOPE)).expect("a scope literal")
		)),
		"1"
	);

	remove_boundaries().await;
}

/// A service with no Web Push set up and one that can't be asked are
/// different answers: the app hides the switch for the first, and tries
/// again later for the second.
#[wasm_bindgen_test]
async fn a_service_without_web_push_is_not_a_failed_call() {
	install_boundaries().await;

	answer_web_push_key(200, "null");
	let error = lkn::EnrollOptions::from_service()
		.await
		.expect_err("there is no key");
	assert!(
		matches!(error, lkn::EnrollError::Unavailable(_)),
		"{error:?}"
	);

	answer_web_push_key(503, "ServerError|try again");
	let error = lkn::EnrollOptions::from_service()
		.await
		.expect_err("the service can't answer");
	assert!(matches!(error, lkn::EnrollError::Enroll(_)), "{error:?}");
	assert!(requests_to("register_push_endpoint").is_empty());

	remove_boundaries().await;
}

/// A second enroll replays the subscription the browser already holds:
/// no new prompt-shaped call, the same endpoint id, the person's own
/// idempotent re-registration.
#[wasm_bindgen_test]
async fn a_second_enroll_replays_the_same_subscription_and_endpoint() {
	install_boundaries().await;
	let _registration = register_fixture(FIXTURE_SCRIPT).await;
	seed(&at(FIXTURE_SCOPE), "https://push.test/push/held");

	let mut options = lkn::EnrollOptions::new(vapid_key());
	options.worker_scope = Some(FIXTURE_SCOPE.to_owned());
	let first = lkn::enroll(&options).await.expect("the first enrolls");
	let second = lkn::enroll(&options).await.expect("the replay enrolls");

	assert_eq!(first, second, "the same browser, the same endpoint");
	assert_eq!(
		eval_string(&format!(
			"String(window.__lknSubscribesAt({}))",
			serde_json::to_string(&at(FIXTURE_SCOPE)).expect("a scope literal")
		)),
		"0",
		"the held subscription was reused, never re-subscribed"
	);
	assert_eq!(requests_to("register_push_endpoint").len(), 2);

	remove_boundaries().await;
}

/// A denied origin is mapped through the `Notification` constructor — a
/// function, not an object — and enrollment stops before anything is
/// asked of the worker or the network.
#[wasm_bindgen_test]
async fn a_denied_origin_answers_denied_and_touches_nothing() {
	install_boundaries().await;
	eval(
		r#"
		(() => {
			const fake = function Notification() {};
			fake.permission = "denied";
			window.__lknRealNotification = Object.getOwnPropertyDescriptor(
				window,
				"Notification",
			);
			Object.defineProperty(window, "Notification", {
				value: fake,
				configurable: true,
			});
		})();
	"#,
	);

	assert_eq!(lkn::availability(), lkn::Availability::Denied);

	let mut options = lkn::EnrollOptions::new(vapid_key());
	options.worker_scope = Some(FIXTURE_SCOPE.to_owned());
	assert_eq!(
		lkn::enroll(&options).await,
		Err(lkn::EnrollError::Denied),
		"the standing refusal answers before any worker or route is touched"
	);
	assert_eq!(requests().as_array().expect("an array").len(), 0);

	eval(
		r#"
		Object.defineProperty(
			window,
			"Notification",
			window.__lknRealNotification,
		);
		delete window.__lknRealNotification;
	"#,
	);
	remove_boundaries().await;
}

/// A refused subscription surfaces the browser's own error, and nothing
/// is enrolled or sent.
#[wasm_bindgen_test]
async fn a_refused_subscription_surfaces_the_browser_error() {
	install_boundaries().await;
	let _registration = register_fixture(FIXTURE_SCRIPT).await;
	eval(r#"window.__lknSubscribeRefusal = new Error("NotAllowedError: the gesture ran out");"#);

	let mut options = lkn::EnrollOptions::new(vapid_key());
	options.worker_scope = Some(FIXTURE_SCOPE.to_owned());
	let error = lkn::enroll(&options)
		.await
		.expect_err("the browser refuses");
	assert!(
		matches!(&error, lkn::EnrollError::Subscribe(message) if message.contains("gesture")),
		"the browser's refusal is the error: {error:?}"
	);
	assert_eq!(requests_to("register_push_endpoint").len(), 0);

	remove_boundaries().await;
}

/// A subscription created for another sender's key is refused, not
/// enrolled: claiming it would end in delivery that can never arrive,
/// and replacing it would silently destroy whatever sender holds it.
#[wasm_bindgen_test]
async fn a_subscription_for_another_sender_is_refused() {
	install_boundaries().await;
	let _registration = register_fixture(FIXTURE_SCRIPT).await;
	eval(&format!(
		"window.__lknSeedOtherKey({}, \"https://push.test/push/other-sender\");",
		serde_json::to_string(&at(FIXTURE_SCOPE)).expect("a scope literal"),
	));

	let mut options = lkn::EnrollOptions::new(vapid_key());
	options.worker_scope = Some(FIXTURE_SCOPE.to_owned());
	assert_eq!(
		lkn::enroll(&options).await,
		Err(lkn::EnrollError::KeyMismatch)
	);
	assert_eq!(requests_to("register_push_endpoint").len(), 0);
	assert_eq!(
		eval_string(&format!(
			"window.__lknSubscriptionAt({})",
			serde_json::to_string(&at(FIXTURE_SCOPE)).expect("a scope literal")
		)),
		"https://push.test/push/other-sender",
		"the other sender's subscription is left exactly where it was"
	);

	remove_boundaries().await;
}

/// `getRegistration` answers any scope it covers, so a broader worker
/// answers for a scope it doesn't cover; enrollment refuses the
/// stand-in, and a scope nothing covers answers `NoWorker`.
#[wasm_bindgen_test]
async fn a_broader_worker_never_stands_in_for_a_missing_scope() {
	install_boundaries().await;
	let _registration = register_fixture(FIXTURE_SCRIPT).await;

	let mut options = lkn::EnrollOptions::new(vapid_key());
	options.worker_scope = Some("/tests/fixtures/deeper/".to_owned());
	assert_eq!(
		lkn::enroll(&options).await,
		Err(lkn::EnrollError::Scope(
			"/tests/fixtures/deeper/".to_owned()
		)),
		"the fixture at /tests/fixtures/ must not be enrolled as /tests/fixtures/deeper/"
	);

	options.worker_scope = Some("/nowhere/".to_owned());
	assert_eq!(
		lkn::enroll(&options).await,
		Err(lkn::EnrollError::NoWorker),
		"a scope no registration covers answers no worker"
	);
	assert_eq!(requests_to("register_push_endpoint").len(), 0);

	remove_boundaries().await;
}

/// Enrollment waits for the selected worker's own activation rather than
/// racing its install.
#[wasm_bindgen_test]
async fn enrollment_waits_for_the_selected_workers_activation() {
	install_boundaries().await;
	let registration = register_fixture(SLOW_SCRIPT).await;

	let mut options = lkn::EnrollOptions::new(vapid_key());
	options.worker_scope = Some(SLOW_SCOPE.to_owned());
	let started = js_sys::Date::now();
	let _enrollment = lkn::enroll(&options)
		.await
		.expect("the slow worker enrolls");
	let waited = js_sys::Date::now() - started;

	assert!(
		waited >= 500.0,
		"the 700 ms install was waited out, not raced: {waited} ms"
	);
	assert!(
		registration.active().expect("readable").is_some(),
		"the worker is active by the time enrollment answers"
	);

	remove_boundaries().await;
}

/// A worker whose install fails errors the enrollment in bounded time
/// instead of hanging the gesture. The browser clears a registration
/// whose only worker went redundant without activating — the service
/// workers spec's answer to a failed install — so an enrollment that looks
/// after that sees no registration at that scope. One that looks while the
/// install is still failing sees the worker go. Which comes first is the
/// browser's, and each says so.
#[wasm_bindgen_test]
async fn a_worker_that_never_activates_errors_instead_of_hanging() {
	install_boundaries().await;
	let _registration = register_fixture(BAD_SCRIPT).await;

	let mut options = lkn::EnrollOptions::new(vapid_key());
	options.worker_scope = Some(BAD_SCOPE.to_owned());
	let started = js_sys::Date::now();
	let error = lkn::enroll(&options).await.expect_err("the failed install");
	let took = js_sys::Date::now() - started;

	assert!(
		matches!(
			error,
			lkn::EnrollError::NoWorker | lkn::EnrollError::Unavailable(_)
		),
		"{error:?}"
	);
	assert!(took < 10_000.0, "the failure is bounded: {took} ms");
	assert_eq!(requests_to("register_push_endpoint").len(), 0);

	remove_boundaries().await;
}

/// Reconcile renews what the browser already holds under the enrollment
/// the app saved, and never subscribes; with nothing held it answers
/// `None` and touches no route.
#[wasm_bindgen_test]
async fn reconcile_registers_what_is_held_and_never_prompts() {
	install_boundaries().await;
	let _held = register_fixture(FIXTURE_SCRIPT).await;
	let _fresh = register_fixture(RECEIVER_SCRIPT_URL).await;
	seed(&at(FIXTURE_SCOPE), "https://push.test/push/held");

	let saved = lkn::Enrollment {
		endpoint: "6ec0f4b1-0000-7000-8000-0000000000f1"
			.parse()
			.expect("a uuid"),
	};
	let mut held = lkn::EnrollOptions::new(vapid_key());
	held.worker_scope = Some(FIXTURE_SCOPE.to_owned());
	let enrollment = lkn::reconcile(&held, Some(&saved))
		.await
		.expect("reconcile runs")
		.expect("held");
	assert_eq!(enrollment, saved, "the same enrollment stands");
	assert_eq!(
		eval_string(&format!(
			"String(window.__lknSubscribesAt({}))",
			serde_json::to_string(&at(FIXTURE_SCOPE)).expect("a scope literal")
		)),
		"0",
		"reading a subscription prompts nothing"
	);
	let calls = requests_to("register_push_endpoint");
	assert_eq!(calls.len(), 1);
	let body: serde_json::Value =
		serde_json::from_str(calls[0]["body"].as_str().expect("a body")).expect("JSON");
	assert_eq!(
		body["renews"],
		saved.endpoint.to_string(),
		"a launch renews the saved enrollment; it never enrolls: {body}"
	);

	// The receiver's own scope holds no subscription: `None` is the app's
	// cue to offer the gesture that `enroll` can then act on.
	let mut fresh = lkn::EnrollOptions::new(vapid_key());
	fresh.worker_scope = Some(RECEIVER_SCOPE.to_owned());
	assert_eq!(
		lkn::reconcile(&fresh, Some(&saved))
			.await
			.expect("reconcile runs"),
		None,
		"no subscription held: the app's cue to offer the gesture"
	);
	assert_eq!(
		requests_to("register_push_endpoint").len(),
		1,
		"nothing was registered for an absent subscription"
	);

	remove_boundaries().await;
}

/// A browser that holds a subscription is never enrolled by a launch on
/// its own: without the enrollment this person saved — a subscription the
/// previous account left behind, or one this person turned off — reconcile
/// answers `None` and registers nothing. And an enrollment the service no
/// longer has stays gone: the launch hears so, registers nothing, and
/// leaves the browser's subscription alone.
#[wasm_bindgen_test]
async fn reconcile_never_enrolls_and_never_brings_a_revoked_enrollment_back() {
	install_boundaries().await;
	let _held = register_fixture(FIXTURE_SCRIPT).await;
	seed(&at(FIXTURE_SCOPE), "https://push.test/push/left-behind");

	let mut options = lkn::EnrollOptions::new(vapid_key());
	options.worker_scope = Some(FIXTURE_SCOPE.to_owned());
	assert_eq!(
		lkn::reconcile(&options, None)
			.await
			.expect("reconcile runs"),
		None,
		"no saved enrollment: this person never opted in here"
	);
	assert_eq!(
		requests_to("register_push_endpoint").len(),
		0,
		"a held subscription alone enrolls nobody"
	);

	// The service's own answer to a renewal of an enrollment it no longer
	// has: not found, in the words the client reads.
	eval(&format!(
		r#"
	window.__lknRouteAnswers["{SERVICE_PREFIX}/register_push_endpoint"] = async () =>
		new Response(
			"ServerError|this enrollment is gone: it was revoked or erased on the server, so nothing was registered; enrolling again takes the person's own gesture",
			{{status: 404}}
		);
	"#
	));
	let saved = lkn::Enrollment {
		endpoint: "6ec0f4b1-0000-7000-8000-0000000000f1"
			.parse()
			.expect("a uuid"),
	};
	assert_eq!(
		lkn::reconcile(&options, Some(&saved))
			.await
			.expect("a revoked enrollment is an answer, not a failure"),
		None,
		"the service no longer has it: drop it and offer the switch"
	);
	let calls = requests_to("register_push_endpoint");
	assert_eq!(calls.len(), 1, "one renewal, and no enrollment after it");
	let body: serde_json::Value =
		serde_json::from_str(calls[0]["body"].as_str().expect("a body")).expect("JSON");
	assert_eq!(body["renews"], saved.endpoint.to_string(), "{body}");
	assert_eq!(
		eval_string("JSON.stringify(window.__lknUnsubscribed)"),
		"[]",
		"the browser's subscription is left alone"
	);

	// Any other refusal is still a failure the app sees, and the saved
	// enrollment stands for the next launch.
	eval(&format!(
		r#"
	window.__lknRouteAnswers["{SERVICE_PREFIX}/register_push_endpoint"] = async () =>
		new Response("ServerError|no such route", {{status: 404}});
	"#
	));
	assert!(matches!(
		lkn::reconcile(&options, Some(&saved)).await,
		Err(lkn::EnrollError::Enroll(_))
	));

	remove_boundaries().await;
}

/// Disable revokes the enrollment and preserves both browser subscriptions.
#[wasm_bindgen_test]
async fn disable_revokes_without_unsubscribing() {
	install_boundaries().await;
	let _enrolled = register_fixture(FIXTURE_SCRIPT).await;
	let _other = register_fixture(RECEIVER_SCRIPT_URL).await;
	seed(&at(FIXTURE_SCOPE), "https://push.test/push/mine");
	seed(&at(RECEIVER_SCOPE), "https://push.test/push/theirs");

	let mut options = lkn::EnrollOptions::new(vapid_key());
	options.worker_scope = Some(FIXTURE_SCOPE.to_owned());
	let enrollment = lkn::enroll(&options).await.expect("the browser enrolls");

	lkn::disable(&enrollment)
		.await
		.expect("the disable completes");

	let revoke = requests_to("revoke_push_endpoint");
	assert_eq!(revoke.len(), 1);
	let body: serde_json::Value =
		serde_json::from_str(revoke[0]["body"].as_str().expect("a body")).expect("JSON");
	assert_eq!(body["endpoint"], enrollment.endpoint.to_string());
	assert_eq!(
		eval_string("JSON.stringify(window.__lknUnsubscribed)"),
		"[]",
		"disable never unsubscribes"
	);
	assert_eq!(
		eval_string(&format!(
			"window.__lknSubscriptionAt({})",
			serde_json::to_string(&at(RECEIVER_SCOPE)).expect("a scope literal")
		)),
		"https://push.test/push/theirs",
		"the other scope's subscription stayed"
	);

	remove_boundaries().await;
}

/// A stale handle whose subscription the browser has replaced leaves the
/// replacement alone: the revoke still lands, nothing is unsubscribed.
#[wasm_bindgen_test]
async fn a_stale_handle_leaves_a_replaced_subscription_alone() {
	install_boundaries().await;
	let _registration = register_fixture(FIXTURE_SCRIPT).await;
	seed(&at(FIXTURE_SCOPE), "https://push.test/push/old");

	let mut options = lkn::EnrollOptions::new(vapid_key());
	options.worker_scope = Some(FIXTURE_SCOPE.to_owned());
	let enrollment = lkn::enroll(&options).await.expect("the browser enrolls");

	// The browser rotated the subscription out from under the handle.
	seed(&at(FIXTURE_SCOPE), "https://push.test/push/new");
	lkn::disable(&enrollment)
		.await
		.expect("the stale disable still completes");

	assert_eq!(requests_to("revoke_push_endpoint").len(), 1);
	assert_eq!(
		eval_string("JSON.stringify(window.__lknUnsubscribed)"),
		"[]",
		"the replacement subscription was never touched"
	);
	assert_eq!(
		eval_string(&format!(
			"window.__lknSubscriptionAt({})",
			serde_json::to_string(&at(FIXTURE_SCOPE)).expect("a scope literal")
		)),
		"https://push.test/push/new"
	);

	remove_boundaries().await;
}

/// A missing endpoint is unconfirmed, even absent from the first list page.
#[wasm_bindgen_test]
async fn a_missing_endpoint_is_not_a_revoke_acknowledgement() {
	install_boundaries().await;
	let _registration = register_fixture(FIXTURE_SCRIPT).await;
	seed(&at(FIXTURE_SCOPE), "https://push.test/push/held");

	let mut options = lkn::EnrollOptions::new(vapid_key());
	options.worker_scope = Some(FIXTURE_SCOPE.to_owned());
	let enrollment = lkn::enroll(&options).await.expect("the browser enrolls");

	answer_revoke(404, "ServerError|no such endpoint");
	lkn::disable(&enrollment)
		.await
		.expect_err("a 404 is not an acknowledgement");
	answer_revoke(500, "ServerError|the service is down");
	assert!(matches!(
		lkn::disable(&enrollment).await,
		Err(lkn::DisableError::Revoke(_))
	));
	assert_eq!(requests_to("push_endpoints").len(), 0);

	assert_eq!(
		eval_string("JSON.stringify(window.__lknUnsubscribed)"),
		"[]",
		"the browser subscription remains reusable"
	);

	remove_boundaries().await;
}

/// Failure stays explicit; retries use a stable key through the real client.
#[wasm_bindgen_test]
async fn a_refused_revoke_stays_explicit_and_touches_nothing() {
	install_boundaries().await;
	let _registration = register_fixture(FIXTURE_SCRIPT).await;
	seed(&at(FIXTURE_SCOPE), "https://push.test/push/held");

	let mut options = lkn::EnrollOptions::new(vapid_key());
	options.worker_scope = Some(FIXTURE_SCOPE.to_owned());
	let enrollment = lkn::enroll(&options).await.expect("the browser enrolls");

	eval(&format!(
		r#"window.__lknRouteAnswers["{SERVICE_PREFIX}/revoke_push_endpoint"] = async () => {{ throw new TypeError("response lost"); }};"#
	));
	let error = lkn::disable(&enrollment)
		.await
		.expect_err("the refused revoke");
	assert!(matches!(error, lkn::DisableError::Revoke(_)));
	assert_eq!(
		eval_string("JSON.stringify(window.__lknUnsubscribed)"),
		"[]",
		"a failed revoke leaves the browser subscription for the retry"
	);

	assert_eq!(requests_to("push_endpoints").len(), 0);
	let restored: lkn::Enrollment =
		serde_json::from_str(&serde_json::to_string(&enrollment).expect("serialize handle"))
			.expect("reload handle");
	// The service recovers: the same disable now runs end to end.
	answer_revoke(200, "null");
	lkn::disable(&restored)
		.await
		.expect("the retried disable completes");
	let calls = requests_to("revoke_push_endpoint");
	assert_eq!(calls[0]["idempotency_key"], calls[1]["idempotency_key"]);
	assert_eq!(
		calls[0]["idempotency_key"],
		format!("notifications:disable:{}", enrollment.endpoint)
	);
	assert_eq!(
		eval_string("JSON.stringify(window.__lknUnsubscribed)"),
		"[]"
	);

	remove_boundaries().await;
}

/// The next account reuses the subscription, and a stale handle cannot remove
/// it.
#[wasm_bindgen_test]
async fn confirmed_revoke_reuses_subscription_and_stale_handle_never_unsubscribes() {
	install_boundaries().await;
	let _registration = register_fixture(FIXTURE_SCRIPT).await;
	seed(&at(FIXTURE_SCOPE), "https://push.test/push/reused");
	let mut options = lkn::EnrollOptions::new(vapid_key());
	options.worker_scope = Some(FIXTURE_SCOPE.to_owned());
	let old = lkn::enroll(&options).await.expect("first account");
	lkn::disable(&old).await.expect("confirmed revoke");
	// The service returns a fresh id when the next account enrolls the same
	// URL.
	eval(&format!(
		r#"
	window.__lknRouteAnswers["{SERVICE_PREFIX}/register_push_endpoint"] = async () =>
		new Response(JSON.stringify({{
			id: "6ec0f4b1-0000-7000-8000-0000000000f2", platform: "web_push",
			created_at: "2026-11-15T00:00:00Z", invalidated_at: null
		}}), {{status: 200}});
	"#
	));
	let new = lkn::enroll(&options).await.expect("next account");
	assert_ne!(old.endpoint, new.endpoint);
	answer_revoke(404, "ServerError|no such endpoint");
	assert!(matches!(
		lkn::disable(&old).await,
		Err(lkn::DisableError::Revoke(_))
	));
	assert_eq!(requests_to("push_endpoints").len(), 0);
	for call in requests_to("revoke_push_endpoint") {
		let body: serde_json::Value = serde_json::from_str(call["body"].as_str().unwrap()).unwrap();
		assert_eq!(body["endpoint"], old.endpoint.to_string());
	}
	assert_eq!(
		eval_string("JSON.stringify(window.__lknUnsubscribed)"),
		"[]"
	);
	let calls = requests_to("register_push_endpoint");
	assert_eq!(calls[0]["body"], calls[1]["body"]);
	assert_eq!(
		eval_string(&format!(
			"String(window.__lknSubscribesAt({:?}))",
			at(FIXTURE_SCOPE)
		)),
		"0"
	);
	remove_boundaries().await;
}

/// A tap the page received is recorded as an open with one call: the
/// page's own, same-origin, signed with the person's forwarded identity
/// — the worker has no such identity and calls nothing. A tap with no
/// notification to name calls nothing either, and a refusal comes back
/// as the error it is.
#[wasm_bindgen_test]
async fn an_opened_tap_is_recorded_with_one_call_as_the_person() {
	install_boundaries().await;
	eval(&format!(
		r#"window.__lknRouteAnswers["{SERVICE_PREFIX}/mark_opened"] = async () =>
		new Response("null", {{ status: 200 }});"#,
	));

	let id = notification_id();
	let opened = lkn::Opened {
		notification: Some(id.parse().expect("a uuid")),
		link: Some("/invoice/42".into()),
		action: Some("approve".into()),
		..lkn::Opened::default()
	};
	assert!(matches!(opened.mark_opened().await, Ok(true)));

	let calls = requests_to("mark_opened");
	assert_eq!(calls.len(), 1, "one call for one tap: {calls:?}");
	assert_eq!(calls[0]["method"], "POST");
	assert_eq!(calls[0]["authorization"], "Bearer lkn-test-token");
	let body: serde_json::Value =
		serde_json::from_str(calls[0]["body"].as_str().expect("a body")).expect("JSON");
	assert_eq!(
		body,
		serde_json::json!({ "notification": id }),
		"the open names the notification and nothing else"
	);

	// Nothing to name: a tap whose payload carried no readable id.
	assert!(matches!(
		lkn::Opened::default().mark_opened().await,
		Ok(false)
	));
	assert_eq!(requests_to("mark_opened").len(), 1, "no call was made");

	// The service no longer holds it for this person.
	eval(&format!(
		r#"window.__lknRouteAnswers["{SERVICE_PREFIX}/mark_opened"] = async () =>
		new Response("ServerError|no notification with this id is in your inbox", {{ status: 404 }});"#,
	));
	assert!(opened.mark_opened().await.is_err());
	assert_eq!(requests_to("mark_opened").len(), 2);

	remove_boundaries().await;
}

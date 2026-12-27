//! The public demo's pages: the front door, sign-in with its demo inbox,
//! and Notes' notebook with the account menu.
//!
//! Every page is a leptoskit component tree written with builder calls. The
//! demo service renders it on the server, in the admin's paper, ink, ember,
//! and mint, and the browser hydrates the same tree compiled to Wasm: the
//! countdown, the drawers, the new-day dialog, and every request a page
//! makes are this crate's Rust, on both sides.
//!
//! What a page knows is a small, safe [`Page`] value the service builds from
//! the visitor's pass and session. The server renders from it and hands the
//! same value to the browser, so both build the same tree.

mod chrome;
mod front;
pub mod model;
mod notes;
pub mod ops;
mod sign_in;

use std::sync::Arc;
use std::time::Duration;

pub use front::noscript_form;
use leptoskit::hooks::Clock;
use leptoskit::hooks::use_clock;
use leptoskit::prelude::Element;
use leptoskit::reactive::Get;
use leptoskit::reactive::Memo;
use leptoskit::reactive::Owner;
use leptoskit::reactive::RwSignal;
use leptoskit::reactive::Set;
use leptoskit::reactive::Signal;
use leptoskit::reactive::use_context;
use leptoskit::web::HtmlNode;
use leptoskit::web::MetaContext;
use leptoskit::web::RawHtml;
use leptoskit::web::html;

use crate::model::Context;
use crate::model::Page;
pub use crate::notes::noscript as noscript_notes;
pub use crate::sign_in::noscript as noscript_sign_in;

/// What every page keeps while it is open: the clock it counts down on, and
/// the pieces of the chrome that open and close.
#[derive(Clone)]
pub(crate) struct Shell {
	/// The day and the addresses the page was made with.
	context: Arc<Context>,
	/// How long the page has been open. Zero while the server renders and
	/// on the browser's first pass, so both word the countdown the same.
	clock: Clock,
	/// Whether less than ten minutes remain.
	late: Signal<bool>,
	/// Whether the "What's real?" panel is open.
	band_open: RwSignal<bool>,
	/// Whether the new-day dialog is open.
	reset_open: RwSignal<bool>,
	/// What the polite status region says.
	announcement: RwSignal<String>,
}

impl Shell {
	fn new(context: Context) -> Self {
		let context = Arc::new(context);
		let clock = use_clock(Duration::from_secs(1));
		let late = {
			let context = Arc::clone(&context);
			Memo::new(move |_| model::is_late(seconds_after(&context, clock.get())))
		};

		Self {
			context,
			clock,
			late: late.into(),
			band_open: RwSignal::new(false),
			reset_open: RwSignal::new(false),
			announcement: RwSignal::new(String::new()),
		}
	}

	/// Whole seconds to the reset, measured from the server's clock and
	/// counted forward on this page's.
	fn seconds_to_reset(&self) -> impl Fn() -> i64 + Clone + Send + Sync + 'static {
		let context = Arc::clone(&self.context);
		let clock = self.clock;
		move || seconds_after(&context, clock.get())
	}

	/// Tells a screen reader `message` without moving focus. The region is
	/// emptied first, so saying the same thing twice is heard twice.
	fn announce(&self, message: &str) {
		let announcement = self.announcement;
		let message = message.to_owned();
		announcement.set(String::new());
		spawn(async move {
			leptoskit::query::sleep(Duration::from_millis(30)).await;
			announcement.try_set(message);
		});
	}
}

fn seconds_after(context: &Context, elapsed: Duration) -> i64 {
	context.seconds_to_reset_after(i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX))
}

/// Runs `task` on the page's executor.
///
/// The browser is one thread, and the service is a multi-thread Tokio
/// runtime. `leptoskit::reactive::spawn` picks the one that matches: a local
/// task on Wasm, and a Send task on the server.
pub(crate) fn spawn(task: impl Future<Output = ()> + Send + 'static) {
	leptoskit::reactive::spawn(task);
}

/// Leaves this page for `address`, as a full page load. On the server there
/// is no page to leave.
pub(crate) fn go(address: &str) {
	#[cfg(feature = "hydrate")]
	if let Some(window) = web_sys::window() {
		let _ = window.location().assign(address);
	}

	#[cfg(not(feature = "hydrate"))]
	let _ = address;
}

/// Opens `address` in a new tab that has no handle on this page. On the
/// server there is no page to open it from.
pub(crate) fn open_tab(address: &str) {
	#[cfg(feature = "hydrate")]
	if let Some(window) = web_sys::window() {
		let _ = window.open_with_url_and_target_and_features(address, "_blank", "noopener");
	}

	#[cfg(not(feature = "hydrate"))]
	let _ = address;
}

/// Text made safe for HTML text and attribute values.
#[must_use]
pub fn escape(text: &str) -> String {
	text.replace('&', "&amp;")
		.replace('<', "&lt;")
		.replace('>', "&gt;")
		.replace('"', "&quot;")
		.replace('\'', "&#39;")
}

/// What the document around a page needs that only the server has: the
/// stylesheet, and plain HTML for a visitor without scripts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Document {
	/// The page's whole stylesheet: font faces, the admin's colour tokens,
	/// and the demo's own rules.
	pub style: String,
	/// Plain HTML placed first in the body, already escaped.
	pub before: String,
}

/// Renders the requested page for SSR, populating `<head>` metadata and
/// dehydrating the [`Page`] payload for browser hydration.
///
/// The service provides the [`Page`] and the [`Document`] as context for the
/// request it is answering.
pub fn render_page() -> HtmlNode {
	let document = use_context::<Document>().unwrap_or_default();
	let page = use_context::<Page>().expect("the route provides the page it is rendering");

	if let Some(meta) = MetaContext::current() {
		meta.set_title(page.title());
		meta.set_meta(
			"viewport",
			"width=device-width, initial-scale=1, viewport-fit=cover",
		);
		meta.set_meta("color-scheme", "light dark");
		meta.set_meta("robots", "noindex");

		if !document.style.is_empty() {
			meta.add_head_node(html::style().raw_html(RawHtml::trusted(document.style)));
		}
	}

	if let Some(shared) = Owner::current_shared_context()
		&& shared.is_hydrating()
		&& let Ok(json) = serde_json::to_string(&page)
	{
		let id = shared.next_id();
		shared.write_data(id, json);
	}

	// The requests to Auth, signing in and out, are mutations, which keep
	// their state here.
	leptoskit::query::QueryClient::new().provide();
	let shell = Shell::new(page.context().clone());
	let build = screen_of(&shell, page, false);
	let screen = HtmlNode::native(build());

	if document.before.is_empty() {
		screen
	} else {
		HtmlNode::Fragment(vec![
			screen,
			HtmlNode::raw(RawHtml::trusted(document.before)),
		])
	}
}

/// The function that builds the page's tree, with the page's own state made
/// once beside it. When `live` is true (browser hydration), starts the page's
/// background fetches.
fn screen_of(shell: &Shell, page: Page, live: bool) -> Box<dyn Fn() -> Element + Send + Sync> {
	let shell = shell.clone();

	match page {
		Page::Front(door) => {
			let front = front::Front::new();
			Box::new(move || front::page(&shell, &door, front))
		}
		Page::SignIn(view) => {
			let view = Arc::new(view);
			let state = sign_in::State::new(&shell, &view);
			if live {
				sign_in::open(&shell, &view, &state);
			}

			Box::new(move || sign_in::page(&shell, &view, &state))
		}
		Page::Notes(welcome) => {
			let welcome = Arc::new(welcome);
			let state = notes::State::new();
			if live {
				notes::open(&shell, &welcome, &state);
			}

			Box::new(move || notes::page(&shell, &welcome, &state))
		}
	}
}

/// Opens the new-day dialog, once, when the server names a different day
/// than the one this page was made for.
///
/// A dropped stream proves nothing: the page opens it again, and only a
/// server that says another day's name opens the dialog.
#[cfg(all(target_arch = "wasm32", feature = "hydrate"))]
fn watch_generation(shell: &Shell) {
	use leptoskit::reactive::Effect;
	use leptoskit::reactive::GetUntracked;
	use leptoskit::reactive::With;

	let watch = leptoskit::rpc::use_stream(|| ops::Generation { cursor: None });
	let day = shell.context.day.clone();
	let reset_open = shell.reset_open;
	let told = RwSignal::new(false);

	Effect::new(move |_| {
		let another = watch
			.items()
			.with(|days| days.last().is_some_and(|latest| latest.day != day));

		if another && !told.get_untracked() {
			told.set(true);
			reset_open.set(true);
		}
	});
}

/// The client entry point: the shell's loader script calls it once the Wasm
/// loads.
#[cfg(all(target_arch = "wasm32", feature = "hydrate"))]
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn hydrate() {
	console_error_panic_hook::set_once();
	// `configure` opens the live connection at once, so the browser's task
	// executor has to be running first.
	leptoskit::reactive::Executor::init_wasm_bindgen();
	leptoskit::rpc::client::configure(leptoskit::rpc::client::ClientConfig::new());

	let page: Page = web_sys::window()
		.and_then(|window| window.document())
		.and_then(|document| document.get_element_by_id(leptoskit::web::HYDRATION_SCRIPT_ID))
		.and_then(|script| script.text_content())
		.and_then(|json| {
			let payload = leptoskit::web::dom::parse_hydration_payload(&json);
			payload
				.get(&0)
				.and_then(|entry| serde_json::from_str(entry).ok())
		})
		.expect("the server dehydrated the page into the document");

	let owner = Owner::new_root(None);
	let build = owner.with(|| {
		leptoskit::query::QueryClient::new().provide();
		let shell = Shell::new(page.context().clone());
		watch_generation(&shell);
		screen_of(&shell, page, true)
	});
	leptoskit::web::hydrate_element_body(move || owner.with(&build)).forget();

	// From here a press is heard. Styles and tests read this to know the
	// page is more than the server's drawing.
	if let Some(root) = web_sys::window()
		.and_then(|window| window.document())
		.and_then(|document| document.document_element())
	{
		let _ = root.set_attribute("data-hydrated", "");
	}
}

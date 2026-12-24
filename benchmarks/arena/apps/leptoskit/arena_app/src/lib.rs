//! The arena's scenario app, shared by the browser and the native runners.
//!
//! On launch it reads the scenario the platform passed, runs it on its own
//! clock, and writes one `ARENA` report to the system log. With no scenario
//! it shows a home screen with one button per scenario.

pub mod components;
pub mod report;
pub mod routes;
pub mod services;

#[cfg(target_arch = "wasm32")]
mod host;
#[cfg(target_arch = "wasm32")]
mod scenarios;

#[cfg(target_arch = "wasm32")]
use leptoskit::prelude::Set;
pub use services::Arena;
use services::Scenario;

/// Renders the portable application tree for any host.
pub fn screen(arena: &Arena) -> leptoskit::prelude::Element {
	routes::screen(arena)
}

/// Starts a scenario from the home screen.
pub fn start(arena: &Arena, scenario: Scenario) {
	#[cfg(target_arch = "wasm32")]
	match host::Host::new() {
		Ok(host) => runtime::spawn(scenarios::run(host, arena.clone(), scenario)),
		Err(error) => {
			arena.update(|model| {
				model.phase.set(services::Phase::Failed);
				model.screen = services::Screen::Unsupported(error);
			});
		}
	}

	#[cfg(not(target_arch = "wasm32"))]
	let _ = (arena, scenario);
}

/// Renders the server-side document body and `<head>` metadata for SSR. The
/// arena builds the web app in CSR mode (`app.render = "csr"`), so a static
/// `dist/` serves it; the server stays buildable for `render = "ssr"`.
#[cfg(feature = "web")]
pub fn shell() -> leptoskit::web::HtmlNode {
	leptoskit::web::set_title("arena");

	if let Some(meta) = leptoskit::web::MetaContext::current() {
		meta.add_link(
			leptoskit::web::html::link()
				.attr("rel", "icon")
				.attr("href", "data:,"),
		);
		meta.add_head_node(leptoskit::web::html::style().raw_html(
			leptoskit::web::RawHtml::trusted(include_str!("../../assets/app.css")),
		));
	}

	let arena = Arena::default();
	leptoskit::web::render(screen(&arena))
}

#[cfg(all(target_arch = "wasm32", any(feature = "csr", feature = "hydrate")))]
fn web_view() -> impl Fn() -> leptoskit::prelude::Element + Send + Sync + 'static {
	use leptoskit::reactive::Get as _;
	use leptoskit::reactive::RwSignal;
	use leptoskit::reactive::Update as _;

	let changed = RwSignal::new(0_u32);
	let arena =
		Arena::default().on_change(move || changed.update(|value| *value = value.wrapping_add(1)));
	runtime::spawn(scenarios::launch(arena.clone()));

	move || {
		changed.get();
		screen(&arena)
	}
}

/// Hydrates server markup when the document's hydration script calls it.
#[cfg(all(target_arch = "wasm32", feature = "hydrate"))]
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn hydrate() {
	leptoskit::web::hydrate_element_body(web_view()).forget();
}

/// Mounts the CSR application when the browser loads its Wasm module.
#[cfg(all(target_arch = "wasm32", feature = "csr", not(feature = "hydrate")))]
#[wasm_bindgen::prelude::wasm_bindgen(start)]
pub fn start_web() {
	leptoskit::web::mount_element_to_body(web_view()).forget();
}

/// Spawns the scenario drivers on each destination's executor.
#[cfg(target_arch = "wasm32")]
mod runtime {
	/// The browser's microtask executor.
	#[cfg(feature = "web")]
	pub fn spawn(task: impl std::future::Future<Output = ()> + 'static) {
		wasm_bindgen_futures::spawn_local(task);
	}

	#[cfg(feature = "native")]
	pub use native::spawn;

	/// The runtime's executor. The host drives it through `leptoskit_poll`.
	#[cfg(feature = "native")]
	mod native {
		use std::future::Future;

		/// Queues a task and runs it until it waits on the host.
		pub fn spawn(task: impl Future<Output = ()> + 'static) {
			leptoskit::guest::spawn(task);
		}
	}
}

/// Mounts the application in the native Wasm runtime, then reads its scenario.
#[cfg(all(target_arch = "wasm32", feature = "native"))]
#[unsafe(no_mangle)]
pub extern "C" fn leptoskit_main() {
	let arena = Arena::default().on_change(leptoskit::guest::render);
	let view = arena.clone();
	leptoskit::guest::mount(move || screen(&view));
	runtime::spawn(scenarios::launch(arena));
}

/// Forwards platform-neutral events to the shared tree's handlers.
#[cfg(all(target_arch = "wasm32", feature = "native"))]
#[unsafe(no_mangle)]
pub extern "C" fn leptoskit_event(node: i64, kind: i32, ptr: i32, len: i32) -> i32 {
	leptoskit::guest::dispatch(node, kind, ptr, len)
}

/// Resumes the scenario after the host delivers plugin replies.
#[cfg(all(target_arch = "wasm32", feature = "native"))]
#[unsafe(no_mangle)]
pub extern "C" fn leptoskit_poll() {
	leptoskit::guest::poll();
}

/// Settles the values application state bound, after a turn.
#[cfg(all(target_arch = "wasm32", feature = "native"))]
#[unsafe(no_mangle)]
pub extern "C" fn leptoskit_flush() {
	leptoskit::guest::flush();
}

/// Allocates the native runtime's event payload buffer.
#[cfg(all(target_arch = "wasm32", feature = "native"))]
#[unsafe(no_mangle)]
pub extern "C" fn leptoskit_alloc(len: i32) -> i32 {
	leptoskit::guest::alloc(len)
}

/// Reports the native UI bridge ABI implemented by this app.
#[cfg(all(target_arch = "wasm32", feature = "native"))]
#[unsafe(no_mangle)]
pub extern "C" fn leptoskit_abi_version() -> i32 {
	leptoskit::guest::ABI_VERSION as i32
}

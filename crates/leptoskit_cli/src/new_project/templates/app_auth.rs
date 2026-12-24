//! One application shared by the browser, server, and native runners.

pub mod auth;
pub mod components;
pub mod notes;
pub mod routes;
pub mod services;

use leptoskit::prelude::Get as _;
use leptoskit::prelude::Set as _;
pub use notes::Notes;

/// Where native apps find the server; browsers use the page's own origin.
/// An Android emulator reaches the computer running `leptoskit dev` at
/// `http://10.0.2.2:3000`. Change this to your site's origin before you ship.
pub const SERVER: &str = "http://localhost:3000";

/// The signed-in screens' state. The notes screen is built once for each
/// account, under its own owner, so signing out drops its queries.
#[derive(Clone, Copy)]
pub struct Shell {
	notes: leptoskit::prelude::RwSignal<Option<Notes>>,
}

impl Shell {
	/// The signed-in person's notes, once their screen is built. `None` while
	/// the session is checked, signed out, or the moment the account changes.
	pub fn notes(&self) -> Option<Notes> {
		let identity = self.identity()?;
		self.notes.get().filter(|notes| notes.owns(&identity))
	}

	/// The account the session names, if someone is signed in.
	fn identity(&self) -> Option<String> {
		auth::screens()
			.sign_in
			.session()
			.map(|session| session.account_id.to_string())
	}
}

/// Renders the portable application tree for any host: the sign-in screen
/// until someone signs in, then their notes.
///
/// It reads the sign-in screens from context, so call it inside the
/// reactive owner where [`provide`] ran.
pub fn screen(shell: &Shell) -> leptoskit::prelude::Element {
	leptoskit::reactive::provide_context(*shell);
	auth::screens().gate(|| routes::Navigation::new(routes::Route::Home).render())
}

/// Starts the app's shared state in the current reactive owner: the query
/// cache the sign-in client keeps the session in, the sign-in screens, and
/// the signed-in notes screen.
pub fn provide() -> Shell {
	use leptoskit::reactive::GetValue as _;
	use leptoskit::reactive::SetValue as _;
	use leptoskit::reactive::UpdateValue as _;

	leptoskit::query::QueryClient::new().provide();
	auth::provide();
	let notes = leptoskit::prelude::RwSignal::new(None);
	let shell = Shell { notes };
	let owner =
		leptoskit::reactive::Owner::current().expect("provide runs inside a reactive owner");
	let signed_in =
		leptoskit::reactive::StoredValue::new(None::<(String, leptoskit::reactive::Owner)>);

	// Each account gets a fresh notes screen under its own owner. Signing out
	// drops it, and signing in as someone else builds theirs with the previous
	// account's cached list removed, so one person's notes never show under
	// another's name.
	leptoskit::reactive::Effect::new_isomorphic(move |_| {
		let identity = shell.identity();
		let active = signed_in
			.try_get_value()
			.flatten()
			.map(|(identity, _)| identity);

		if identity == active {
			return;
		}

		if let Some((_, child)) = signed_in.try_update_value(Option::take).flatten() {
			notes.set(None);
			child.cleanup();
		}

		if let Some(identity) = identity {
			let child = owner.child();
			let notes_state = child.with(|| Notes::new(identity.clone()));
			notes.set(Some(notes_state));
			signed_in.set_value(Some((identity, child)));
		}
	});

	shell
}

/// The browser and server adapter for the same application tree.
#[cfg(feature = "web")]
#[allow(non_snake_case)]
pub fn App() -> leptoskit::web::HtmlNode {
	let _shell = leptoskit::reactive::use_context::<Shell>().unwrap_or_else(|| {
		let shell = provide();
		leptoskit::reactive::provide_context(shell);
		shell
	});
	let navigation =
		leptoskit::reactive::use_context::<routes::Navigation>().unwrap_or_else(|| {
			let navigation = {
				#[cfg(target_arch = "wasm32")]
				{
					routes::Navigation::from_browser()
						.unwrap_or_else(|_| routes::Navigation::new(routes::Route::Home))
				}
				#[cfg(not(target_arch = "wasm32"))]
				{
					#[cfg(feature = "ssr")]
					{
						leptoskit_router::ssr::navigation_from_request::<routes::Route>()
							.unwrap_or_else(|_| routes::Navigation::new(routes::Route::Home))
					}
					#[cfg(not(feature = "ssr"))]
					{
						routes::Navigation::new(routes::Route::Home)
					}
				}
			};
			#[cfg(feature = "devtools")]
			leptoskit::devtools::track_router(&navigation);
			leptoskit::reactive::provide_context(navigation.clone());
			navigation
		});

	leptoskit_router::set_title("Sign in · __NAME__");
	leptoskit::web::render(auth::screens().gate(|| {
		leptoskit_router::set_title(title(&navigation.current()));
		navigation.render()
	}))
}

/// What the browser calls the page: on its tab, in its history, and to a
/// screen reader when someone comes to the screen.
#[cfg(feature = "web")]
fn title(route: &routes::Route) -> &'static str {
	match route {
		routes::Route::Account => "Account · __NAME__",
		routes::Route::SignIn => "Sign in · __NAME__",
		routes::Route::Kit => "Kit · __NAME__",
		routes::Route::Platforms => "Platforms · __NAME__",
		routes::Route::NotFound(_) => "Not found · __NAME__",
		_ => "__NAME__",
	}
}

/// Document `<head>` metadata and application body sent by the SSR server.
#[cfg(feature = "web")]
pub fn shell() -> leptoskit::web::HtmlNode {
	if let Some(meta) = leptoskit::web::MetaContext::current() {
		meta.set_title("__NAME__");
		meta.add_link(
			leptoskit::web::html::link()
				.attr("rel", "icon")
				.attr("href", "data:,"),
		);
		meta.add_head_node(leptoskit::web::html::style().raw_html(
			leptoskit::web::RawHtml::trusted(include_str!("../../assets/app.css")),
		));
	}

	App()
}

/// Hydrates server markup when the document's hydration script calls it.
#[cfg(all(target_arch = "wasm32", feature = "hydrate"))]
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn hydrate() {
	#[cfg(feature = "devtools")]
	leptoskit::devtools::install(env!("CARGO_PKG_NAME"));
	// The browser's sign-in client talks to the page's own origin, and
	// configures the RPC client and live socket too.
	let root = std::sync::OnceLock::new();
	leptoskit::web::hydrate_html_body(move || {
		let owner = root.get_or_init(|| {
			let owner = leptoskit::reactive::Owner::new_root(
				leptoskit::reactive::Owner::current_shared_context(),
			);
			owner.with(|| {
				leptoskit::auth::client::configure(leptoskit::auth::client::ClientConfig::new());
			});
			owner
		});
		owner.with(App)
	})
	.forget();
}

/// Mounts the CSR application when the browser loads its Wasm module.
#[cfg(all(target_arch = "wasm32", feature = "web", not(feature = "hydrate")))]
#[wasm_bindgen::prelude::wasm_bindgen(start)]
pub fn start() {
	#[cfg(feature = "devtools")]
	leptoskit::devtools::install(env!("CARGO_PKG_NAME"));
	let root = std::sync::OnceLock::new();
	leptoskit::web::mount_html_to_body(move || {
		let owner = root.get_or_init(|| {
			let owner = leptoskit::reactive::Owner::new_root(None);
			owner.with(|| {
				leptoskit::auth::client::configure(leptoskit::auth::client::ClientConfig::new());
			});
			owner
		});
		owner.with(App)
	})
	.forget();
}

/// The native guest's executor for requests the query client starts itself.
#[cfg(all(target_arch = "wasm32", feature = "native"))]
mod tasks;

/// Mounts the same application in the native Wasm runtime.
#[cfg(all(target_arch = "wasm32", feature = "native"))]
#[unsafe(no_mangle)]
pub extern "C" fn leptoskit_main() {
	tasks::start();
	// A native app has to be told where its server is.
	leptoskit::auth::client::configure(leptoskit::auth::client::ClientConfig::new().origin(SERVER));
	let owner = leptoskit::reactive::Owner::new();
	let shell = owner.with(provide);
	let navigation = routes::Navigation::new(routes::Route::Home);
	navigation.bind_system_back();
	#[cfg(feature = "devtools")]
	leptoskit::devtools::track_router(&navigation);
	leptoskit::guest::mount(move || {
		owner.with(|| {
			leptoskit::reactive::provide_context(shell);
			auth::screens().gate(|| navigation.render())
		})
	});
	tasks::poll();
}

/// Android system Back and similar host signals: 1 when the router popped a
/// route, 0 when the host should leave the app.
#[cfg(all(target_arch = "wasm32", feature = "native"))]
#[unsafe(no_mangle)]
pub extern "C" fn leptoskit_system_back() -> i32 {
	match leptoskit_router::dispatch_system_back() {
		leptoskit_router::SystemBack::Consumed => 1,
		leptoskit_router::SystemBack::Propagate => 0,
	}
}

/// Forwards platform-neutral events to the shared tree's handlers, then runs
/// the tasks they started.
#[cfg(all(target_arch = "wasm32", feature = "native"))]
#[unsafe(no_mangle)]
pub extern "C" fn leptoskit_event(node: i64, kind: i32, ptr: i32, len: i32) -> i32 {
	let handled = leptoskit::guest::dispatch(node, kind, ptr, len);
	tasks::poll();
	handled
}

/// Settles the values application state bound, after a turn.
#[cfg(all(target_arch = "wasm32", feature = "native"))]
#[unsafe(no_mangle)]
pub extern "C" fn leptoskit_flush() {
	leptoskit::guest::flush();
}

/// Runs the tasks a plugin reply woke, such as a sign-in request's answer.
#[cfg(all(target_arch = "wasm32", feature = "native"))]
#[unsafe(no_mangle)]
pub extern "C" fn leptoskit_poll() {
	tasks::poll();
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

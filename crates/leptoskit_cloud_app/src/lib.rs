//! <!-- {=cloudAppSummary|trim|linePrefix:"//! ":true} -->
//!
//! Production binary (`leptoskit-cloud-control`) and hydrated web console for `LeptosKit`
//! Cloud. Wraps `leptoskit_cloud`'s server routes, OAuth/OIDC device login, readiness
//! probes, database migrations, operator bootstrapping, and S3/Stripe/SMTP environment
//! validation.
//!
//! <!-- {/cloudAppSummary} -->
//!
//! `LeptosKit` Cloud, as a program: `leptoskit-cloud-control`, and the console
//! it serves.
//!
//! The control plane itself, its operations, sign-in, and routes, is
//! [`leptoskit_cloud`]'s `server` feature. This crate reads the operator's
//! environment, refuses a configuration that is incomplete or unsafe, and
//! runs the commands: `serve`, `migrate`, and `operator`. The readme lists
//! every variable it reads.
//!
//! The console is leptoskit components in file routes (`src/routes/`),
//! rendered on the server with the `ssr` feature and hydrated in the browser
//! from the `hydrate` feature's Wasm. `docs/agents/cloud-design.md` is its
//! design; `docs/agents/cloud.md` says how to build and run it.

#[cfg(feature = "web")]
pub mod app;
pub mod commands;
pub mod components;
pub mod console;
pub mod data;
pub mod focus;
pub mod picture_file;
pub mod routes;

pub mod screens;
#[cfg(feature = "server")]
pub mod server;
pub mod shell;
pub mod style;

/// The guide's chapter on the cloud, which the top bar's Docs opens.
pub const DOCS_URL: &str = "https://leptoskit.dev/docs/guide/41-leptoskit-cloud.html";

/// The guide's day-to-day commands, which a list of commands links to.
pub const CLI_DOCS_URL: &str =
	"https://leptoskit.dev/docs/guide/41-leptoskit-cloud.html#day-to-day-commands";

/// How to install `lk`, the leptoskit command line the console's commands
/// use.
pub const INSTALL_URL: &str = "https://leptoskit.dev/docs/guide/01-installation.html";

/// Hydrates the server's page when the document's loader calls it.
#[cfg(all(target_arch = "wasm32", feature = "hydrate"))]
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn hydrate() {
	console_error_panic_hook::set_once();
	// The queries start fetching while the page hydrates, so the executor
	// has to be running first.
	leptoskit::reactive::Executor::init_wasm_bindgen();
	// The page's own origin serves sign-in, the operations, and the live
	// socket.
	leptoskit::auth::client::configure(leptoskit::auth::client::ClientConfig::new());

	let state = std::sync::Arc::new(std::sync::OnceLock::new());
	let init_state = std::sync::Arc::clone(&state);
	leptoskit::web::hydrate_element_body(move || {
		let (owner, navigation, _) = init_state.get_or_init(|| {
			let shared = leptoskit::reactive::Owner::current_shared_context();
			let owner = leptoskit::reactive::Owner::new_root(shared);
			let (navigation, console) =
				leptoskit::reactive::untrack(|| owner.with(app::init_console));
			(owner, navigation, console)
		});
		owner.with(|| navigation.render())
	})
	.forget();

	if let Some((owner, _, console)) = state.get() {
		owner.with(|| app::start_live(console));
	}

	focus::prepare_announcer();
}

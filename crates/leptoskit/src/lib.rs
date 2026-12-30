//! <!-- {=kitSummary|trim|linePrefix:"//! ":true} -->
//!
//! Start here. A web build enables `web` (or `csr`, `hydrate`, `ssr`, `islands`) and
//! renders through `leptoskit_web`; a native build enables a platform backend and commits
//! the same component tree as real OS widgets. Optional features add routing, queries,
//! forms, localization, database, auth, MCP, notifications, extensions, and `DevTools` only
//! when the app asks for them, keeping the facade lean.
//!
//! <!-- {/kitSummary} -->
//!
//! Each layer is its own crate, re-exported here so apps depend on
//! `leptoskit` alone:
//!
//! - [`config`] — the `leptoskit.toml` project configuration;
//! - [`secrets`] — values supplied by Monosecret or a trusted host, including
//!   native Wasm guests, without linking secret providers or a resolver;
//! - [`plugin`] — the plugin system;
//! - [`reactive`] — the fine-grained reactive graph, field stores, scoped
//!   executor, and causal flight recorder;
//! - `web` — the direct browser DOM renderer, Async SSR, single-pass
//!   hydrator, islands, and HTML builder (behind `web`, `csr`, `hydrate`,
//!   `islands`, or `ssr`);
//! - `hooks` — cross-platform reactive primitives, behind the `use` feature;
//! - [`yoga`] — the from-scratch flexbox and CSS grid layout engine;
//! - [`native`] — the React Native-style native renderer;
//! - `appkit` — the AppKit backend that renders native trees as macOS views
//!   (the `appkit` feature, on macOS only);
//! - `tui` — the terminal backend, which renders the same trees in an
//!   interactive terminal's cell grid (the `tui` feature, everywhere);
//! - [`wasm`] — the on-device wasm runtime host behind code push;
//! - [`codepush`] — over-the-air releases, manifests, and binary deltas;
//! - `server` — the Axum server toolkit, with `axum`, `tokio`, `tower`,
//!   `tower_http`, and `leptoskit_web::axum` re-exported so a deployment
//!   depends on `leptoskit` alone (the `server` feature);
//! - `wire` — the schema-aware, adaptive columnar binary wire format (`LKW v1`)
//!   (the `wire` feature, also enabled by `rpc`);
//! - `query` — cached, deduplicated async state in the style of React Query:
//!   queries, infinite queries, and mutations (the `query` feature).
//! - `aria` — headless accessible components: disclosure, toggle buttons, tabs,
//!   labeled fields, and dialogs (the `aria` feature).
//! - `form` — headless form state with sync validation and aria field wiring
//!   (the `form` feature, which implies `aria`).
//! - `virtual_list` — headless list virtualization, ported from `TanStack
//!   Virtual` (the `virtual` feature).
//! - `table` — headless tables in the style of `TanStack Table`: typed columns,
//!   sorting, filtering, and pagination (the `table` feature).
//! - `agent_ui` — interfaces an AI agent writes as text while the app runs:
//!   Markdown with components, formulas, charts, and actions (the `agent-ui`
//!   feature).
//! - `rive` — bounded assets and native/browser Rive playback (the `rive`
//!   feature; rendering also needs `web`).
//! - `scene3d` — GPU 3D scenes of glTF models that the host owns and animates,
//!   shown by a `Scene3d` view (the `3d` feature).
//! - `l10n` — typed translations in the style of Flutter's `gen_l10n`: the
//!   runtime behind the module `leptoskit l10n` writes from ARB files (the
//!   `l10n` feature).
//! - `platform` — opt-in mobile and desktop OS integrations (`live-activities`,
//!   `home-widgets`, `app-shortcuts`, `android-intent`, `menu`, `window-state`,
//!   `updater`, or the `mobile-surfaces` / `desktop-extras` bundles).
//!
//! Screens are written with uppercase builder components and [`component`] /
//! [`Props`] / [`slot`], which the compiler checks directly and renders on the
//! web and on every native backend:
//!
//! ```
//! use leptoskit::prelude::*;
//!
//! #[derive(Props)]
//! pub struct CounterProps<F> {
//! 	pub count: usize,
//! 	pub on_increment: F,
//! }
//!
//! #[component]
//! pub fn Counter<F: Fn() + Send + Sync + 'static>(props: CounterProps<F>) -> Element {
//! 	View()
//! 		.class("gap-4 p-6")
//! 		.child(Text(format!("Count: {}", props.count)).class("text-3xl font-bold"))
//! 		.child(
//! 			Button("Increment")
//! 				.class("rounded-lg px-4 py-2")
//! 				.on_press(props.on_increment),
//! 		)
//! }
//!
//! let screen = Counter::builder()
//! 	.count(3)
//! 	.on_increment(|| println!("increment"))
//! 	.build();
//! let direct = Counter(CounterProps {
//! 	count: 3,
//! 	on_increment: || println!("increment"),
//! });
//! assert_eq!(screen.children[0].props, direct.children[0].props);
//! assert_eq!(screen.children[1].props, direct.children[1].props);
//! ```
//!
//! ```no_run
//! use leptoskit::native::Element;
//! use leptoskit::native::HeadlessBackend;
//! use leptoskit::native::NativeSurface;
//!
//! let mut surface = NativeSurface::new(HeadlessBackend::new());
//! surface.set_viewport(390.0, 844.0);
//! surface.set_root(&Element::view().child(Element::text("hello from leptoskit")));
//! ```
#![doc(
	html_logo_url = "https://raw.githubusercontent.com/leptoskit/leptoskit/main/docs/src/assets/icon.svg"
)]
#![doc(
	html_favicon_url = "https://raw.githubusercontent.com/leptoskit/leptoskit/main/docs/src/assets/mark.svg"
)]

pub use leptoskit_macros::Props;
pub use leptoskit_macros::component;
pub use leptoskit_macros::island;
pub use leptoskit_macros::lazy;
pub use leptoskit_macros::platform_module;
pub use leptoskit_macros::slot;
pub use leptoskit_native::view::Children;
pub use leptoskit_native::view::Fragment;
pub use leptoskit_native::view::IntoChildren;
pub use leptoskit_native::view::IntoView;

/// Fine-grained reactive graph, field stores (`#[derive(Store, Patch)]`),
/// scoped async executor, causal observability, and flight recorder.
pub mod reactive {
	pub use leptoskit_macros::Patch;
	pub use leptoskit_macros::Store;
	pub use leptoskit_reactive::*;
}

/// Unified fallible Wasm code splitting (`#[leptoskit::lazy]` and
/// [`SplitLoaderError`]).
pub mod split {
	pub use leptoskit_macros::lazy;
	pub use wasm_split_helpers::SplitLoaderError;
}

/// Support for code that `#[component]`, `#[derive(Props)]`, `#[slot]`,
/// `#[derive(Store, Patch)]`, and `#[lazy]` generate. Not public API.
#[doc(hidden)]
pub mod __private {
	pub use leptoskit_native::Element;
	pub use leptoskit_native::view::__private::*;
	pub use leptoskit_reactive as reactive;
	pub use wasm_split_helpers as wasm_split;
}

#[cfg(not(target_arch = "wasm32"))]
pub mod config {
	//! Project configuration.
	pub use leptoskit_config::*;
}

pub mod secrets {
	//! Access values resolved by Monosecret or supplied by a trusted host.
	//!
	//! Native servers read named environment values with `Client::from_env`.
	//! Browser and native Wasm hosts supply only values the client is
	//! authorized to hold through [`Client::from_values`]. Database
	//! credentials and server encryption keys stay on the server. Provider
	//! resolution runs outside the application; this client adds only
	//! secrecy and zeroize as dependencies.
	//!
	//! ```
	//! use leptoskit::secrets::Client;
	//! use leptoskit::secrets::ExposeSecret;
	//!
	//! let secrets = Client::from_values([("SESSION_TOKEN".into(), "example-token".into())]);
	//! assert_eq!(
	//! 	secrets.get("SESSION_TOKEN")?.expose_secret(),
	//! 	"example-token"
	//! );
	//! # Ok::<(), leptoskit::secrets::MissingSecret>(())
	//! ```
	pub use monosecret::client::*;
}

/// Route metrics, request correlation, and agent-readable evidence, kept
/// inside the app's own process.
#[cfg(feature = "apm")]
pub mod apm {
	pub use leptoskit_apm::*;
}

/// Responsive, cross-client HTML email components and plain-text rendering.
#[cfg(feature = "email")]
pub mod email {
	pub use leptoskit_email::*;
}

/// Durable notifications: the send format an app's server uses, the inbox
/// operations its screens call, and the shared validation both sides run.
/// The service itself is behind `leptoskit_notifications`'s `service`
/// feature.
#[cfg(feature = "notifications")]
pub mod notifications {
	pub use leptoskit_notifications::*;
}

#[cfg(not(target_arch = "wasm32"))]
pub mod plugin {
	//! The plugin system.
	pub use leptoskit_plugin::*;
}

pub mod yoga {
	//! The layout engine.
	pub use leptoskit_yoga::*;
}

pub mod native {
	//! The native renderer.
	pub use leptoskit_native::*;
}

pub mod appearance {
	//! Light, dark, or the device's appearance: what `dark:` utilities follow.
	//!
	//! Call [`set`] when the person picks "Light", "Dark", or "Match
	//! device", and read the choice with [`get`].
	pub use leptoskit_native::appearance::*;
}

pub mod splash {
	//! Hold and dismiss the launch overlay after the OS splash ends.
	pub use leptoskit_native::splash::*;
}

pub mod components {
	//! Built-in components shared by native and web screens.
	pub use leptoskit_native::components::*;
}

pub mod remember {
	//! State that survives a rebuild of the screen: [`remember`] and
	//! [`remember_keyed`] hand each build the signals the last one left, and
	//! release the ones a whole build no longer asks for.
	pub use leptoskit_native::remember::*;
}

pub mod shortcut {
	//! Keyboard shortcuts for the whole app, such as ⌘K to search, that work
	//! wherever focus is: [`use_shortcut`] and [`Shortcut`].
	pub use leptoskit_native::shortcut::*;
}

pub mod target {
	//! Target platform detection, conditional branching, and capability
	//! queries: [`TargetPlatform`], [`PlatformSwitch`],
	//! [`PlatformCapabilities`], and [`on_ios`] / [`on_android`] /
	//! [`on_desktop`] / [`on_extension`].
	pub use leptoskit_native::target::*;
}

pub mod store {
	//! Leptos stores: a state struct whose fields notify separately.
	//!
	//! A whole state struct in one `RwSignal` notifies every screen that read
	//! any of it when any field changes. Deriving
	//! [`Store`](leptoskit::store::Store) on the struct adds a getter for each
	//! field, and holding it in an [`ArcStore`] gives each field its own
	//! signal: `store.title().get()` subscribes the caller to `title` only,
	//! and `store.title().set(…)` notifies `title`'s readers — and the
	//! readers of the whole store — but not a sibling field's. The struct
	//! stays a plain Rust value, and `ArcStore` lives as long as a clone of
	//! it, like `ArcRwSignal`.
	//!
	//! ```
	//! use leptoskit::prelude::*;
	//! use leptoskit::store::ArcStore;
	//!
	//! #[derive(Default, leptoskit::store::Store)]
	//! struct Library {
	//! 	title: String,
	//! 	open: bool,
	//! }
	//!
	//! let library = ArcStore::new(Library::default());
	//! let title = library.clone().title();
	//! let open = library.clone().open();
	//!
	//! assert_eq!(title.get(), "");
	//! open.set(true);
	//! assert!(open.get());
	//! ```
	//!
	//! The generated getters take the store by value, so an `ArcStore` is
	//! cloned for each field — a reference bump — or kept as the field handle
	//! `title` and `open` are above.
	//!
	//! Deriving [`Patch`](leptoskit::store::Patch) as well adds `.patch(next)`:
	//! apply a whole new value and notify only the fields that changed, which
	//! suits a reducer, or fresh data from the server. Every field type must
	//! implement `PatchField`; when field types come from a crate that should
	//! stay reactive-free, write the fields directly instead. State named at
	//! run time stays one signal per value, and values that must never notify
	//! stay in a `StoredValue`.
	pub use leptoskit_native::store::*;
}

#[cfg(all(feature = "guest", target_arch = "wasm32"))]
pub mod guest {
	//! Shared application rendering inside a native Wasm host.
	pub use leptoskit_bridge::Error;
	pub use leptoskit_bridge::frame::Frame;
	pub use leptoskit_bridge::guest::next_frame;
	pub use leptoskit_bridge::guest::rollout;
	pub use leptoskit_bridge::guest::sleep;
	pub use leptoskit_bridge::guest::timer_available;
	pub use leptoskit_native::guest::*;
}

#[cfg(all(
	any(feature = "guest", feature = "web"),
	target_arch = "wasm32",
	target_os = "unknown"
))]
pub mod lifecycle {
	//! Whether the person can see and use the app: one API for a native app's
	//! guest, which asks its host, and the browser, which reads
	//! `document.visibilityState`.
	pub use leptoskit_bridge::Error;
	#[cfg(feature = "guest")]
	pub use leptoskit_bridge::guest::app_state;
	#[cfg(feature = "guest")]
	pub use leptoskit_bridge::guest::app_state_change;
	pub use leptoskit_bridge::lifecycle::AppState;
	#[cfg(not(feature = "guest"))]
	pub use leptoskit_bridge::web::app_state;
	#[cfg(not(feature = "guest"))]
	pub use leptoskit_bridge::web::app_state_change;
}

#[cfg(feature = "devtools")]
pub mod devtools {
	//! The `DevTools` agents. `leptoskit dev` compiles them into development
	//! builds of apps that declare `devtools = ["leptoskit/devtools"]`;
	//! `leptoskit build` never does.
	//!
	//! The hooks hand the `DevTools` what only the app knows: `track_router`
	//! for the route, `expose` for named state, and, with the `form` and
	//! `query` features, `track_form` and `track_queries`.
	pub use leptoskit_devtools::*;
}

#[cfg(any(
	feature = "web",
	feature = "csr",
	feature = "hydrate",
	feature = "islands",
	feature = "ssr"
))]
pub mod web {
	//! Owned zero-Tachys DOM renderer, Async SSR, single-pass hydrator,
	//! partial-hydration islands, HTML builder, and browser helpers.
	pub use leptoskit_web::*;
}

#[cfg(all(feature = "android", target_os = "android"))]
pub mod android {
	//! The Android Views backend, which renders native trees as Android
	//! widgets.
	pub use leptoskit_android::*;
}

#[cfg(all(feature = "appkit", target_os = "macos"))]
pub mod appkit {
	//! The AppKit backend, which renders native trees as macOS views.
	pub use leptoskit_appkit::*;
}

#[cfg(all(feature = "gtk", all(target_os = "linux", not(target_env = "ohos"))))]
pub mod gtk {
	//! The GTK4 backend, which renders native trees as Linux widgets.
	pub use leptoskit_gtk::*;
}

#[cfg(all(feature = "windows", target_os = "windows"))]
pub mod windows {
	//! The Win32 backend, which renders native trees as Windows controls.
	pub use leptoskit_windows::*;
}

#[cfg(all(feature = "uikit", target_os = "ios"))]
pub mod uikit {
	//! The UIKit backend, which renders native trees as iOS views.
	pub use leptoskit_uikit::*;
}

#[cfg(feature = "tui")]
pub mod tui {
	//! The terminal backend, which renders native trees in the cell grid of
	//! an interactive terminal. Unlike the widget backends it runs on every
	//! platform, because every platform has a terminal.
	pub use leptoskit_tui::*;
}

#[cfg(feature = "watch")]
pub mod watch {
	//! Watch UI surfaces for Wear OS and watchOS: pages, tiles, glances, and
	//! complications. Experimental — not a phone screen scaled down.
	pub use leptoskit_watch::*;
}

#[cfg(feature = "wearos")]
pub mod wearos {
	//! Experimental Wear OS host stubs for [`crate::watch`] surfaces.
	pub use leptoskit_wearos::*;
}

#[cfg(feature = "watchos")]
pub mod watchos {
	//! Experimental watchOS host stubs for [`crate::watch`] surfaces.
	pub use leptoskit_watchos::*;
}

#[cfg(any(feature = "wasm", feature = "compiled-only"))]
pub mod wasm {
	//! The on-device wasm runtime host.
	pub use leptoskit_wasm::*;
}

#[cfg(feature = "codepush")]
pub mod codepush {
	//! Code push releases and updates.
	pub use leptoskit_codepush::*;
}

#[cfg(feature = "server")]
pub mod server {
	//! The Axum server toolkit, and the crates every deployment is built
	//! from.
	//!
	//! A server binary that depends on `leptoskit` with the `server` feature
	//! needs no `axum`, `tokio`, `tower`, or `tower-http` of its own: they are
	//! all here, at the versions leptoskit was built against, alongside
	//! `leptoskit_web`'s direct Axum SSR helpers (`LeptoskitRoutes`,
	//! `render_app_async`, `ResponseOptions`, `redirect`), and `tokio` carries
	//! the features `#[tokio::main]` needs.
	//!
	//! ```no_run
	//! use leptoskit::server::axum::Router;
	//! use leptoskit::server::axum::routing::get;
	//! use leptoskit::server::tokio;
	//!
	//! #[tokio::main]
	//! async fn main() -> Result<(), leptoskit::server::ServeError> {
	//! 	let app = Router::new()
	//! 		.route("/_leptoskit/health", get(|| async { "ok" }))
	//! 		.fallback_service(leptoskit::server::static_files("dist".as_ref()));
	//! 	leptoskit::server::serve_router("127.0.0.1:3000".parse().expect("address"), app).await
	//! }
	//! ```
	pub use leptoskit_axum::*;
	pub use leptoskit_web::axum::*;
}

#[cfg(feature = "server")]
pub mod service {
	//! The runtime of a service: a separate process the app declares in
	//! `[services]` and runs beside its server, with its own data and
	//! operations.
	//!
	//! ```ignore
	//! use leptoskit::server::axum::Router;
	//! use leptoskit::service::ServiceEnv;
	//!
	//! // In src/main.rs of the package whose library is `analytics_service`.
	//! leptoskit::service::main!(analytics_service, run);
	//!
	//! async fn run(env: ServiceEnv) -> Result<Router, String> {
	//! 	Ok(Router::new().nest(&env.public_prefix(), Router::new()))
	//! }
	//! ```
	pub use leptoskit_axum::service::*;
}

#[cfg(feature = "rpc")]
pub mod rpc {
	//! The app's operations: server functions, queries and mutations, and the
	//! client every platform calls them with.
	pub use leptoskit_rpc::*;
}

/// Schema-aware, adaptive columnar binary wire format (`LKW v1`).
#[cfg(feature = "wire")]
pub use leptoskit_wire as wire;

#[cfg(feature = "use")]
pub mod hooks {
	//! Cross-platform reactive utilities, enabled by the `use` feature.
	pub use leptoskit_use::*;
}

#[cfg(feature = "query")]
pub mod query {
	//! Async state management: queries, infinite queries, and mutations.
	pub use leptoskit_query::*;
}

#[cfg(feature = "aria")]
pub mod aria {
	//! Headless accessible components: disclosure, toggle buttons, tabs,
	//! labeled fields, and dialogs wired for every platform.
	pub use leptoskit_aria::*;
}

#[cfg(feature = "form")]
pub mod form {
	//! Headless form state: declared fields, sync validation that runs when
	//! the user leaves a field or submits, and inputs wired through the aria
	//! fields.
	pub use leptoskit_form::*;
}

#[cfg(feature = "virtual")]
pub mod virtual_list {
	//! Headless list virtualization: windowing math and a scroll container
	//! that renders only what intersects the viewport.
	pub use leptoskit_virtual::*;
}

#[cfg(feature = "table")]
pub mod table {
	//! Headless tables: typed columns, sorting, filtering, pagination, and a
	//! rendered grid of ARIA roles.
	pub use leptoskit_table::*;
}

#[cfg(feature = "agent-ui")]
pub mod agent_ui {
	//! Interfaces an AI agent writes as text while the app runs: Markdown with
	//! components, variables, formulas, charts, and actions.
	pub use leptoskit_agent_ui::*;
}

#[cfg(feature = "3d")]
pub mod scene3d {
	//! GPU 3D scenes: glTF models, animation, lights, and a camera, owned and
	//! drawn by the host. Build one with [`client::Scene`] and show it with a
	//! `Scene3d` view.
	pub use leptoskit_3d::*;
}

#[cfg(feature = "canvas")]
pub mod canvas {
	//! GPU 2D vector canvas: shapes, Bezier paths, gradients, shadows, clips,
	//! layers, and the compact `LK2D` retained display-list protocol. Show a
	//! host-owned canvas with a `Canvas(CanvasId)` element.
	pub use leptoskit_canvas::*;
}

#[cfg(feature = "game")]
pub mod game {
	//! A game host: Rust gameplay, leptoskit menus, and a wgpu picture of the
	//! world.
	pub use leptoskit_game::*;
}

#[cfg(feature = "rive")]
pub mod rive {
	//! Bounded Rive assets and owned native/browser playback.
	pub use leptoskit_rive::*;
}

#[cfg(feature = "db")]
pub mod db {
	//! Database tables declared as Rust structs: typed IDs, client-safe public
	//! types, queries, and migrations.
	pub use leptoskit_db::*;
}

#[cfg(feature = "extension")]
pub mod extension {
	//! Browser extensions: the surfaces' runtime, `entry!`, and typed
	//! extension APIs for Chromium, Firefox, and Safari.
	pub use leptoskit_extension::*;
}

#[cfg(feature = "service-worker")]
pub mod service_worker {
	//! Page-side service workers for Progressive Web Apps: registration,
	//! messages, Cache Storage, caching strategies, and Web Push.
	pub use leptoskit_service_worker::*;
}

#[cfg(feature = "auth")]
pub mod auth {
	//! Sign-in: the `auth` schema pack, sessions, email codes, and the
	//! signed-in person that access policies read.
	pub use leptoskit_auth::*;
}

#[cfg(feature = "auth-ui")]
pub mod auth_ui {
	//! Drop-in sign-in and account screens, and the `Appearance` they draw
	//! with: colour roles, more Tailwind classes for any part, or none of
	//! the default look.
	pub use leptoskit_auth_ui::*;
}

#[cfg(feature = "idp")]
pub mod idp {
	//! Sign in with your app: an OAuth 2.1 and OpenID Connect provider, with
	//! the `idp` schema pack, consent, tokens, and typed scopes on `#[api]`.
	pub use leptoskit_idp::*;
}

#[cfg(feature = "mcp")]
pub mod mcp {
	//! Model Context Protocol server, macros, access levels, guides, and
	//! scoped Personal Access Tokens for connecting external AI agents.
	pub use leptoskit_mcp::*;
}

#[cfg(feature = "mcp-ui")]
pub mod mcp_ui {
	//! Drop-in UI screens for connecting external AI assistants (`ConnectAi`),
	//! managing OAuth + PAT access (`ConnectedAiApps`), and minting scoped
	//! Personal Access Tokens (`PersonalAccessTokens`).
	pub use leptoskit_mcp_ui::*;
}

#[cfg(feature = "l10n")]
pub mod l10n {
	//! Typed translations: locales, negotiation, plural rules, and the
	//! reactive handle behind the generated messages module.
	pub use leptoskit_l10n::*;
}

#[cfg(any(
	feature = "live-activities",
	feature = "home-widgets",
	feature = "app-shortcuts",
	feature = "android-intent",
	feature = "menu",
	feature = "window-state",
	feature = "updater",
))]
pub mod platform {
	//! Opt-in platform-specific mobile and desktop OS integrations.
	//!
	//! Enable individual Cargo features (`live-activities`, `home-widgets`,
	//! `app-shortcuts`, `android-intent`, `menu`, `window-state`, `updater`)
	//! or the convenience bundles (`mobile-surfaces`, `desktop-extras`) to
	//! import these APIs from `leptoskit::platform::*`. Enabling
	//! `leptoskit/guest` forwards the `guest` bridge client feature to each
	//! enabled runtime plugin.
	//!
	//! Native hosts intentionally discover runtime plugins from direct Cargo
	//! dependencies for entitlement auditing, so also add each runtime plugin
	//! crate to the host package and list its runtime name under
	//! `native.plugins` in `leptoskit.toml`.
	//!
	//! ```
	//! # #[cfg(feature = "live-activities")]
	//! # {
	//! use leptoskit::platform::live_activities::ContentState;
	//! use leptoskit::platform::live_activities::island::DynamicIslandLayout;
	//!
	//! let island = DynamicIslandLayout::new().compact("ETA", "4m");
	//! let state = ContentState::new([("status", "En route")])
	//! 	.unwrap()
	//! 	.with_dynamic_island(&island)
	//! 	.unwrap();
	//! assert_eq!(state.dynamic_island().unwrap().compact_trailing, "4m");
	//! # }
	//! ```
	/// Android explicit/implicit intents, choosers, broadcasts, and `intent:`
	/// URIs (`android-intent` feature).
	#[cfg(feature = "android-intent")]
	pub mod android_intent {
		pub use leptoskit_plugin_android_intent::*;
	}

	/// Launcher shortcuts, `CoreSpotlight`, `NSUserActivity` Handoff, incoming
	/// share intake, and mobile integration descriptors (`app-shortcuts`
	/// feature).
	#[cfg(feature = "app-shortcuts")]
	pub mod app_shortcuts {
		pub use leptoskit_plugin_app_shortcuts::*;
	}

	/// Home-screen, Lock Screen, and `StandBy` widgets, iOS 18+ Control Center
	/// controls, and Android Quick Settings tiles (`home-widgets` feature).
	#[cfg(feature = "home-widgets")]
	pub mod home_widgets {
		pub use leptoskit_plugin_home_widgets::*;
	}

	/// iOS `ActivityKit` Live Activities, Dynamic Island, push-to-start, and
	/// Android 16+ Live Updates (`live-activities` feature).
	#[cfg(feature = "live-activities")]
	pub mod live_activities {
		pub use leptoskit_plugin_live_activities::*;
	}

	/// Native desktop and iOS/iPadOS menu bars, context menus, and keyboard
	/// commands (`menu` feature).
	#[cfg(feature = "menu")]
	pub mod menu {
		pub use leptoskit_plugin_menu::*;
	}

	/// Native desktop executable auto-updater hooks and feeds (`updater`
	/// feature).
	#[cfg(feature = "updater")]
	pub mod updater {
		pub use leptoskit_plugin_updater::*;
	}

	/// Desktop window geometry, always-on-top/overlay levels, chrome, and
	/// background-only lifecycle (`window-state` feature).
	#[cfg(feature = "window-state")]
	pub mod window_state {
		pub use leptoskit_plugin_window_state::*;
	}
}

/// The everything-import for apps: component macros, uppercase components,
/// layout styles, elements, and configuration types in one glob.
pub mod prelude {
	#[cfg(not(target_arch = "wasm32"))]
	pub use leptoskit_config::LeptoskitConfig;
	#[cfg(not(target_arch = "wasm32"))]
	pub use leptoskit_config::Platform;
	pub use leptoskit_macros::Props;
	pub use leptoskit_macros::component;
	pub use leptoskit_macros::island;
	pub use leptoskit_macros::lazy;
	pub use leptoskit_macros::platform_module;
	pub use leptoskit_macros::slot;
	pub use leptoskit_native::BoxShadow;
	pub use leptoskit_native::ButtonType;
	pub use leptoskit_native::Color;
	pub use leptoskit_native::CornerRadii;
	#[cfg(any(not(target_arch = "wasm32"), feature = "surface"))]
	pub use leptoskit_native::DirectHost;
	pub use leptoskit_native::Element;
	pub use leptoskit_native::ErrorBoundary;
	pub use leptoskit_native::EventOutcome;
	pub use leptoskit_native::FocusIndicator;
	pub use leptoskit_native::FocusRequest;
	pub use leptoskit_native::FormEnctype;
	pub use leptoskit_native::FormMethod;
	pub use leptoskit_native::Gesture;
	pub use leptoskit_native::GestureEvent;
	pub use leptoskit_native::GestureState;
	pub use leptoskit_native::KeyPress;
	pub use leptoskit_native::LayoutRect;
	pub use leptoskit_native::LinkTarget;
	pub use leptoskit_native::NativeEvent;
	pub use leptoskit_native::NativeEventSlot;
	pub use leptoskit_native::NativeKind;
	pub use leptoskit_native::NativeProps;
	#[cfg(any(not(target_arch = "wasm32"), feature = "surface"))]
	pub use leptoskit_native::NativeSurface;
	pub use leptoskit_native::Placement;
	pub use leptoskit_native::PointerEvent;
	pub use leptoskit_native::PointerKind;
	pub use leptoskit_native::PointerPhase;
	pub use leptoskit_native::Reveal;
	pub use leptoskit_native::ScrollAlign;
	pub use leptoskit_native::SelectOption;
	pub use leptoskit_native::Suspense;
	pub use leptoskit_native::ThemeScope;
	pub use leptoskit_native::WheelEvent;
	pub use leptoskit_native::components::*;
	pub use leptoskit_native::motion::Easing;
	pub use leptoskit_native::motion::Inset;
	pub use leptoskit_native::motion::Motion;
	pub use leptoskit_native::motion::Pose;
	pub use leptoskit_native::motion::Spring;
	pub use leptoskit_native::motion::ViewPhase;
	pub use leptoskit_native::motion::ViewRange;
	pub use leptoskit_native::reactive::Get;
	pub use leptoskit_native::reactive::GetUntracked;
	pub use leptoskit_native::reactive::RwSignal;
	pub use leptoskit_native::reactive::Set;
	pub use leptoskit_native::reactive::Update;
	pub use leptoskit_native::reactive::With;
	pub use leptoskit_native::reactive::WithUntracked;
	pub use leptoskit_native::remember::remember;
	pub use leptoskit_native::remember::remember_keyed;
	pub use leptoskit_native::shortcut::Shortcut;
	pub use leptoskit_native::shortcut::use_shortcut;
	pub use leptoskit_native::tailwind::ClassError;
	pub use leptoskit_native::tailwind::StyleContext;
	pub use leptoskit_native::tailwind::Tailwind;
	pub use leptoskit_native::tailwind::Theme;
	pub use leptoskit_native::tailwind::ThemeLength;
	pub use leptoskit_native::tailwind::ThemeOverrides;
	pub use leptoskit_native::target::Capability;
	pub use leptoskit_native::target::CapabilitySupport;
	pub use leptoskit_native::target::PlatformCapabilities;
	pub use leptoskit_native::target::PlatformFamily;
	pub use leptoskit_native::target::PlatformSwitch;
	pub use leptoskit_native::target::TargetPlatform;
	pub use leptoskit_native::view::Children;
	pub use leptoskit_native::view::Fragment;
	pub use leptoskit_native::view::IntoChildren;
	pub use leptoskit_native::view::IntoView;
	pub use leptoskit_yoga::Align;
	pub use leptoskit_yoga::Dimension;
	pub use leptoskit_yoga::Direction;
	pub use leptoskit_yoga::FlexDirection;
	pub use leptoskit_yoga::JustifyContent;
	pub use leptoskit_yoga::Style;
}

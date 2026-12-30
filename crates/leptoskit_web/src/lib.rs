//! <!-- {=webSummary|trim|linePrefix:"//! ":true} -->
//!
//! Fine-grained, zero-Tachys web runtime for leptoskit: direct keyed DOM renderer for
//! `leptoskit_native::Element` trees, fast single-buffer and async SSR with
//! `SuspenseContext` and `MetaContext`, single-pass hydration, partial-hydration islands,
//! lightweight HTML builders, direct Axum SSR routes, and zero-PII flight-recorder
//! breadcrumbs.
//!
//! <!-- {/webSummary} -->
//!
//! Zero-Tachys fine-grained DOM renderer, Async SSR, single-pass hydrator,
//! partial-hydration islands, lightweight HTML builder, and direct Axum
//! integration for `leptoskit`.
//!
//! `leptoskit_web` replaces external `leptos`, `tachys`, `leptos_meta`,
//! `leptos_axum`, and `hydration_context` with a small, purpose-built runtime
//! wired directly to `leptoskit_reactive` (including causal graph observability
//! and zero-PII [`leptoskit_reactive::flight_recorder`] breadcrumbs) and
//! `leptoskit_native::Element`.

#[cfg(all(target_arch = "wasm32", feature = "csr"))]
mod adopt;
#[cfg(feature = "axum")]
pub mod axum;
pub mod browser;
pub mod csp;
pub mod dom;
pub mod html;
pub mod islands;

#[cfg(all(target_arch = "wasm32", feature = "csr"))]
mod post_commit;
pub mod semantics;
pub mod split;
pub mod ssr;
pub mod styles;
pub mod suspense;
mod sync;
mod theme_head;
pub mod vdom;

#[cfg(feature = "axum")]
pub use crate::axum::LeptoskitRoutes;
#[cfg(feature = "axum")]
pub use crate::axum::RequestParts;
#[cfg(feature = "axum")]
pub use crate::axum::ResponseOptions;
#[cfg(feature = "axum")]
pub use crate::axum::redirect;
#[cfg(feature = "axum")]
pub use crate::axum::render_app_async;
#[cfg(feature = "axum")]
pub use crate::axum::render_app_async_with_context;
#[cfg(feature = "axum")]
pub use crate::axum::render_app_async_with_parts;
pub use crate::browser::IntervalHandle;
#[cfg(all(target_arch = "wasm32", feature = "csr", feature = "rive"))]
pub use crate::browser::rive::provide_rive_runtime;
pub use crate::browser::set_interval;
pub use crate::browser::set_interval_with_handle;
pub use crate::browser::set_timeout;
pub use crate::browser::window_event_listener;
pub use crate::csp::ContentSecurityPolicy;
pub use crate::csp::CspError;

#[cfg(any(test, not(target_arch = "wasm32"), feature = "memory-dom"))]
pub use crate::dom::DomNodeId;
#[cfg(any(test, not(target_arch = "wasm32"), feature = "memory-dom"))]
pub use crate::dom::DomStats;
#[cfg(any(test, not(target_arch = "wasm32"), feature = "memory-dom"))]
pub use crate::dom::MemoryDom;
pub use crate::dom::MountedHandle;
#[cfg(all(target_arch = "wasm32", feature = "csr"))]
pub use crate::dom::hydrate_body;
#[cfg(all(target_arch = "wasm32", feature = "csr"))]
pub use crate::dom::hydrate_element_body;
#[cfg(all(target_arch = "wasm32", feature = "csr"))]
pub use crate::dom::hydrate_html_body;
#[cfg(all(target_arch = "wasm32", feature = "csr"))]
pub use crate::dom::hydrate_to;
#[cfg(all(target_arch = "wasm32", feature = "csr"))]
pub use crate::dom::mount_element_to;
#[cfg(all(target_arch = "wasm32", feature = "csr"))]
pub use crate::dom::mount_element_to_body;
#[cfg(all(target_arch = "wasm32", feature = "csr"))]
pub use crate::dom::mount_html_to_body;
#[cfg(all(target_arch = "wasm32", feature = "csr"))]
pub use crate::dom::mount_to;
#[cfg(all(target_arch = "wasm32", feature = "csr"))]
pub use crate::dom::mount_to_body;
pub use crate::html::HtmlElement;
pub use crate::html::HtmlNode;
pub use crate::html::MetaContext;
pub use crate::html::RawHtml;
pub use crate::html::ShellOptions;
pub use crate::html::escape_html_attr;
pub use crate::html::escape_html_text;
pub use crate::html::escape_json_for_script;
pub use crate::html::set_meta;
pub use crate::html::set_title;
#[cfg(all(target_arch = "wasm32", feature = "hydrate"))]
pub use crate::islands::hydrate_island_element;
pub use crate::islands::hydrate_island_from_json;
#[cfg(all(target_arch = "wasm32", feature = "hydrate"))]
pub use crate::islands::hydrate_islands;
pub use crate::islands::register_element_island;
pub use crate::islands::register_island;
pub use crate::islands::registered_islands;
pub use crate::islands::render_island;
#[cfg(all(target_arch = "wasm32", feature = "hydrate"))]
pub use crate::islands::unmount_disconnected_islands;
pub use crate::split::SplitLoaderError;
pub use crate::split::SplitState;
pub use crate::split::load_split;
pub use crate::ssr::HYDRATION_SCRIPT_ID;
pub use crate::ssr::SsrOptions;
pub use crate::ssr::SsrOutput;
#[cfg(feature = "ssr")]
pub use crate::ssr::render_document_async;
pub use crate::ssr::render_document_sync;
#[cfg(feature = "ssr")]
pub use crate::ssr::render_document_with_context_async;
pub use crate::ssr::render_element_to_string;
pub use crate::ssr::render_to_string;
pub use crate::suspense::SuspenseContext;
pub use crate::suspense::SuspenseGuard;
pub use crate::suspense::error_boundary;
pub use crate::suspense::error_boundary_catching;
pub use crate::suspense::suspense;
pub use crate::suspense::suspense_element;
pub use crate::vdom::CompiledTree;
pub use crate::vdom::VElement;
pub use crate::vdom::VIsland;
pub use crate::vdom::VNode;
pub use crate::vdom::compile_element;

/// Converts a shared [`leptoskit_native::Element`] into a web [`HtmlNode`].
#[must_use]
pub fn render(element: leptoskit_native::Element) -> HtmlNode {
	HtmlNode::native(element)
}

/// Evaluates a screen builder closure returning a shared
/// [`leptoskit_native::Element`] into a web [`HtmlNode`].
#[must_use]
pub fn screen(view: impl FnOnce() -> leptoskit_native::Element) -> HtmlNode {
	HtmlNode::native(view())
}

/// Commonly imported web runtime primitives.
pub mod prelude {
	#[cfg(feature = "axum")]
	pub use crate::axum::LeptoskitRoutes;
	#[cfg(feature = "axum")]
	pub use crate::axum::RequestParts;
	#[cfg(feature = "axum")]
	pub use crate::axum::ResponseOptions;
	#[cfg(feature = "axum")]
	pub use crate::axum::redirect;
	pub use crate::browser::IntervalHandle;
	pub use crate::browser::set_interval;
	pub use crate::browser::set_interval_with_handle;
	pub use crate::browser::set_timeout;
	pub use crate::browser::window_event_listener;
	#[cfg(any(test, not(target_arch = "wasm32"), feature = "memory-dom"))]
	pub use crate::dom::MemoryDom;
	pub use crate::dom::MountedHandle;
	#[cfg(all(target_arch = "wasm32", feature = "csr"))]
	pub use crate::dom::hydrate_body;
	#[cfg(all(target_arch = "wasm32", feature = "csr"))]
	pub use crate::dom::hydrate_element_body;
	#[cfg(all(target_arch = "wasm32", feature = "csr"))]
	pub use crate::dom::hydrate_html_body;
	#[cfg(all(target_arch = "wasm32", feature = "csr"))]
	pub use crate::dom::hydrate_to;
	#[cfg(all(target_arch = "wasm32", feature = "csr"))]
	pub use crate::dom::mount_element_to;
	#[cfg(all(target_arch = "wasm32", feature = "csr"))]
	pub use crate::dom::mount_element_to_body;
	#[cfg(all(target_arch = "wasm32", feature = "csr"))]
	pub use crate::dom::mount_html_to_body;
	#[cfg(all(target_arch = "wasm32", feature = "csr"))]
	pub use crate::dom::mount_to;
	#[cfg(all(target_arch = "wasm32", feature = "csr"))]
	pub use crate::dom::mount_to_body;
	pub use crate::html::HtmlElement;
	pub use crate::html::HtmlNode;
	pub use crate::html::MetaContext;
	pub use crate::html::RawHtml;
	pub use crate::html::ShellOptions;
	pub use crate::html::set_meta;
	pub use crate::html::set_title;
	pub use crate::islands::register_element_island;
	pub use crate::islands::register_island;
	pub use crate::islands::render_island;
	pub use crate::render;
	pub use crate::screen;
	pub use crate::split::SplitLoaderError;
	pub use crate::split::SplitState;
	pub use crate::ssr::SsrOptions;
	pub use crate::ssr::SsrOutput;
	pub use crate::ssr::render_element_to_string;
	pub use crate::ssr::render_to_string;
	pub use crate::suspense::SuspenseContext;
	pub use crate::suspense::error_boundary;
	pub use crate::suspense::suspense;
	pub use crate::suspense::suspense_element;
	pub use crate::vdom::VNode;
}

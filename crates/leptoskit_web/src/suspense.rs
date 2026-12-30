//! Reactive [`SuspenseContext`], [`Suspense`], and [`ErrorBoundary`] primitives
//! backed directly by `leptoskit_reactive`.

use leptoskit_native::Element;
pub use leptoskit_reactive::SuspenseContext;
pub use leptoskit_reactive::SuspenseGuard;

use crate::html::HtmlNode;

/// Renders `children`, falling back to `fallback` whenever the enclosing
/// [`SuspenseContext`] has pending async work.
#[must_use]
pub fn suspense(
	fallback: impl FnOnce() -> HtmlNode,
	children: impl FnOnce() -> HtmlNode,
) -> HtmlNode {
	let rendered = children();

	if let Some(ctx) = SuspenseContext::current()
		&& ctx.pending() > 0
	{
		return fallback();
	}
	rendered
}

/// Renders an [`Element`] subtree, falling back to `fallback` whenever the
/// enclosing [`SuspenseContext`] has pending async work.
#[must_use]
pub fn suspense_element(
	fallback: impl FnOnce() -> Element,
	children: impl FnOnce() -> Element,
) -> Element {
	let rendered = children();

	if let Some(ctx) = SuspenseContext::current()
		&& ctx.pending() > 0
	{
		return fallback();
	}
	rendered
}

/// Renders `body` and intercepts `Err(e)` values with `fallback`.
#[must_use]
pub fn error_boundary<E>(
	body: impl FnOnce() -> Result<HtmlNode, E>,
	fallback: impl FnOnce(E) -> HtmlNode,
) -> HtmlNode {
	match body() {
		Ok(node) => node,
		Err(err) => fallback(err),
	}
}

/// Renders `body` inside `std::panic::catch_unwind` and turns panics into a
/// fallback view (on platforms with unwind support).
#[must_use]
pub fn error_boundary_catching(
	body: impl FnOnce() -> HtmlNode + std::panic::UnwindSafe,
	fallback: impl FnOnce(String) -> HtmlNode,
) -> HtmlNode {
	match std::panic::catch_unwind(body) {
		Ok(node) => node,
		Err(payload) => {
			let message = if let Some(s) = payload.downcast_ref::<&str>() {
				(*s).to_owned()
			} else if let Some(s) = payload.downcast_ref::<String>() {
				s.clone()
			} else {
				"unexpected panic inside ErrorBoundary".to_owned()
			};

			fallback(message)
		}
	}
}

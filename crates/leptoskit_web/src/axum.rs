//! Direct Axum 0.8 SSR integration replacing `leptos_axum`.
//!
//! Provides [`ResponseOptions`], [`RequestParts`], [`redirect`],
//! [`render_app_async`], [`render_app_async_with_context`], and the
//! [`LeptoskitRoutes`] extension trait on [`axum::Router`].

use std::sync::Arc;

use axum::Router;
use axum::http::HeaderMap;
use axum::http::HeaderName;
use axum::http::HeaderValue;
use axum::http::Method;
use axum::http::StatusCode;
use axum::http::Uri;
use axum::http::header;
use axum::response::IntoResponse;
use axum::response::Response;
use axum::routing::get;
use leptoskit_reactive::Executor;
use leptoskit_reactive::provide_context;
use leptoskit_reactive::use_context;

use crate::html::HtmlNode;
use crate::ssr::SsrOptions;
use crate::ssr::render_document_with_context_async;
use crate::sync::Mutex;

/// Request metadata provided in reactive context during Axum SSR.
#[derive(Clone, Debug)]
pub struct RequestParts {
	/// HTTP method (`GET`, `POST`, etc.).
	pub method: Method,
	/// Full request URI (path + optional query string).
	pub uri: Uri,
	/// Incoming request headers.
	pub headers: HeaderMap,
}

impl RequestParts {
	/// Creates [`RequestParts`] from Axum extractors.
	#[must_use]
	pub const fn new(method: Method, uri: Uri, headers: HeaderMap) -> Self {
		Self {
			method,
			uri,
			headers,
		}
	}

	/// Returns the request path portion of the URI.
	#[must_use]
	pub fn path(&self) -> &str {
		self.uri.path()
	}

	/// Returns the optional query string without leading `?`.
	#[must_use]
	pub fn query(&self) -> Option<&str> {
		self.uri.query()
	}

	/// Looks up the active [`RequestParts`] from the current reactive owner.
	#[must_use]
	pub fn current() -> Option<Self> {
		use_context::<Self>()
	}
}

#[derive(Default)]
struct ResponseOptionsInner {
	status: Option<StatusCode>,
	headers: HeaderMap,
}

/// Per-request HTTP response controls provided in reactive context during SSR
/// (replaces `leptos_axum::ResponseOptions`).
#[derive(Clone, Default)]
pub struct ResponseOptions {
	inner: Arc<Mutex<ResponseOptionsInner>>,
}

impl std::fmt::Debug for ResponseOptions {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		let guard = self.inner.lock();
		f.debug_struct("ResponseOptions")
			.field("status", &guard.status)
			.field("headers", &guard.headers)
			.finish()
	}
}

impl ResponseOptions {
	/// Creates default [`ResponseOptions`] (status `200 OK`, no custom headers).
	#[must_use]
	pub fn new() -> Self {
		Self::default()
	}

	/// Looks up the active [`ResponseOptions`] on the current reactive owner.
	#[must_use]
	pub fn current() -> Option<Self> {
		use_context::<Self>()
	}

	/// Overrides the HTTP status code of the SSR response.
	pub fn set_status(&self, status: StatusCode) {
		self.inner.lock().status = Some(status);
	}

	/// Returns the currently configured status code (default `200 OK`).
	#[must_use]
	pub fn status(&self) -> StatusCode {
		self.inner.lock().status.unwrap_or(StatusCode::OK)
	}

	/// Inserts or replaces a response header.
	pub fn insert_header(&self, name: HeaderName, value: HeaderValue) {
		self.inner.lock().headers.insert(name, value);
	}

	/// Appends a response header (useful for multiple `Set-Cookie` headers).
	pub fn append_header(&self, name: HeaderName, value: HeaderValue) {
		self.inner.lock().headers.append(name, value);
	}

	/// Marks the response as a `302 Found` redirect to `location`.
	pub fn redirect(&self, location: &str) {
		if let Ok(value) = HeaderValue::from_str(location) {
			let mut guard = self.inner.lock();
			guard.status = Some(StatusCode::FOUND);
			guard.headers.insert(header::LOCATION, value);
		}
	}

	fn snapshot(&self) -> (StatusCode, HeaderMap) {
		let guard = self.inner.lock();
		(
			guard.status.unwrap_or(StatusCode::OK),
			guard.headers.clone(),
		)
	}
}

/// Issues an HTTP `302 Found` redirect on the active SSR [`ResponseOptions`].
pub fn redirect(location: &str) {
	if let Some(opts) = ResponseOptions::current() {
		opts.redirect(location);
	}
}

/// Converts leptoskit `:param` and `*rest` route segments into Axum 0.8
/// `{param}` and `{*rest}` path syntax.
#[must_use]
pub fn normalize_axum_path(pattern: &str) -> String {
	if pattern.is_empty() || pattern == "/" {
		return "/".to_owned();
	}

	let mut out = String::with_capacity(pattern.len() + 4);

	for segment in pattern.split('/') {
		if segment.is_empty() {
			continue;
		}

		out.push('/');

		if let Some(param) = segment.strip_prefix(':') {
			out.push('{');
			out.push_str(param);
			out.push('}');
		} else if let Some(rest) = segment.strip_prefix('*') {
			out.push_str("{*");

			if rest.is_empty() {
				out.push_str("rest");
			} else {
				out.push_str(rest);
			}

			out.push('}');
		} else {
			out.push_str(segment);
		}
	}

	if out.is_empty() { "/".to_owned() } else { out }
}

/// Renders an SSR application for one HTTP request, providing [`RequestParts`],
/// [`axum::http::request::Parts`], and [`ResponseOptions`] in reactive context
/// and awaiting pending suspense tasks before emitting the HTML response.
pub async fn render_app_async<F>(
	options: SsrOptions,
	request_parts: RequestParts,
	app: F,
) -> Response
where
	F: Fn() -> HtmlNode + Send + Sync + 'static,
{
	render_app_async_with_context(options, request_parts, || {}, app).await
}

/// Like [`render_app_async`], additionally running `provide_ctx` on the request
/// reactive owner before rendering.
pub async fn render_app_async_with_context<C, F>(
	options: SsrOptions,
	request_parts: RequestParts,
	provide_ctx: C,
	app: F,
) -> Response
where
	C: FnOnce(),
	F: Fn() -> HtmlNode + Send + Sync + 'static,
{
	let mut builder = axum::http::Request::builder()
		.method(request_parts.method.clone())
		.uri(request_parts.uri.clone());

	if let Some(headers) = builder.headers_mut() {
		*headers = request_parts.headers.clone();
	}

	let (parts, ()) = builder
		.body(())
		.unwrap_or_else(|_| axum::http::Request::new(()))
		.into_parts();
	render_app_async_with_parts(options, parts, provide_ctx, app).await
}

/// Renders an SSR application from full Axum [`axum::http::request::Parts`]
/// (preserving middleware `Extensions` such as auth sessions and per-request
/// database handles for `leptoskit_auth`, `leptoskit_idp`, `leptoskit_rpc`,
/// and `leptoskit_router`).
pub async fn render_app_async_with_parts<C, F>(
	options: SsrOptions,
	parts: axum::http::request::Parts,
	provide_ctx: C,
	app: F,
) -> Response
where
	C: FnOnce(),
	F: Fn() -> HtmlNode + Send + Sync + 'static,
{
	Executor::init_tokio();
	let response_options = ResponseOptions::new();
	let response_options_ctx = response_options.clone();
	let request_parts = RequestParts::new(
		parts.method.clone(),
		parts.uri.clone(),
		parts.headers.clone(),
	);

	let output = render_document_with_context_async(
		&options,
		move || {
			provide_context(parts);
			provide_context(request_parts);
			provide_context(response_options_ctx);
			provide_ctx();
		},
		app,
	)
	.await;

	let (status, mut headers) = response_options.snapshot();

	if !headers.contains_key(header::CONTENT_TYPE) {
		headers.insert(
			header::CONTENT_TYPE,
			HeaderValue::from_static("text/html; charset=utf-8"),
		);
	}

	let mut response = (status, output.html).into_response();
	response.headers_mut().extend(headers);
	response
}

/// Extension trait adding direct leptoskit SSR route registration to
/// [`axum::Router`] without `leptos_axum`.
pub trait LeptoskitRoutes<S>: Sized {
	/// Registers GET handlers for every route pattern in `routes`, converting
	/// `:param` / `*rest` syntax automatically.
	#[must_use]
	fn leptoskit_routes<I, P, F>(self, options: SsrOptions, routes: I, app: F) -> Self
	where
		I: IntoIterator<Item = P>,
		P: AsRef<str>,
		F: Fn() -> HtmlNode + Clone + Send + Sync + 'static;

	/// Registers GET handlers for every route pattern in `routes` with a custom
	/// per-request context provider closure.
	#[must_use]
	fn leptoskit_routes_with_context<I, P, C, F>(
		self,
		options: SsrOptions,
		routes: I,
		provide_ctx: C,
		app: F,
	) -> Self
	where
		I: IntoIterator<Item = P>,
		P: AsRef<str>,
		C: Fn() + Clone + Send + Sync + 'static,
		F: Fn() -> HtmlNode + Clone + Send + Sync + 'static;
}

impl<S> LeptoskitRoutes<S> for Router<S>
where
	S: Clone + Send + Sync + 'static,
{
	fn leptoskit_routes<I, P, F>(self, options: SsrOptions, routes: I, app: F) -> Self
	where
		I: IntoIterator<Item = P>,
		P: AsRef<str>,
		F: Fn() -> HtmlNode + Clone + Send + Sync + 'static,
	{
		self.leptoskit_routes_with_context(options, routes, || {}, app)
	}

	fn leptoskit_routes_with_context<I, P, C, F>(
		mut self,
		options: SsrOptions,
		routes: I,
		provide_ctx: C,
		app: F,
	) -> Self
	where
		I: IntoIterator<Item = P>,
		P: AsRef<str>,
		C: Fn() + Clone + Send + Sync + 'static,
		F: Fn() -> HtmlNode + Clone + Send + Sync + 'static,
	{
		for pattern in routes {
			let axum_path = normalize_axum_path(pattern.as_ref());

			let options = options.clone();
			let provide_ctx = provide_ctx.clone();
			let app = app.clone();
			self = self.route(
				&axum_path,
				get(move |request: axum::http::Request<axum::body::Body>| {
					let options = options.clone();
					let provide_ctx = provide_ctx.clone();
					let app = app.clone();
					async move {
						let (parts, _) = request.into_parts();
						render_app_async_with_parts(options, parts, provide_ctx, app).await
					}
				}),
			);
		}

		self
	}
}

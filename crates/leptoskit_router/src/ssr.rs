//! Server-rendered apps: file routes in step with `leptoskit_web::axum` and
//! the request URL.

use leptoskit_reactive::use_context;

use crate::NoMatch;
use crate::Routable;
use crate::Router;

/// One SSR route path registered with `leptoskit_web::axum::LeptoskitRoutes`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct RouteListing {
	path: String,
}

impl RouteListing {
	/// Creates a listing for `path`.
	#[must_use]
	pub fn new(path: impl Into<String>) -> Self {
		Self { path: path.into() }
	}

	/// The Axum path pattern for this route.
	#[must_use]
	pub fn path(&self) -> &str {
		&self.path
	}
}

impl From<RouteListing> for String {
	fn from(listing: RouteListing) -> Self {
		listing.path
	}
}

impl AsRef<str> for RouteListing {
	fn as_ref(&self) -> &str {
		&self.path
	}
}

/// Builds the route table `leptoskit_web::axum::LeptoskitRoutes` expects from
/// the paths `leptoskit routes` wrote in `axum_route_list`.
pub fn route_listings(paths: impl IntoIterator<Item = impl Into<String>>) -> Vec<RouteListing> {
	paths.into_iter().map(route_listing).collect()
}

/// One SSR path that should answer with the app shell.
pub fn route_listing(path: impl Into<String>) -> RouteListing {
	RouteListing::new(path)
}

/// A router for the request being rendered, when `leptoskit_web::axum`
/// provided `http::request::Parts` in reactive context.
pub fn navigation_from_request<R>() -> Result<Router<R>, NoMatch>
where
	R: Routable + Clone + PartialEq + Send + Sync + 'static,
{
	let parts = use_context::<http::request::Parts>().ok_or(NoMatch)?;
	let path = parts
		.uri
		.path_and_query()
		.map_or_else(|| parts.uri.path().to_owned(), ToString::to_string);
	Ok(Router::for_page(R::parse(&path)?))
}

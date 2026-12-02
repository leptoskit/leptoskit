//! A fresh sign-in for dangerous actions: whether someone signed in at the
//! main site recently enough, and the route that asks them to sign in there
//! again before coming back to the page they were on.

use std::fmt::Write as _;
use std::time::Duration;

use axum::Extension;
use axum::extract::Query;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::response::Response;
use leptoskit_auth::ProviderOptions;
use leptoskit_auth::RequestInfo;
use serde::Deserialize;

use crate::Admin;
use crate::BASE;
use crate::access;
use crate::server;

/// How recently someone must have signed in at the main site for an action
/// that asks for a fresh sign-in: five minutes.
pub const FRESH_SIGN_IN: Duration = Duration::from_mins(5);

/// Where the route that starts a fresh sign-in lives, under [`BASE`].
pub(crate) const PATH: &str = "/sign-in/fresh";

#[derive(Deserialize)]
pub(crate) struct FreshQuery {
	return_to: Option<String>,
}

/// `GET {BASE}/sign-in/fresh?return_to=…`: sends the browser to the main
/// site to sign in again, within [`FRESH_SIGN_IN`], and back to `return_to`,
/// a page of the admin's own (its home when there's none). Anything else is
/// refused with 400 before a sign-in starts, so the route can't be used to
/// send anyone to another site.
pub(crate) async fn start(
	Extension(admin): Extension<Admin>,
	request: RequestInfo,
	Query(query): Query<FreshQuery>,
) -> Response {
	let asked = query.return_to.unwrap_or_else(|| format!("{BASE}/"));
	let Some(return_to) = admin_page(&asked) else {
		return server::no_store(
			(
				StatusCode::BAD_REQUEST,
				"A fresh sign-in can only come back to a page of the admin.",
			)
				.into_response(),
		);
	};

	match admin
		.auth()
		.provider_sign_in_redirect(
			access::PROVIDER,
			Some(return_to),
			ProviderOptions::fresh(FRESH_SIGN_IN),
			&request,
		)
		.await
	{
		Ok(response) => response,
		Err(error) => server::no_store(error.into_response()),
	}
}

/// The path that starts a fresh sign-in and comes back to `return_to`, a
/// page of the admin's own.
pub(crate) fn path(return_to: &str) -> Option<String> {
	let return_to = admin_page(return_to)?;
	Some(format!("{BASE}{PATH}?return_to={}", encode(return_to)))
}

/// `path` when it's a page of this admin, on its own site: a path under
/// [`BASE`], with an optional query and fragment, short, and with nothing
/// a browser might read as another site or another place: no `//`, no `\`,
/// no `.` or `..` segment (written plainly or percent-encoded), and no
/// control characters or spaces.
pub(crate) fn admin_page(path: &str) -> Option<&str> {
	let rest = path.strip_prefix(BASE)?;
	let under_base = rest.is_empty() || rest.starts_with(['/', '?', '#']);
	let (location, _) = path.split_once(['?', '#']).unwrap_or((path, ""));
	let clean = path.len() <= 1024
		&& !path.contains('\\')
		&& !path
			.chars()
			.any(|character| character.is_control() || character.is_whitespace())
		&& !location.contains("//")
		&& !location.split('/').any(|segment| {
			let segment = segment.to_ascii_lowercase().replace("%2e", ".");
			segment == "." || segment == ".."
		});

	(under_base && clean).then_some(path)
}

/// `value`, percent-encoded for a query: everything but unreserved
/// characters and `/`.
fn encode(value: &str) -> String {
	let mut encoded = String::with_capacity(value.len());

	for byte in value.bytes() {
		if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~' | b'/') {
			encoded.push(char::from(byte));
		} else {
			let _ = write!(encoded, "%{byte:02X}");
		}
	}

	encoded
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn only_the_admins_own_pages_are_returned_to() {
		for page in [
			BASE.to_owned(),
			format!("{BASE}/"),
			format!("{BASE}?tab=send"),
			format!("{BASE}/notifications/compose?to=a%2Fb#send"),
		] {
			assert_eq!(admin_page(&page), Some(page.as_str()), "{page}");
		}

		for elsewhere in [
			String::new(),
			"/".to_owned(),
			"//evil.example".to_owned(),
			"https://evil.example/".to_owned(),
			format!("https://admin.example{BASE}/"),
			format!("{BASE}evil"),
			format!("{BASE}//evil.example"),
			format!("{BASE}/./x"),
			format!("{BASE}/../auth"),
			format!("{BASE}/%2E%2e/auth"),
			format!("{BASE}/\\evil.example"),
			format!("{BASE}/x y"),
			format!("{BASE}/x\ty"),
			format!("{BASE}/{}", "x".repeat(1024)),
		] {
			assert_eq!(admin_page(&elsewhere), None, "{elsewhere:?}");
		}
	}

	#[test]
	fn the_return_path_is_encoded_for_the_query() {
		assert_eq!(
			path(&format!("{BASE}/a?b=c&d=e f#g")),
			None,
			"a space is refused"
		);
		assert_eq!(
			path(&format!("{BASE}/a?b=c&d=%20#g")).as_deref(),
			Some(
				"/_leptoskit/admin/sign-in/fresh?return_to=/_leptoskit/admin/a%3Fb%3Dc%26d%3D%\
				 2520%23g"
			)
		);
	}
}

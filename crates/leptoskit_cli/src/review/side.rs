//! One version of the app, on an address of its own.
//!
//! Each version has its own origin, so both can be open on one page without
//! sharing storage. Cookies are the exception: a browser sends them to every
//! port of a host, so signing in to one version would sign you out of the
//! other. Each version's cookies get a name of their own on the way through.
//!
//! The app reports what it shows to a path on the same origin, which works
//! for a phone on the network as well as for this machine.

use std::sync::Arc;

use axum::Router;
use axum::extract::Path;
use axum::extract::Request;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::http::HeaderValue;
use axum::http::StatusCode;
use axum::http::Uri;
use axum::http::header;
use axum::middleware::Next;
use axum::response::IntoResponse as _;
use axum::response::Redirect;
use axum::response::Response;
use axum::routing::get;
use leptoskit_codepush::dev::token_matches;
use leptoskit_review::By;
use leptoskit_review::Side;

use super::address::OPEN;
use super::page;
use super::server::Shared;
use super::server::cookies;
use super::server::refuse;
use crate::devtools::sessions::Agents;
use crate::services::proxy::Upstream;
use crate::services::proxy::pass;
use crate::services::proxy::upstream;

/// Where the app reports what it shows, on its own origin.
pub(super) const HUB: &str = "/_leptoskit/review/hub";

struct State_ {
	shared: Arc<Shared>,
	side: Side,
	client: Upstream,
}

/// One version's origin.
pub(super) fn router(shared: Arc<Shared>, side: Side) -> Router {
	let agents = shared.served(side).sessions.agent_routes(Agents::Page);
	let state = Arc::new(State_ {
		shared,
		side,
		client: upstream(),
	});
	Router::new()
		.fallback(forward)
		.with_state(Arc::clone(&state))
		.nest(HUB, agents)
		.layer(axum::middleware::from_fn_with_state(
			Arc::clone(&state),
			gate,
		))
		.merge(
			Router::new()
				.route(&format!("{OPEN}/{{token}}/"), get(open))
				.route(&format!("{OPEN}/{{token}}/{{*route}}"), get(open))
				.with_state(state),
		)
}

/// Trades the token for this origin's own cookie, and goes to a screen. The
/// page loads a version here, since a cookie of the page's host doesn't reach
/// a version that has a host of its own.
async fn open(
	State(state): State<Arc<State_>>,
	Path(path): Path<Vec<(String, String)>>,
	headers: HeaderMap,
	uri: Uri,
) -> Response {
	let token = path.first().map_or("", |(_, token)| token.as_str());

	if !token_matches(token, &state.shared.token) {
		return refuse();
	}

	let whole = uri
		.path_and_query()
		.map_or("/", axum::http::uri::PathAndQuery::as_str);
	let screen = whole
		.get(OPEN.len() + 1 + token.len()..)
		.unwrap_or_default()
		.trim_start_matches(['/', '\\']);
	(
		[(header::SET_COOKIE, state.shared.let_in(&headers))],
		Redirect::to(&format!("/{screen}")),
	)
		.into_response()
}

/// Lets in browsers that opened the review's link.
async fn gate(State(state): State<Arc<State_>>, request: Request, next: Next) -> Response {
	if state.shared.who(request.headers()) == Some(By::Reviewer) {
		next.run(request).await
	} else if request.method().is_safe() {
		state.shared.turn_away(request.headers(), Some(state.side))
	} else {
		refuse()
	}
}

/// Passes a request on to the app.
async fn forward(State(state): State<Arc<State_>>, mut request: Request) -> Response {
	let Some(address) = state.shared.served(state.side).address() else {
		return waiting(state.side);
	};
	let secure = state.shared.addresses.is_secure(request.headers());
	only_own_cookies(request.headers_mut(), state.side);

	match pass(&state.client, address, request).await {
		Ok(mut response) => {
			let headers = response.headers_mut();
			name_cookies(headers, state.side, secure);
			let_frame(headers);
			response
		}
		// The app's server restarts after a change.
		Err(_) => waiting(state.side),
	}
}

fn waiting(side: Side) -> Response {
	page::notice(
		StatusCode::SERVICE_UNAVAILABLE,
		"Still building",
		&format!("The {side} version opens here by itself when it is ready."),
		true,
	)
}

/// What a version's cookies start with in the browser.
fn prefix(side: Side) -> String {
	format!("lk-{side}.")
}

/// Leaves only this version's cookies, under the names the app gave them.
/// The review's own cookie stays behind too.
fn only_own_cookies(headers: &mut HeaderMap, side: Side) {
	let prefix = prefix(side);
	let own: Vec<String> = cookies(headers)
		.filter_map(|(name, value)| Some(format!("{}={value}", name.strip_prefix(&prefix)?)))
		.collect();
	headers.remove(header::COOKIE);

	if !own.is_empty()
		&& let Ok(value) = HeaderValue::from_str(&own.join("; "))
	{
		headers.insert(header::COOKIE, value);
	}
}

/// Gives the cookies an app sets this version's names.
fn name_cookies(headers: &mut HeaderMap, side: Side, secure: bool) {
	let prefix = prefix(side);
	let set: Vec<HeaderValue> = headers
		.get_all(header::SET_COOKIE)
		.iter()
		.filter_map(|value| {
			HeaderValue::from_str(&format!("{prefix}{}", held(value.to_str().ok()?, secure))).ok()
		})
		.collect();
	headers.remove(header::SET_COOKIE);

	for value in set {
		headers.append(header::SET_COOKIE, value);
	}
}

/// A cookie as this address can hold it. It isn't the host that the app may
/// name. And without TLS, a browser drops a cookie that asks for it.
fn held(cookie: &str, secure: bool) -> String {
	cookie
		.split(';')
		.enumerate()
		.filter_map(|(index, part)| {
			let name = part.trim().to_ascii_lowercase();

			if index == 0 {
				Some(part.to_owned())
			} else if name.starts_with("domain=") {
				None
			} else if secure {
				Some(part.to_owned())
			} else if name == "secure" || name == "partitioned" {
				None
			} else if name == "samesite=none" {
				// Only a cookie that asks for TLS can have it.
				Some(" SameSite=Lax".to_owned())
			} else {
				Some(part.to_owned())
			}
		})
		.collect::<Vec<_>>()
		.join(";")
}

/// Lets the review's page show the app in a frame, which an app may forbid.
/// Only its `frame-ancestors` go; the rest of its policy stays, so the app
/// behaves as it does on its own.
fn let_frame(headers: &mut HeaderMap) {
	headers.remove(header::X_FRAME_OPTIONS);
	let policies: Vec<HeaderValue> = headers
		.get_all(header::CONTENT_SECURITY_POLICY)
		.iter()
		.filter_map(|policy| {
			let rest = policy
				.to_str()
				.ok()?
				.split(';')
				.filter(|rule| {
					!rule
						.trim_start()
						.to_ascii_lowercase()
						.starts_with("frame-ancestors")
				})
				.collect::<Vec<_>>()
				.join(";");
			(!rest.trim().is_empty())
				.then(|| HeaderValue::from_str(&rest).ok())
				.flatten()
		})
		.collect();
	headers.remove(header::CONTENT_SECURITY_POLICY);

	for policy in policies {
		headers.append(header::CONTENT_SECURITY_POLICY, policy);
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn headers(name: &header::HeaderName, values: &[&str]) -> HeaderMap {
		let mut headers = HeaderMap::new();

		for value in values {
			headers.append(name.clone(), HeaderValue::from_str(value).unwrap());
		}

		headers
	}

	#[test]
	fn an_app_gets_only_its_own_cookies() {
		let mut sent = headers(
			&header::COOKIE,
			&[
				"leptoskit_review_7350=token; lk-before.session=old; lk-after.session=new",
				"lk-after.theme=dark; stray=1",
			],
		);
		only_own_cookies(&mut sent, Side::After);
		assert_eq!(sent[header::COOKIE], "session=new; theme=dark");

		let mut none = headers(&header::COOKIE, &["leptoskit_review_7350=token"]);
		only_own_cookies(&mut none, Side::Before);
		assert!(!none.contains_key(header::COOKIE));
	}

	#[test]
	fn a_cookie_is_named_after_its_version_and_works_without_tls() {
		let mut set = headers(
			&header::SET_COOKIE,
			&[
				"__Host-session=a; Path=/; Secure; HttpOnly; SameSite=None",
				"theme=dark; Domain=example.com",
			],
		);
		name_cookies(&mut set, Side::Before, false);
		let set: Vec<_> = set
			.get_all(header::SET_COOKIE)
			.iter()
			.map(|value| value.to_str().unwrap())
			.collect();
		assert_eq!(
			set,
			[
				"lk-before.__Host-session=a; Path=/; HttpOnly; SameSite=Lax",
				"lk-before.theme=dark"
			]
		);
	}

	#[test]
	fn a_frame_is_allowed_and_the_rest_of_the_policy_stays() {
		let mut sent = headers(
			&header::CONTENT_SECURITY_POLICY,
			&[
				"default-src 'self'; frame-ancestors 'none'; object-src 'none'",
				"frame-ancestors 'self'",
			],
		);
		sent.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
		let_frame(&mut sent);
		assert!(!sent.contains_key(header::X_FRAME_OPTIONS));
		let policies: Vec<_> = sent
			.get_all(header::CONTENT_SECURITY_POLICY)
			.iter()
			.collect();
		assert_eq!(policies, ["default-src 'self'; object-src 'none'"]);
	}
}

//! Users and organizations: the main site's accounts and organizations, as
//! its operators see them, and what support can do to them.
//!
//! The pages are `leptoskit_auth_ui`'s operator screens, the ones
//! LeptosKit Cloud's console shows too. They read and change the main site
//! in the browser through [`pass_on`], at `{BASE}/api/operator/*`, which
//! passes each call on to the main site's `/auth/operator/*` routes with
//! the signed-in admin's own access token from it. That token carries the
//! `operate` scope when the admin asks for it
//! ([`MainSite::operate`](crate::MainSite::operate)). So the main site
//! checks the person, not a secret the admin holds: they must be one of its
//! operators, and a change needs their sign-in there to be under five
//! minutes old. The admin asks for a fresh sign-in first, the way its other
//! dangerous actions do, and the screens send the person to sign in again
//! at the main site when it does.

use axum::Extension;
use axum::Router;
use axum::body::Bytes;
use axum::extract::Path;
use axum::extract::RawQuery;
use axum::http::HeaderMap;
use axum::http::Method;
use axum::http::StatusCode;
use axum::http::header;
use axum::response::IntoResponse;
use axum::response::Response;
use axum::routing::get;
use leptoskit_admin_pages::model::Page;
use leptoskit_admin_pages::model::users::Reach;
use leptoskit_admin_pages::model::users::Screen;
use leptoskit_admin_pages::model::users::Users;
use leptoskit_auth::ProviderFuture;
use leptoskit_auth::ProviderHttp;
use leptoskit_auth::ProviderRequest;
use leptoskit_auth::ProviderResponse;
use leptoskit_auth::SignedIn;
use serde_json::Value;
use serde_json::json;

use crate::Admin;
use crate::BASE;
use crate::access;
use crate::learn;
use crate::server;

/// The largest body a change may send on: what the operator screens send
/// is a few hundred bytes.
const LARGEST_BODY: usize = 64 * 1024;

pub(crate) fn router() -> Router {
	let at = |path: &str| format!("{BASE}{path}");

	Router::new()
		.route(&at("/users"), get(users_page))
		.route(&at("/users/{id}"), get(user_page))
		.route(&at("/organizations"), get(organizations_page))
		.route(&at("/organizations/{id}"), get(organization_page))
		.route(&at("/api/operator/{*path}"), get(pass_on).post(pass_on))
}

/// The network, for the main site's operator routes: ten seconds, no
/// redirects, and at most a megabyte back.
pub(crate) struct Network(reqwest::Client);

impl Network {
	pub(crate) fn new() -> Self {
		Self(
			reqwest::Client::builder()
				.timeout(std::time::Duration::from_secs(10))
				.redirect(reqwest::redirect::Policy::none())
				.user_agent(concat!("leptoskit-admin/", env!("CARGO_PKG_VERSION")))
				.build()
				.unwrap_or_default(),
		)
	}
}

impl ProviderHttp for Network {
	fn send(&self, request: ProviderRequest) -> ProviderFuture<'_> {
		const LARGEST: usize = 1024 * 1024;

		Box::pin(async move {
			let method = if request.method == "POST" {
				Method::POST
			} else {
				Method::GET
			};

			let mut builder = self.0.request(method, &request.url);

			for (name, value) in &request.headers {
				builder = builder.header(name, value);
			}

			if let Some(body) = request.body {
				builder = builder.body(body);
			}

			let mut response = builder.send().await.map_err(|error| error.to_string())?;
			let status = response.status().as_u16();
			let mut body = Vec::new();

			while let Some(chunk) = response.chunk().await.map_err(|error| error.to_string())? {
				body.extend_from_slice(&chunk);

				if body.len() > LARGEST {
					return Err("the main site's answer was too large".into());
				}
			}

			Ok(ProviderResponse { status, body })
		})
	}
}

/// Whether the admin can reach what `screen` shows of the main site for
/// `me`, with `here` the page a sign-in comes back to.
async fn reach(admin: &Admin, me: &SignedIn, screen: &Screen, here: &str) -> Reach {
	let inner = admin.inner();

	if !inner.main_site.operate {
		return Reach::NotConfigured;
	}

	// Only a missing token sends the admin back to sign in again; a token,
	// or a failure the screen says in its own words when it asks, continues.
	if let Ok(None) = inner
		.auth
		.provider_access_token(me.account, access::PROVIDER)
		.await
	{
		return Reach::SignInAgain(crate::fresh::path(here).unwrap_or_else(|| here.to_owned()));
	}

	// A main site without organizations has no routes for them: say so,
	// rather than let the screen fail to find them.
	if matches!(screen, Screen::Organizations | Screen::Organization(_))
		&& let Ok(answer) = send(admin, me, false, "summary", &[]).await
		&& let Ok(summary) = serde_json::from_slice::<leptoskit_auth::AuthSummary>(&answer.body)
		&& !summary.organizations
	{
		return Reach::NoOrganizations;
	}

	Reach::Ready
}

/// Renders the Users area's `screen` at `here`, for whoever the gate lets
/// in.
async fn show(
	admin: &Admin,
	me: Option<SignedIn>,
	headers: &HeaderMap,
	screen: Screen,
	here: &str,
) -> Response {
	let gate = match server::gate(admin, me.clone(), headers).await {
		Ok(gate) => gate,
		Err(response) => return response,
	};

	let Some(me) = me else {
		return server::failure("the gate let someone signed out through");
	};

	let states = match server::states(admin).await {
		Ok(states) => states,
		Err(error) => {
			return server::failure(&format!("the control service didn't answer: {error}"));
		}
	};

	let facts = server::analytics_facts(admin).await;
	let messaging = server::messaging(admin, &gate).await;
	let proof = learn::Proof {
		states: &states,
		now: server::now(),
		facts: facts.as_ref(),
		preferences: &gate.preferences,
		simulated: admin.inner().simulated_infrastructure,
		notifications: &messaging,
	};
	let reach = reach(admin, &me, &screen, here).await;
	let page = Page::Users(Box::new(Users {
		screen,
		reach,
		note: gate.preferences.note("users-support"),
	}));

	server::render_page(admin, &gate, headers, &proof, page, None).await
}

/// `GET {BASE}/users`: the main site's accounts, searched.
async fn users_page(
	Extension(admin): Extension<Admin>,
	me: Option<SignedIn>,
	headers: HeaderMap,
) -> Response {
	show(
		&admin,
		me,
		&headers,
		Screen::Users,
		&format!("{BASE}/users"),
	)
	.await
}

/// `GET {BASE}/users/{id}`: one account.
async fn user_page(
	Extension(admin): Extension<Admin>,
	me: Option<SignedIn>,
	headers: HeaderMap,
	Path(id): Path<String>,
) -> Response {
	let Ok(account) = leptoskit_db::Id::<leptoskit_auth::Account>::parse(&id) else {
		return server::not_found();
	};
	let id = account.to_string();
	let here = format!("{BASE}/users/{id}");

	show(&admin, me, &headers, Screen::User(id), &here).await
}

/// `GET {BASE}/organizations`: the main site's organizations, searched.
async fn organizations_page(
	Extension(admin): Extension<Admin>,
	me: Option<SignedIn>,
	headers: HeaderMap,
) -> Response {
	let here = format!("{BASE}/organizations");

	show(&admin, me, &headers, Screen::Organizations, &here).await
}

/// `GET {BASE}/organizations/{id}`: one organization.
async fn organization_page(
	Extension(admin): Extension<Admin>,
	me: Option<SignedIn>,
	headers: HeaderMap,
	Path(id): Path<String>,
) -> Response {
	let Ok(organization) = leptoskit_db::Id::<leptoskit_auth::Organization>::parse(&id) else {
		return server::not_found();
	};
	let id = organization.to_string();
	let here = format!("{BASE}/organizations/{id}");

	show(&admin, me, &headers, Screen::Organization(id), &here).await
}

/// `GET` or `POST {BASE}/api/operator/{path}`: the main site's
/// `/auth/operator/{path}`, called as the signed-in admin with their own
/// access token, and its answer passed back as it came.
///
/// Only an admin may, a change only from the admin's own pages and with a
/// sign-in from the last five minutes, and only to a path of plain
/// segments. When the main site wants a fresh sign-in, or the admin holds
/// no token that works, the answer is `reauthenticate`, which the screens
/// meet by sending the person to sign in again at the main site. A link to
/// sign in as someone must be the main site's own.
async fn pass_on(
	Extension(admin): Extension<Admin>,
	me: Option<SignedIn>,
	method: Method,
	headers: HeaderMap,
	Path(path): Path<String>,
	RawQuery(query): RawQuery,
	body: Bytes,
) -> Response {
	let me = match server::api_gate(&admin, me).await {
		Ok((me, _)) => me,
		Err(response) => return response,
	};

	let inner = admin.inner();

	if !inner.main_site.operate {
		return server::problem(
			StatusCode::FORBIDDEN,
			"not_configured",
			"The admin doesn't ask the main site for `operate`, so it can't reach its accounts.",
		);
	}

	if !plain_path(&path) || query.as_deref().is_some_and(|query| !plain_query(query)) {
		return server::problem(
			StatusCode::NOT_FOUND,
			"not_found",
			"The main site has no such operator route.",
		);
	}

	let change = method == Method::POST;

	if change {
		if !crate::fresh::from_the_admin(&headers, &inner.origin) {
			return server::problem(
				StatusCode::FORBIDDEN,
				"forbidden",
				"A change can only come from the admin's own pages.",
			);
		}

		if !admin.signed_in_within(&me, crate::FRESH_SIGN_IN) {
			return sign_in_again();
		}
	}

	if body.len() > LARGEST_BODY {
		return server::problem(
			StatusCode::PAYLOAD_TOO_LARGE,
			"too_large",
			"That's more than the operator routes take.",
		);
	}

	let path_and_query = match query {
		Some(query) => format!("{path}?{query}"),
		None => path.clone(),
	};

	let answer = match send(&admin, &me, change, &path_and_query, &body).await {
		Ok(answer) => answer,
		Err(response) => return *response,
	};

	let data: Value = serde_json::from_slice(&answer.body).unwrap_or(Value::Null);

	if answer.status == 401
		|| matches!(
			data["error"].as_str(),
			Some("reauthenticate" | "step_up_required" | "signed_out")
		) {
		return sign_in_again();
	}

	let succeeded = (200..300).contains(&answer.status);

	if succeeded
		&& path.ends_with("/impersonate")
		&& !data["url"]
			.as_str()
			.is_some_and(|url| url.starts_with(&inner.main_site.issuer))
	{
		return server::problem(
			StatusCode::BAD_GATEWAY,
			"main_site",
			"The main site didn't give a link to its own pages. Nothing changed.",
		);
	}

	let status = StatusCode::from_u16(answer.status).unwrap_or(StatusCode::BAD_GATEWAY);
	server::no_store(
		(
			status,
			[(header::CONTENT_TYPE, "application/json")],
			answer.body,
		)
			.into_response(),
	)
}

/// Calls the main site's `/auth/operator/{path_and_query}` as `me`, with
/// their own access token: a `POST` of `body` when `change`, else a `GET`.
/// What it answered, or the admin's own answer when it couldn't ask.
async fn send(
	admin: &Admin,
	me: &SignedIn,
	change: bool,
	path_and_query: &str,
	body: &[u8],
) -> Result<ProviderResponse, Box<Response>> {
	let inner = admin.inner();

	let token = match inner
		.auth
		.provider_access_token(me.account, access::PROVIDER)
		.await
	{
		Ok(Some(token)) => token,

		Ok(None) => return Err(Box::new(sign_in_again())),
		Err(error) => {
			return Err(Box::new(server::problem(
				StatusCode::BAD_GATEWAY,
				"main_site",
				&error.to_string(),
			)));
		}
	};
	let mut sent = vec![
		(
			"authorization".to_owned(),
			format!("Bearer {}", token.access_token),
		),
		("accept".to_owned(), "application/json".to_owned()),
	];

	if !body.is_empty() {
		sent.push(("content-type".to_owned(), "application/json".to_owned()));
	}

	inner
		.main_site_http
		.send(ProviderRequest {
			method: if change { "POST" } else { "GET" },
			url: format!(
				"{}/auth/operator/{path_and_query}",
				inner.main_site.issuer.trim_end_matches('/')
			),
			headers: sent,
			body: (!body.is_empty()).then(|| String::from_utf8_lossy(body).into_owned()),
		})
		.await
		.map_err(|error| {
			Box::new(server::problem(
				StatusCode::BAD_GATEWAY,
				"main_site",
				&format!("The main site didn't answer: {error}"),
			))
		})
}

/// The answer that asks the screens to send the person to sign in again at
/// the main site.
fn sign_in_again() -> Response {
	server::no_store(
		(
			StatusCode::FORBIDDEN,
			axum::Json(json!({
				"error": "reauthenticate",
				"message": "Sign in again at the main site first: changes need a sign-in from \
							the last five minutes.",
			})),
		)
			.into_response(),
	)
}

/// Whether `path` is plain segments of letters, digits, `-` and `_`, as
/// every operator route is: nothing that could climb out of
/// `/auth/operator`.
fn plain_path(path: &str) -> bool {
	!path.is_empty()
		&& path.len() <= 512
		&& path.split('/').all(|segment| {
			!segment.is_empty()
				&& segment
					.bytes()
					.all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
		})
}

/// Whether `query` is a plain query string, as the screens send for a
/// search: printable ASCII, already encoded.
fn plain_query(query: &str) -> bool {
	query.len() <= 1024 && query.bytes().all(|byte| byte.is_ascii_graphic())
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn only_plain_operator_paths_are_passed_on() {
		for path in [
			"accounts",
			"accounts/0193d0e5-7a4c-7000-8000-000000000001/impersonate",
			"organizations/x/setup-link",
			"summary",
		] {
			assert!(plain_path(path), "{path}");
		}

		for path in [
			"",
			"../idp/clients",
			"accounts/../../admin",
			"accounts//x",
			"accounts/x/",
			"accounts/%2e%2e",
			"accounts/x?y",
			"accounts/x y",
		] {
			assert!(!plain_path(path), "{path:?}");
		}

		assert!(plain_query("q=ada%40example.com&before=x"));
		assert!(!plain_query("q=a b"));
		assert!(!plain_query("q=a\r\nx: y"));
	}
}

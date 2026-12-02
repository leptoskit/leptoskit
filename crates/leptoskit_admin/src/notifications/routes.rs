//! The Messaging area's routes. A page checks the person holds an admin
//! role the way every admin page does, then the capability it needs. Only
//! then does the admin call the notifications service, as the app.

use axum::Extension;
use axum::Router;
use axum::extract::Path;
use axum::extract::Query as UrlQuery;
use axum::http::HeaderMap;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::response::Response;
use axum::routing::get;
use leptoskit_admin_pages::model::Page;
use leptoskit_admin_pages::model::notifications::Audiences;
use leptoskit_admin_pages::model::notifications::Notifications;
use leptoskit_admin_pages::model::notifications::Results;
use leptoskit_admin_pages::model::notifications::State;
use leptoskit_admin_pages::model::notifications::Tab;
use leptoskit_admin_pages::workings::Drawer;
use leptoskit_auth::SignedIn;
use serde::Deserialize;

use super::Connection;
use super::Failure;
use super::audiences;
use super::client::Found;
use super::list;
use super::results;
use crate::Admin;
use crate::BASE;
use crate::NotificationCapability;
use crate::learn;
use crate::server;

pub(crate) fn router() -> Router {
	let at = |path: &str| format!("{BASE}{path}");

	Router::new()
		.route(&at("/notifications"), get(notifications))
		.route(&at("/notifications/campaigns/{id}"), get(campaign))
		.route(&at("/notifications/sends/{key}"), get(send))
		.route(&at("/notifications/audiences"), get(audiences_page))
}

/// The person, once they hold an admin role and may read notifications,
/// or the response that turns them away before the service is asked.
#[expect(
	clippy::result_large_err,
	reason = "the error is the response sent instead, once per request; boxing it buys nothing"
)]
pub(crate) async fn reader(
	admin: &Admin,
	me: Option<SignedIn>,
	headers: &HeaderMap,
) -> Result<server::Gate, Response> {
	let gate = server::gate(admin, me, headers).await?;

	if !admin.may(&gate.roles, NotificationCapability::Read) {
		return Err((
			StatusCode::FORBIDDEN,
			"Your account can't see notifications in this admin. The main site gives the roles \
			 that can.",
		)
			.into_response());
	}

	Ok(gate)
}

/// What a page shows from the service's answer.
fn state<T>(read: Result<Found<T>, Failure>) -> State<T> {
	match read {
		Ok(Found::Here(value)) => State::Connected(Box::new(value)),
		Ok(Found::Missing(message)) => State::Missing(message),
		Err(failure) => State::Unreachable(failure.0),
	}
}

/// Renders `page` in the shell, with `status` when it isn't 200.
pub(crate) async fn render(
	admin: &Admin,
	gate: &server::Gate,
	headers: &HeaderMap,
	page: Page,
	status: StatusCode,
) -> Response {
	let control = match server::states(admin).await {
		Ok(control) => control,
		Err(error) => {
			return server::failure(&format!("the control service didn't answer: {error}"));
		}
	};
	let facts = server::analytics_facts(admin).await;
	let messaging = server::messaging(admin, gate).await;
	let proof = learn::Proof {
		states: &control,
		now: server::now(),
		facts: facts.as_ref(),
		preferences: &gate.preferences,
		simulated: admin.inner().simulated_infrastructure,
		notifications: &messaging,
	};
	let mut response = server::render_page(admin, gate, headers, &proof, page, None).await;

	if response.status() == StatusCode::OK {
		*response.status_mut() = status;
	}

	response
}

/// The status a page's state answers with.
fn status_of<T>(state: &State<T>) -> StatusCode {
	match state {
		State::Missing(_) => StatusCode::NOT_FOUND,
		_ => StatusCode::OK,
	}
}

/// The list's address: which tab, and which page of it.
#[derive(Debug, Default, Deserialize)]
struct ListParams {
	#[serde(default)]
	tab: Option<String>,
	#[serde(default)]
	after: Option<String>,
}

/// `GET {BASE}/notifications`: the four figures over the send list, on
/// the tab `?tab=` names, or why there's nothing to show.
async fn notifications(
	Extension(admin): Extension<Admin>,
	me: Option<SignedIn>,
	headers: HeaderMap,
	UrlQuery(params): UrlQuery<ListParams>,
) -> Response {
	let gate = match reader(&admin, me, &headers).await {
		Ok(gate) => gate,
		Err(response) => return response,
	};
	let tab = params.tab.as_deref().and_then(Tab::from_param);
	let after = params.after.filter(|after| !after.is_empty());
	let state = match connection(&admin) {
		None => State::NotConfigured,
		Some(connection) => {
			state(
				list::list(
					connection,
					chrono::Utc::now(),
					tab,
					after,
					admin.may(&gate.roles, NotificationCapability::Compose),
				)
				.await
				.map(Found::Here),
			)
		}
	};
	let status = status_of(&state);
	let page = Page::Notifications(Box::new(Notifications { state }));

	render(&admin, &gate, &headers, page, status).await
}

fn connection(admin: &Admin) -> Option<&Connection> {
	admin.inner().notifications.as_ref()
}

/// `GET {BASE}/notifications/campaigns/{id}`: a campaign's results.
async fn campaign(
	Extension(admin): Extension<Admin>,
	me: Option<SignedIn>,
	headers: HeaderMap,
	Path(id): Path<String>,
) -> Response {
	let gate = match reader(&admin, me, &headers).await {
		Ok(gate) => gate,
		Err(response) => return response,
	};
	let mut drawers = Vec::new();
	let (title, state) = match (connection(&admin), id.parse::<uuid::Uuid>()) {
		(None, _) => ("Campaign".to_owned(), State::NotConfigured),
		(Some(_), Err(_)) => {
			(
				"Campaign".to_owned(),
				State::Missing(format!("`{id}` isn't a campaign's id.")),
			)
		}
		(Some(connection), Ok(id)) => {
			let (title, mut state, found) =
				titled(results::campaign(connection, id, chrono::Utc::now()).await);
			drawers = found;

			// Who may send may cancel what hasn't been seen yet.
			if !admin.may(&gate.roles, NotificationCapability::Send)
				&& let State::Connected(ledger) = &mut state
			{
				ledger.cancel = None;
			}

			(
				if title.is_empty() {
					"Campaign".to_owned()
				} else {
					title
				},
				state,
			)
		}
	};
	let status = status_of(&state);
	let page = Page::NotificationResults(Box::new(Results {
		title,
		state,
		drawers,
	}));

	render(&admin, &gate, &headers, page, status).await
}

/// `GET {BASE}/notifications/sends/{key}`: the results of a send the
/// app's server made, named by its idempotency key.
async fn send(
	Extension(admin): Extension<Admin>,
	me: Option<SignedIn>,
	headers: HeaderMap,
	Path(key): Path<String>,
) -> Response {
	let gate = match reader(&admin, me, &headers).await {
		Ok(gate) => gate,
		Err(response) => return response,
	};
	let mut drawers = Vec::new();
	let (title, state) = match connection(&admin) {
		None => (key, State::NotConfigured),
		Some(connection) => {
			let (title, state, found) =
				titled(results::send(connection, key.clone(), chrono::Utc::now()).await);
			drawers = found;
			(if title.is_empty() { key } else { title }, state)
		}
	};
	let status = status_of(&state);
	let page = Page::NotificationResults(Box::new(Results {
		title,
		state,
		drawers,
	}));

	render(&admin, &gate, &headers, page, status).await
}

/// A results page's title and state from what the service answered.
fn titled<T>(
	read: Result<Found<(String, T, Vec<Drawer>)>, Failure>,
) -> (String, State<T>, Vec<Drawer>) {
	match read {
		Ok(Found::Here((title, ledger, drawers))) => {
			(title, State::Connected(Box::new(ledger)), drawers)
		}
		Ok(Found::Missing(message)) => (String::new(), State::Missing(message), Vec::new()),
		Err(failure) => (String::new(), State::Unreachable(failure.0), Vec::new()),
	}
}

/// `GET {BASE}/notifications/audiences`: what an audience is built from.
async fn audiences_page(
	Extension(admin): Extension<Admin>,
	me: Option<SignedIn>,
	headers: HeaderMap,
	UrlQuery(cursors): UrlQuery<audiences::Cursors>,
) -> Response {
	let gate = match reader(&admin, me, &headers).await {
		Ok(gate) => gate,
		Err(response) => return response,
	};
	let state = match connection(&admin) {
		None => State::NotConfigured,
		Some(connection) => {
			state(
				audiences::catalogue(
					connection,
					&cursors,
					chrono::Utc::now(),
					admin.may(&gate.roles, NotificationCapability::Compose),
				)
				.await
				.map(Found::Here),
			)
		}
	};
	let status = status_of(&state);
	let page = Page::Audiences(Box::new(Audiences { state }));

	render(&admin, &gate, &headers, page, status).await
}

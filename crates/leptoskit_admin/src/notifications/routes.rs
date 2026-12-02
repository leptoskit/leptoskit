//! The Messaging area's routes. A page checks the person holds an admin
//! role the way every admin page does, then the capability it needs. Only
//! then does the admin call the notifications service, as the app.

use axum::Extension;
use axum::Router;
use axum::http::HeaderMap;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::response::Response;
use axum::routing::get;
use leptoskit_admin_pages::model::Page;
use leptoskit_admin_pages::model::notifications::Notifications;
use leptoskit_admin_pages::model::notifications::State;
use leptoskit_auth::SignedIn;

use crate::Admin;
use crate::BASE;
use crate::NotificationCapability;
use crate::learn;
use crate::server;

pub(crate) fn router() -> Router {
	Router::new().route(&format!("{BASE}/notifications"), get(notifications))
}

/// `GET {BASE}/notifications`: the four figures over the send list, or why
/// there are none.
async fn notifications(
	Extension(admin): Extension<Admin>,
	me: Option<SignedIn>,
	headers: HeaderMap,
) -> Response {
	let gate = match server::gate(&admin, me, &headers).await {
		Ok(gate) => gate,
		Err(response) => return response,
	};

	if !admin.may(&gate.roles, NotificationCapability::Read) {
		return (
			StatusCode::FORBIDDEN,
			"Your account can't see notifications in this admin. The main site gives the roles \
			 that can.",
		)
			.into_response();
	}

	let states = match server::states(&admin).await {
		Ok(states) => states,
		Err(error) => {
			return server::failure(&format!("the control service didn't answer: {error}"));
		}
	};
	let facts = server::analytics_facts(&admin).await;
	let state = match &admin.inner().notifications {
		None => State::NotConfigured,
		Some(connection) => {
			match super::figures(connection, chrono::Utc::now()).await {
				Ok(figures) => State::Connected(Box::new(figures)),
				Err(failure) => State::Unreachable(failure.0),
			}
		}
	};
	let proof = learn::Proof {
		states: &states,
		now: server::now(),
		facts: facts.as_ref(),
		preferences: &gate.preferences,
		simulated: admin.inner().simulated_infrastructure,
	};
	let page = Page::Notifications(Box::new(Notifications { state }));

	server::render_page(&admin, &gate, &headers, &proof, page, None).await
}

//! An app's users, for its project's team: where the console reads and
//! changes an environment's users and organizations.
//!
//! The users stay in the app's own database. The control plane passes each
//! call on to the environment's own `/auth/operator` routes, with a token it
//! signs for that environment, that one operation and the person, which
//! lasts two minutes and works once. The app's auth runs the operation by
//! its own rules and hooks, and its activity names the person, such as
//! "LeptosKit Cloud: ana@acme.com".
//!
//! The routes answer what the app's `/auth/operator` routes answer, so
//! `leptoskit_auth_ui`'s operator screens read them as they are, given
//! [`operator_routes`] as their routes. Before passing a call on, the control
//! plane checks the person's role ([`Permission::ViewUsers`] and the
//! rest), that a change comes from someone who signed in or stepped up within
//! the last five minutes, and that signing in as someone in production
//! comes with a reason ([`ImpersonationReason`]). An API token with the
//! `users` scope reads, and is refused every change with `person_required`.
//! Its own refusals are
//! `leptoskit_auth`'s `ErrorResponse`s too:
//!
//! - `not_shipped`: the environment has no release yet.
//! - `platform_unavailable`: the live release doesn't take the cloud's calls:
//!   it needs `[auth]` and `leptoskit`'s `auth-platform` feature.
//! - `app_unavailable`: the app didn't answer.
//! - `reason_required`, `invalid_reason`: signing in as someone in production
//!   needs a reason, of [`REASON_LENGTH`] characters at most.
//! - `step_up_required`, `reauthenticate`: the person must prove who they are
//!   again first, as `leptoskit_auth` asks.
//!
//! [`Permission::ViewUsers`]: crate::access::Permission::ViewUsers

use serde::Deserialize;
use serde::Serialize;

/// The control plane's route for an environment's users: everything after
/// `operator/` is the app's own route under `/auth/operator/`.
pub const OPERATOR_PATH: &str = "/api/{organization}/{project}/{environment}/operator/{*path}";

/// The longest reason for signing in as someone, in characters, as the
/// app's auth keeps it.
pub const REASON_LENGTH: usize = 200;

/// Where `leptoskit_auth_ui`'s operator screens read the users of the
/// environment `environment` of `project` in `organization`, for their
/// `routes`: `/api/<organization>/<project>/<environment>/operator`.
///
/// ```
/// use leptoskit_cloud::users::operator_routes;
///
/// assert_eq!(
/// 	operator_routes("acme", "notes", "production"),
/// 	"/api/acme/notes/production/operator"
/// );
/// ```
#[must_use]
pub fn operator_routes(organization: &str, project: &str, environment: &str) -> String {
	format!("/api/{organization}/{project}/{environment}/operator")
}

/// The body of `POST …/operator/accounts/<id>/impersonate`: why the person
/// signs in as someone. Production needs one; the app's activity and the
/// cloud's audit log both keep it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImpersonationReason {
	/// In the person's words, [`REASON_LENGTH`] characters at most.
	pub reason: String,
}

//! Preview deployments: the app as a pull request would leave it, at an
//! address of its own, for as long as the pull request is open.
//!
//! A preview is an environment of the kind
//! [`Preview`](crate::projects::EnvironmentKind::Preview), with its own
//! database, and it is deployed to as any other. What is different is who
//! may make and remove one: whatever may deploy the project, so that a
//! pipeline needs no more than a token with the `deploy` scope.

use leptoskit_rpc as rpc;
use schemars::JsonSchema;
use serde::Deserialize;
use serde::Serialize;

use crate::projects::EnvironmentSummary;

/// A preview that can be deployed to.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PreparedPreview {
	pub environment: EnvironmentSummary,
	/// Whether it is new.
	pub created: bool,
	/// The names of the variables and the secrets it was given just now.
	pub copied: Vec<String>,
}

/// Makes a preview environment, or finds the one of that name, and gives it
/// the variables and secrets of another environment that it doesn't have.
/// What is set on the preview itself stays as it is.
///
/// Production can't be copied from: a preview runs code nobody has merged.
///
/// # Arguments
///
/// - `name`: the preview's, such as `pr-42`.
/// - `from`: the environment to take the variables and secrets of, such as
///   `staging`. Without it, the preview has only its own.
///
/// # Errors
///
/// `Conflict` (`not_a_preview`) when the environment `name` is of another
/// kind, and (`too_many_environments`) when the project is full. `Forbidden`
/// (`production`) when `from` is production.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "previews")]
#[rpc::mutation]
pub async fn prepare_preview(
	cx: &rpc::MutationCx,
	organization: String,
	project: String,
	name: String,
	from: Option<String>,
) -> rpc::Result<PreparedPreview> {
	crate::server::previews::prepare(cx, &organization, &project, name, from.as_deref()).await
}

/// Deletes a preview environment, with its database.
///
/// # Errors
///
/// `Conflict` (`not_a_preview`) for an environment of another kind, which
/// `delete_environment` deletes, and (`deployment_in_flight`) while a
/// release is under way.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "previews")]
#[rpc::mutation]
pub async fn remove_preview(
	cx: &rpc::MutationCx,
	organization: String,
	project: String,
	name: String,
) -> rpc::Result<()> {
	crate::server::previews::remove(cx, &organization, &project, &name).await
}

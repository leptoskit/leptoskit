//! Who works on a project, beside those whose role in its organisation
//! reaches every project.
//!
//! Someone in an organisation may have a role on one project too
//! ([`ProjectRole`]), which adds to what their role in the organisation
//! gives them there: the stronger of the two decides ([`crate::access`]).
//! A contributor has nothing but these, so an agency's designer can work
//! on one app of a company's without seeing the others, or who else is in
//! the company.
//!
//! The project's admins say who works on it, the organisation's owners and
//! admins among them. Someone new is invited to the organisation with the
//! projects they're for ([`invite_member`](crate::account::invite_member)).

use leptoskit_db::Timestamp;
use leptoskit_rpc as rpc;
use schemars::JsonSchema;
use serde::Deserialize;
use serde::Serialize;
use uuid::Uuid;

use crate::access::ProjectRole;
use crate::access::Role;

/// The most projects one invitation comes with.
pub const MAX_INVITED_PROJECTS: usize = 50;

/// A role on a project, by the project's slug.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectGrant {
	/// The project's slug.
	pub project: String,
	pub role: ProjectRole,
}

/// Someone who can see a project, and why.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectPerson {
	pub account: Uuid,
	/// Their primary verified address, when they have one.
	pub email: Option<String>,
	/// Their role in the project's organisation.
	pub organization_role: Role,
	/// The role they were given on this project, when they were given one.
	pub given: Option<ProjectRole>,
	/// What they are on it: the stronger of the two.
	pub role: ProjectRole,
}

/// Someone invited to a project's organisation with a role on the project,
/// who hasn't accepted yet.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectInvitation {
	/// The invitation, which `revoke_invitation` takes back.
	pub invitation: Uuid,
	pub email: String,
	/// The role they'll have in the organisation.
	pub organization_role: Role,
	/// The role they'll have on this project.
	pub role: ProjectRole,
	pub expires_at: Timestamp,
}

/// Everyone who can see a project, and everyone invited to it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectPeople {
	/// The strongest role first, then by address.
	pub people: Vec<ProjectPerson>,
	/// The oldest invitation first.
	pub invited: Vec<ProjectInvitation>,
}

/// A role someone was given on one of an organisation's projects.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GivenAccess {
	pub account: Uuid,
	/// Their primary verified address, when they have one.
	pub email: Option<String>,
	/// The project's slug.
	pub project: String,
	pub role: ProjectRole,
	pub given_at: Timestamp,
}

/// Everyone who can see a project, with what they are on it, and those
/// invited to it.
///
/// # Errors
///
/// `NotFound` for a project the caller can't see; `Forbidden` unless they
/// are an admin of it, as its organisation's owners and admins are.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "projects")]
#[rpc::query]
pub async fn project_access(
	cx: &rpc::QueryCx,
	organization: String,
	project: String,
) -> rpc::Result<ProjectPeople> {
	crate::server::project_access::project_access(cx, &organization, &project).await
}

/// Every role given on a project of an organisation's, by project and then
/// the first given first.
///
/// # Errors
///
/// `Forbidden` unless the caller manages the organisation's members.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "projects")]
#[rpc::query]
pub async fn organization_access(
	cx: &rpc::QueryCx,
	organization: String,
) -> rpc::Result<Vec<GivenAccess>> {
	crate::server::project_access::organization_access(cx, &organization).await
}

/// Gives someone in the organisation a role on the project, or changes the
/// one they have.
///
/// # Arguments
///
/// - `person`: their account's ID, or a verified address of theirs.
/// - `role`: what they'll be on this project. It can't be one their role in
///   the organisation gives them already.
///
/// # Errors
///
/// `NotFound` (`member_not_found`) for someone who isn't in the
/// organisation: invite them to it with the project instead. `Conflict`
/// (`already_reaches`) when their role in the organisation gives them as
/// much. `Forbidden` unless the caller is a person who is an admin of the
/// project.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "projects")]
#[rpc::mutation]
pub async fn set_project_access(
	cx: &rpc::MutationCx,
	organization: String,
	project: String,
	person: String,
	role: ProjectRole,
) -> rpc::Result<ProjectPerson> {
	crate::server::project_access::set_project_access(cx, &organization, &project, &person, role)
		.await
}

/// Takes back the role someone was given on the project. What their role in
/// the organisation gives them there stays.
///
/// # Arguments
///
/// - `person`: their account's ID, or a verified address of theirs.
///
/// # Errors
///
/// `NotFound` (`member_not_found`, `access_not_found`) for someone who
/// isn't in the organisation, or has no role of their own on the project.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "projects")]
#[rpc::mutation]
pub async fn remove_project_access(
	cx: &rpc::MutationCx,
	organization: String,
	project: String,
	person: String,
) -> rpc::Result<()> {
	crate::server::project_access::remove_project_access(cx, &organization, &project, &person).await
}

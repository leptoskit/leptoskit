//! The one place an operation learns whether its caller may act: it names
//! an organisation (and maybe a project) by slug and a [`Permission`], and
//! gets back the rows, read again from the database, or an error.
//!
//! The order of the checks is the rule: first whether the caller can *see*
//! the organisation or project at all, which answers "not found" with the
//! same words whether it exists or not, and only then whether they may do
//! this, which answers "forbidden". So nothing outside a tenant learns what
//! is inside it, and a contributor nothing of the projects they weren't
//! given.
//!
//! Every operation starts here, so the rows are read in one statement
//! ([`seen`]), whatever it names.

use leptoskit_auth::Auth;
use leptoskit_auth::AuthError;
use leptoskit_auth::Membership;
use leptoskit_auth::SignedIn;
use leptoskit_db::Context;
use leptoskit_db::Id;
use leptoskit_rpc as rpc;

use super::identity::Caller;
use super::identity::caller;
use super::organizations::Directory;
use super::organizations::Org;
use super::seen;
use super::seen::Seen;
use crate::access::Permission;
use crate::access::ProjectRole;
use crate::access::Role;
use crate::access::who_may;
use crate::access::who_may_on_a_project;
use crate::account::Via;
use crate::tables::Project;

/// What a caller may do in an organisation, after the checks.
#[derive(Clone, Debug)]
pub(crate) struct Access {
	pub(crate) caller: Caller,
	pub(crate) organization: Org,
	/// The person's role, or the role of the person a token acts for, as
	/// it is now.
	pub(crate) role: Role,
	/// Their membership of it.
	pub(crate) membership: Id<Membership>,
	/// What they are on the project the operation names, their role in the
	/// organisation counted in: [`Seen::on_project`]. `None` where it names
	/// none.
	pub(crate) project_role: Option<ProjectRole>,
}

impl Access {
	/// Whether the caller's roles have `permission`, on the project the
	/// operation names when it's about one. An API token may still not:
	/// [`require`](Self::require) also asks its scopes.
	pub(crate) fn role_allows(&self, permission: Permission) -> bool {
		match self.project_role {
			Some(role) if permission.is_project_level() => role.allows(permission),
			_ => self.role.allows(permission),
		}
	}

	/// What the caller is on the project the operation names, or on every
	/// project in the organisation where it names none: at least one who
	/// looks, since they've been let in.
	pub(crate) fn on_project(&self) -> ProjectRole {
		self.project_role
			.or_else(|| self.role.in_projects())
			.unwrap_or(ProjectRole::Viewer)
	}

	/// Why the caller's roles don't have `permission`: by the role they
	/// were given on the project, where that's the one that counts.
	fn role_refusal(&self, permission: Permission) -> String {
		let given = self
			.project_role
			.filter(|role| permission.is_project_level() && self.role.in_projects() != Some(*role));

		match given {
			Some(role) => format!(
				"insufficient_role: you're {} on this project, and only its {} can {}",
				role.in_a_sentence(),
				who_may_on_a_project(permission),
				describe(permission)
			),
			None => format!(
				"insufficient_role: you're {} in `{}`, and only {} can {}",
				self.role.in_a_sentence(),
				self.organization.slug,
				who_may(permission),
				describe(permission)
			),
		}
	}

	/// Where to find the people a refusal sends the caller to, after their
	/// roles: ` (`lk cloud org members acme` lists them)`. Nothing for
	/// someone who can't see who is in the organisation.
	pub(crate) fn where_members_are(&self) -> String {
		if !self.role.allows(Permission::ViewMembers) {
			return String::new();
		}

		format!(
			" (`lk cloud org members {}` lists them)",
			self.organization.slug
		)
	}

	/// `Forbidden` unless the caller has `permission`: a person for what
	/// only a person may do, then by role and, for a token, by scope and
	/// project binding; saying why.
	pub(crate) fn require(&self, permission: Permission) -> rpc::Result<()> {
		if self.caller.token().is_some() && permission.requires_person() {
			return Err(person_required(describe(permission)));
		}

		if !self.role_allows(permission) {
			return Err(rpc::Error::forbidden(self.role_refusal(permission)));
		}

		if let Some(token) = self.caller.token() {
			if !token.scopes.iter().any(|scope| scope.allows(permission)) {
				return Err(rpc::Error::forbidden(format!(
					"insufficient_scope: this token's scopes don't let it {}",
					describe(permission)
				)));
			}

			if token.project.is_some() && !permission.reaches_project_tokens() {
				return Err(rpc::Error::forbidden(format!(
					"project_token: a token bound to one project can't {}",
					describe(permission)
				)));
			}

			if token.environment.is_some() && !permission.reaches_environment_tokens() {
				return Err(rpc::Error::forbidden(format!(
					"environment_token: a token bound to one environment can't {}",
					describe(permission)
				)));
			}
		}

		Ok(())
	}

	/// `Forbidden` unless the caller may give `role` to someone, or take it
	/// away: [`Role::may_give`], checked as [`require`](Self::require)
	/// checks a permission, so a token is refused for being one.
	pub(crate) fn require_to_give(&self, role: Role) -> rpc::Result<()> {
		self.require(Permission::ManageMembers)?;

		if role == Role::Owner {
			self.require(Permission::ManageOwners)?;
		}

		Ok(())
	}
}

/// The `Forbidden` an API token gets for what only a person may do.
pub(crate) fn person_required(what: &str) -> rpc::Error {
	rpc::Error::forbidden(format!(
		"person_required: only a person, signed in or through the CLI, can {what}; an API token \
		 can't"
	))
}

/// The organisation `slug` names, if the caller can see it, with `permission`
/// checked.
///
/// # Errors
///
/// `Unauthorized` for an anonymous caller; `NotFound` for an organisation
/// they can't see; `Forbidden` when they may not do this.
pub(crate) async fn organization(
	db: &impl Directory,
	context: &Context,
	slug: &str,
	permission: Permission,
) -> rpc::Result<Access> {
	let access = visible_organization(db, context, slug).await?;
	access.require(permission)?;
	Ok(access)
}

/// The project `project` in the organisation `organization`, if the caller
/// can see both, with `permission` checked.
///
/// # Errors
///
/// As [`organization`], and `NotFound` for a project they can't see, which
/// includes every other project for a project-bound token.
pub(crate) async fn project(
	db: &impl Directory,
	context: &Context,
	organization: &str,
	project: &str,
	permission: Permission,
) -> rpc::Result<(Access, Project)> {
	let (mut access, seen) = see(db, context, organization, Some(project)).await?;
	let not_found = || {
		rpc::Error::not_found(format!(
			"project_not_found: there is no project `{project}` in `{organization}` that you can \
			 see"
		))
	};
	// A project they have no role on reads as one that isn't there.
	access.project_role = seen.on_project();
	let row = seen
		.project
		.filter(|_| access.project_role.is_some())
		.ok_or_else(not_found)?;

	if access
		.caller
		.token()
		.and_then(|token| token.project)
		.is_some_and(|bound| bound != row.id)
	{
		return Err(not_found());
	}

	access.require(permission)?;
	Ok((access, row))
}

/// The organisation `slug` names, if the caller is in it or it's their
/// token's, with the caller's current role. Nothing about permissions yet.
pub(crate) async fn visible_organization(
	db: &impl Directory,
	context: &Context,
	slug: &str,
) -> rpc::Result<Access> {
	Ok(see(db, context, slug, None).await?.0)
}

/// The organisation `slug` names, as [`visible_organization`], with what
/// was read of `project` in it.
async fn see(
	db: &impl Directory,
	context: &Context,
	slug: &str,
	project: Option<&str>,
) -> rpc::Result<(Access, Seen)> {
	let caller = caller(context)?.clone();
	let not_found = || {
		rpc::Error::not_found(format!(
			"organization_not_found: there is no organisation `{slug}` that you can see"
		))
	};
	let seen = seen::organization(db, caller.account(), slug, project)
		.await?
		.ok_or_else(not_found)?;

	if let Some(token) = caller.token()
		&& token.organization != seen.organization.id
	{
		return Err(not_found());
	}

	if seen.organization.asks_sign_in && caller.via() == Via::Web {
		signed_in_as_asked(context, &seen.organization).await?;
	}

	let access = Access {
		caller,
		organization: seen.organization.clone(),
		role: seen.role,
		membership: seen.membership,
		project_role: None,
	};
	Ok((access, seen))
}

/// `Forbidden` while the caller's session hasn't signed in as `organization`'s
/// sign-in policy asks, saying what it asks: its single sign-on, a second
/// step, or signing in again. Only a session on the web is held to it; the
/// CLI and API tokens act for the person as they were let in.
async fn signed_in_as_asked(context: &Context, organization: &Org) -> rpc::Result<()> {
	let (Some(me), Some(auth)) = (context.get::<SignedIn>(), context.get::<Auth>()) else {
		return Ok(());
	};

	match auth.organization_needs(me, organization.id).await {
		Ok(None) => Ok(()),
		Ok(Some(need)) => Err(rpc::Error::forbidden(format!(
			"organization_policy: {need}"
		))),
		// A membership that ended since it was read.
		Err(AuthError::NotFound) => Err(rpc::Error::not_found(format!(
			"organization_not_found: there is no organisation `{}` that you can see",
			organization.slug
		))),
		Err(error) => Err(super::account::auth_error(error)),
	}
}

/// What a permission lets someone do, for errors.
fn describe(permission: Permission) -> &'static str {
	match permission {
		Permission::ViewOrganization => "see this organisation",
		Permission::ViewMembers => "see who is in it",
		Permission::ViewProjects => "see its projects",
		Permission::ManageMembers => "manage its members or invitations",
		Permission::ManageOwners => "give, change, or take away the owner role, or rename it",
		Permission::ManageCollection => "change crash reporting and usage analytics",
		Permission::ManageTokens => "manage its API tokens",
		Permission::ManageSharedKeys => "manage the keys its projects share",
		Permission::CreateProject => "create projects",
		Permission::TransferProject => "transfer projects to another organisation",
		Permission::ManageProjectAccess => "say who works on a project",
		Permission::ManageEnvironments => "create or change environments",
		Permission::DeleteProject => "delete projects",
		Permission::DeleteEnvironment => "delete environments",
		Permission::Deploy => "upload, deploy, cancel, or roll back",
		Permission::Publish => "publish to app and extension stores",
		Permission::ManageConfig => "set or remove variables and secrets",
		Permission::ViewBilling => "see its usage and what it costs",
		Permission::ManageBilling => "change its spend cap, its subscription and how it pays",
		Permission::ManageCryptoBilling => "manage its Solana subscriptions",
		Permission::ViewUsers => "see an app's users",
		Permission::ManageUsers => "help an app's users outside production",
		Permission::ManageProductionUsers => "help an app's users in production",
		Permission::DeleteUsers => "delete an app's users or organizations",
		Permission::ManageTestMcp => "configure Test & Seeding MCP outside production",
		Permission::ManageProductionTestMcp => "configure Test & Seeding MCP in production",
		Permission::UseTestMcp => "use Test & Seeding MCP outside production",
		Permission::UseProductionTestMcp => "use Test & Seeding MCP in production",
		Permission::CmsRead => "read CMS content and schemas",
		Permission::CmsDraft => "edit CMS drafts and mint previews",
		Permission::CmsPublish => "publish, schedule, or roll back CMS content",
		Permission::CmsManage => "manage CMS spaces, schemas, and redirects",
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_roles_that_may_are_listed_from_the_rule() {
		assert_eq!(
			who_may(Permission::ManageEnvironments),
			"owners, admins and developers"
		);
		assert_eq!(
			who_may(Permission::ManageBilling),
			"owners and billing members"
		);
		assert_eq!(who_may(Permission::ManageOwners), "owners");
		assert_eq!(Role::in_a_sentence(Role::Admin), "an admin");
		assert_eq!(Role::in_a_sentence(Role::Billing), "a billing member");
	}
}

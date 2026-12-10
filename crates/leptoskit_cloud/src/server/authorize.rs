//! The one place an operation learns whether its caller may act: it names
//! an organisation (and maybe a project) by slug and a [`Permission`], and
//! gets back the rows, read again from the database, or an error.
//!
//! The order of the checks is the rule: first whether the caller can *see*
//! the organisation or project at all, which answers "not found" with the
//! same words whether it exists or not, and only then whether they may do
//! this, which answers "forbidden". So nothing outside a tenant learns what
//! is inside it.

use leptoskit_auth::Auth;
use leptoskit_auth::AuthError;
use leptoskit_auth::SignedIn;
use leptoskit_db::Context;
use leptoskit_rpc as rpc;

use super::identity::Caller;
use super::identity::caller;
use super::organizations::Directory;
use super::organizations::Org;
use super::organizations::membership_of;
use crate::access::Permission;
use crate::access::Role;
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
}

impl Access {
	/// `Forbidden` unless the caller has `permission`: a person for what
	/// only a person may do, then by role and, for a token, by scope and
	/// project binding; saying why.
	pub(crate) fn require(&self, permission: Permission) -> rpc::Result<()> {
		if self.caller.token().is_some() && permission.requires_person() {
			return Err(person_required(describe(permission)));
		}

		if !self.role.allows(permission) {
			return Err(rpc::Error::forbidden(format!(
				"insufficient_role: you're {} in `{}`, and only {} can {}",
				role_words(self.role),
				self.organization.slug,
				who_may(permission),
				describe(permission)
			)));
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
	let access = visible_organization(db, context, organization).await?;
	let not_found = || {
		rpc::Error::not_found(format!(
			"project_not_found: there is no project `{project}` in `{organization}` that you can \
			 see"
		))
	};
	let organization_id = access.organization.id;
	let row = Project::query()
		.filter(|row| row.organization_id.eq(organization_id) & row.slug.eq(project))
		.first(db)
		.await?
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
	let caller = caller(context)?.clone();
	let not_found = || {
		rpc::Error::not_found(format!(
			"organization_not_found: there is no organisation `{slug}` that you can see"
		))
	};
	let organization = Org::by_slug(db, slug).await?.ok_or_else(not_found)?;

	if let Some(token) = caller.token()
		&& token.organization != organization.id
	{
		return Err(not_found());
	}

	let (_, role) = membership_of(db, organization.id, caller.account())
		.await?
		.ok_or_else(not_found)?;

	if organization.asks_sign_in && caller.via() == Via::Web {
		signed_in_as_asked(context, &organization).await?;
	}

	Ok(Access {
		caller,
		organization,
		role,
	})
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
/// A role, as a sentence names it: "a viewer", "an admin", the console's
/// words for it.
fn role_words(role: Role) -> &'static str {
	match role {
		Role::Owner => "an owner",
		Role::Admin => "an admin",
		Role::Developer => "a developer",
		Role::Billing => "a billing member",
		Role::Viewer => "a viewer",
	}
}

/// The roles that [`Role::allows`] `permission`, as a sentence lists them.
fn who_may(permission: Permission) -> String {
	let plural = |role: Role| match role {
		Role::Owner => "owners",
		Role::Admin => "admins",
		Role::Developer => "developers",
		Role::Billing => "billing members",
		Role::Viewer => "viewers",
	};
	let roles: Vec<&str> = Role::ALL
		.into_iter()
		.filter(|role| role.allows(permission))
		.map(plural)
		.collect();

	match roles.as_slice() {
		[] => "no one".to_owned(),
		[one] => (*one).to_owned(),
		[rest @ .., last] => format!("{} and {last}", rest.join(", ")),
	}
}

fn describe(permission: Permission) -> &'static str {
	match permission {
		Permission::ViewOrganization => "see this organisation",
		Permission::ViewProjects => "see its projects",
		Permission::ManageMembers => "manage its members or invitations",
		Permission::ManageOwners => "give, change, or take away the owner role, or rename it",
		Permission::ManageTokens => "manage its API tokens",
		Permission::CreateProject => "create projects",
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
		assert_eq!(who_may(Permission::ManageBilling), "owners and billing members");
		assert_eq!(who_may(Permission::ManageOwners), "owners");
		assert_eq!(role_words(Role::Admin), "an admin");
		assert_eq!(role_words(Role::Billing), "a billing member");
	}
}

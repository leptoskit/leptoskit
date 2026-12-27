//! The bodies of [`crate::project_access`]'s operations, and the projects
//! an invitation comes with.

use std::collections::HashMap;

use leptoskit_auth::Account;
use leptoskit_auth::EmailAddress;
use leptoskit_auth::Invitation;
use leptoskit_auth::Membership;
use leptoskit_db::Id;
use leptoskit_db::Tx;
use leptoskit_rpc as rpc;
use uuid::Uuid;

use super::account::normalize_email;
use super::audit;
use super::audit::Actor;
use super::authorize;
use super::authorize::Access;
use super::identity::client;
use super::organizations::Directory;
use super::organizations::members_of;
use super::organizations::membership_of;
use super::services;
use crate::access::Permission;
use crate::access::ProjectRole;
use crate::access::Role;
use crate::project_access::GivenAccess;
use crate::project_access::MAX_INVITED_PROJECTS;
use crate::project_access::ProjectGrant;
use crate::project_access::ProjectInvitation;
use crate::project_access::ProjectPeople;
use crate::project_access::ProjectPerson;
use crate::tables::InvitationProject;
use crate::tables::NewInvitationProject;
use crate::tables::NewProjectAccess;
use crate::tables::Project;
use crate::tables::ProjectAccess;

pub(crate) async fn project_access(
	cx: &rpc::QueryCx,
	organization: &str,
	project: &str,
) -> rpc::Result<ProjectPeople> {
	let (access, project) = authorize::project(
		cx.db(),
		cx.context(),
		organization,
		project,
		Permission::ManageProjectAccess,
	)
	.await?;
	let project_id = project.id;
	let given: HashMap<Id<Membership>, ProjectRole> = ProjectAccess::query()
		.filter(|row| row.project_id.eq(project_id))
		.all(cx.db())
		.await?
		.into_iter()
		.map(|row| (row.membership_id, row.role))
		.collect();
	let there: Vec<(Id<Account>, Role, Option<ProjectRole>, ProjectRole)> =
		members_of(cx.db(), access.organization.id)
			.await?
			.into_iter()
			.filter_map(|(member, role)| {
				let given = given.get(&member.id).copied();
				let on_it = ProjectRole::stronger(role.in_projects(), given)?;
				Some((member.account_id, role, given, on_it))
			})
			.collect();
	let mut emails = super::primary_emails(
		services(cx.context())?.db(),
		there.iter().map(|(account, ..)| *account),
	)
	.await?;
	let mut people: Vec<ProjectPerson> = there
		.into_iter()
		.map(|(account, organization_role, given, role)| ProjectPerson {
			account: account.uuid(),
			email: emails.remove(&account),
			organization_role,
			given,
			role,
		})
		.collect();
	people.sort_by(|one, other| {
		(one.role, &one.email, one.account).cmp(&(other.role, &other.email, other.account))
	});

	Ok(ProjectPeople {
		people,
		invited: invited_to(cx.db(), project_id).await?,
	})
}

/// The open invitations that come with a role on `project`.
async fn invited_to(
	db: &impl Directory,
	project: Id<Project>,
) -> rpc::Result<Vec<ProjectInvitation>> {
	let roles: HashMap<Id<Invitation>, ProjectRole> = InvitationProject::query()
		.filter(|row| row.project_id.eq(project))
		.all(db)
		.await?
		.into_iter()
		.map(|row| (row.invitation_id, row.role))
		.collect();

	if roles.is_empty() {
		return Ok(Vec::new());
	}

	let now = leptoskit_db::now();
	let open = Invitation::query()
		.filter(|row| {
			row.id.in_list(roles.keys().copied().collect::<Vec<_>>())
				& row.closed_at.is_null()
				& row.expires_at.gt(now)
		})
		.order_by(|row| row.created_at.asc())
		.all(&db.directory()?)
		.await?;
	Ok(open
		.into_iter()
		.filter_map(|invitation| {
			Some(ProjectInvitation {
				invitation: invitation.id.uuid(),
				email: invitation.email.to_string(),
				organization_role: Role::from_auth_name(&invitation.role),
				role: *roles.get(&invitation.id)?,
				expires_at: invitation.expires_at,
			})
		})
		.collect())
}

pub(crate) async fn organization_access(
	cx: &rpc::QueryCx,
	organization: &str,
) -> rpc::Result<Vec<GivenAccess>> {
	let access = authorize::organization(
		cx.db(),
		cx.context(),
		organization,
		Permission::ManageMembers,
	)
	.await?;
	let given = super::seen::access_in(cx.db(), access.organization.id).await?;
	let emails = super::primary_emails(
		services(cx.context())?.db(),
		given.iter().map(|given| given.account),
	)
	.await?;
	Ok(given
		.into_iter()
		.map(|given| GivenAccess {
			email: emails.get(&given.account).cloned(),
			account: given.account.uuid(),
			project: given.project,
			role: given.access.role,
			given_at: given.access.created_at,
		})
		.collect())
}

/// The member of `access`'s organisation whom `person` names, by their
/// account's ID or a verified address of theirs, or `NotFound`: which says
/// how to invite them with `giving`, the role they were to have.
async fn member_named(
	tx: &Tx,
	access: &Access,
	project: &Project,
	person: &str,
	giving: Option<ProjectRole>,
) -> rpc::Result<(Membership, Role)> {
	let organization = &access.organization.slug;

	if let Ok(account) = Uuid::parse_str(person.trim()) {
		return membership_of(tx, access.organization.id, Id::from_uuid(account))
			.await?
			.ok_or_else(|| {
				rpc::Error::not_found(format!(
					"member_not_found: {account} isn't in `{organization}`"
				))
			});
	}

	let address = normalize_email(person)?;
	let account = EmailAddress::query()
		.filter(|row| row.address.eq(&address) & row.verified_at.is_not_null())
		.first(&tx.directory()?)
		.await?
		.map(|row| row.account_id);

	let member = match account {
		Some(account) => membership_of(tx, access.organization.id, account).await?,
		None => None,
	};

	// Whether the address has an account at all isn't said.
	member.ok_or_else(|| {
		let invite = giving.map_or_else(String::new, |role| {
			format!(
				"; an owner or admin of `{organization}` can invite them to it with `lk cloud org \
				 invite {organization} <email> --role contributor --on {}:{role}`",
				project.slug
			)
		});
		rpc::Error::not_found(format!(
			"member_not_found: nobody in `{organization}` has that address{invite}"
		))
	})
}

pub(crate) async fn set_project_access(
	cx: &rpc::MutationCx,
	organization: &str,
	project: &str,
	person: &str,
	role: ProjectRole,
) -> rpc::Result<ProjectPerson> {
	let (access, project) = authorize::project(
		cx.tx(),
		cx.context(),
		organization,
		project,
		Permission::ManageProjectAccess,
	)
	.await?;
	let (member, organization_role) =
		member_named(cx.tx(), &access, &project, person, Some(role)).await?;

	if let Some(everywhere) = organization_role
		.in_projects()
		.filter(|everywhere| everywhere.covers(role))
	{
		return Err(rpc::Error::conflict(already_reaches(
			organization,
			organization_role,
			everywhere,
			role,
		)));
	}

	let (membership_id, project_id) = (member.id, project.id);
	let had = ProjectAccess::query()
		.filter(|row| row.membership_id.eq(membership_id) & row.project_id.eq(project_id))
		.first(cx.tx())
		.await?;

	let changed = match had {
		Some(had) if had.role == role => None,
		Some(mut had) => {
			let before = had.role;
			had.role = role;
			had.granted_by = access.caller.account();
			had.save(cx.tx()).await?;
			Some(format!("{} {before} -> {role}", member.account_id))
		}
		None => {
			NewProjectAccess {
				membership_id,
				project_id,
				role,
				granted_by: access.caller.account(),
			}
			.insert(cx.tx())
			.await
			// Two people giving it at once: the second changes the first's.
			.map_err(super::retry_conflict)?;
			Some(format!("{} as {role}", member.account_id))
		}
	};

	if let Some(changed) = changed {
		audit::record(
			cx.tx(),
			&Actor::from(&access.caller),
			"project_access.set",
			Some(access.organization.id),
			Some(project_id),
			Some(changed),
			&client(cx.context()),
		)
		.await?;
	}

	let directory = cx.tx().directory()?;
	Ok(ProjectPerson {
		account: member.account_id.uuid(),
		email: super::primary_email(&directory, member.account_id).await?,
		organization_role,
		given: Some(role),
		role,
	})
}

/// Why someone isn't given `role` on a project: `organization_role` makes
/// them `everywhere` on every one.
fn already_reaches(
	organization: &str,
	organization_role: Role,
	everywhere: ProjectRole,
	role: ProjectRole,
) -> String {
	let already = if everywhere == role {
		format!("already {} on every project", everywhere.in_a_sentence())
	} else {
		format!(
			"{} on every project already, which is more than {}",
			everywhere.in_a_sentence(),
			role.in_a_sentence()
		)
	};

	format!(
		"already_reaches: {} in `{organization}` is {already}; make them a contributor there for \
		 their role on each project to decide",
		organization_role.in_a_sentence()
	)
}

pub(crate) async fn remove_project_access(
	cx: &rpc::MutationCx,
	organization: &str,
	project: &str,
	person: &str,
) -> rpc::Result<()> {
	let (access, project) = authorize::project(
		cx.tx(),
		cx.context(),
		organization,
		project,
		Permission::ManageProjectAccess,
	)
	.await?;
	let (member, organization_role) =
		member_named(cx.tx(), &access, &project, person, None).await?;
	let (membership_id, project_id) = (member.id, project.id);
	let removed = ProjectAccess::query()
		.filter(|row| row.membership_id.eq(membership_id) & row.project_id.eq(project_id))
		.delete(cx.tx())
		.await?;

	if removed == 0 {
		return Err(rpc::Error::not_found(
			match organization_role.in_projects() {
				Some(role) => format!(
					"access_not_found: they have no role of their own on `{}`; as {} in \
				 `{organization}` they're {} on every project",
					project.slug,
					organization_role.in_a_sentence(),
					role.in_a_sentence()
				),
				None => format!("access_not_found: they have no role on `{}`", project.slug),
			},
		));
	}

	audit::record(
		cx.tx(),
		&Actor::from(&access.caller),
		"project_access.remove",
		Some(access.organization.id),
		Some(project_id),
		Some(member.account_id.to_string()),
		&client(cx.context()),
	)
	.await?;
	Ok(())
}

/// The projects of `access`'s organisation that an invitation to it as
/// `role` names in `grants`, each with the role to give on it.
///
/// # Errors
///
/// `Invalid` for too many, or one named twice; `NotFound` for a project
/// the organisation doesn't have; `Conflict` (`already_reaches`) for a role
/// that `role` gives on every project.
pub(super) async fn projects_to_invite(
	tx: &Tx,
	access: &Access,
	role: Role,
	grants: &[ProjectGrant],
) -> rpc::Result<Vec<(Id<Project>, ProjectRole)>> {
	if grants.is_empty() {
		return Ok(Vec::new());
	}

	if grants.len() > MAX_INVITED_PROJECTS {
		return Err(rpc::Error::invalid(format!(
			"too_many_projects: an invitation comes with at most {MAX_INVITED_PROJECTS} projects; \
			 give the rest once they're in"
		)));
	}

	let organization = &access.organization;
	let organization_id = organization.id;
	let slugs: Vec<String> = grants.iter().map(|grant| grant.project.clone()).collect();
	let mut found: HashMap<String, Id<Project>> = Project::query()
		.filter(|row| row.organization_id.eq(organization_id) & row.slug.in_list(slugs))
		.all(tx)
		.await?
		.into_iter()
		.map(|project| (project.slug, project.id))
		.collect();
	let mut projects = Vec::with_capacity(grants.len());

	for (index, grant) in grants.iter().enumerate() {
		if grants[..index]
			.iter()
			.any(|earlier| earlier.project == grant.project)
		{
			return Err(rpc::Error::invalid(format!(
				"project_repeated: `{}` is named twice; give one role on it",
				super::shown(&grant.project)
			)));
		}

		if let Some(everywhere) = role
			.in_projects()
			.filter(|everywhere| everywhere.covers(grant.role))
		{
			return Err(rpc::Error::conflict(already_reaches(
				&organization.slug,
				role,
				everywhere,
				grant.role,
			)));
		}

		let id = found.remove(&grant.project).ok_or_else(|| {
			rpc::Error::not_found(format!(
				"project_not_found: there is no project `{}` in `{}`",
				super::shown(&grant.project),
				organization.slug
			))
		})?;
		projects.push((id, grant.role));
	}

	Ok(projects)
}

/// `grants` as a sentence says them, the first `most` by name:
/// "web (developer), blog (viewer) and 3 more". `None` when there are none.
pub(super) fn listed(grants: &[ProjectGrant], most: usize) -> Option<String> {
	if grants.is_empty() {
		return None;
	}

	let named: Vec<String> = grants
		.iter()
		.take(most)
		.map(|grant| format!("{} ({})", grant.project, grant.role))
		.collect();
	let more = grants.len().saturating_sub(most);
	let rest = if more > 0 {
		format!(" and {more} more")
	} else {
		String::new()
	};

	Some(format!("{}{rest}", named.join(", ")))
}

/// Keeps the projects `invitation` comes with.
pub(super) async fn invite_to(
	tx: &Tx,
	invitation: Id<Invitation>,
	projects: &[(Id<Project>, ProjectRole)],
) -> rpc::Result<()> {
	for &(project_id, role) in projects {
		NewInvitationProject {
			invitation_id: invitation,
			project_id,
			role,
		}
		.insert(tx)
		.await?;
	}

	Ok(())
}

/// Gives `membership` the role on each project that `invitation`, which its
/// holder has just accepted, came with, sent by `invited_by`. Someone in
/// the organisation already keeps a stronger role they had on one.
///
/// # Errors
///
/// When the database fails.
pub(super) async fn accept(
	tx: &Tx,
	invitation: Id<Invitation>,
	membership: Id<Membership>,
	invited_by: Id<Account>,
) -> leptoskit_db::Result<()> {
	let offered = InvitationProject::query()
		.filter(|row| row.invitation_id.eq(invitation))
		.all(tx)
		.await?;
	give(
		tx,
		membership,
		offered
			.into_iter()
			.map(|row| (row.project_id, row.role, invited_by)),
	)
	.await
}

/// Moves what the membership `from` was given to `to`, another of the same
/// organisation's, whose own stronger roles stand.
///
/// # Errors
///
/// When the database fails.
pub(super) async fn hand_over(
	tx: &Tx,
	from: Id<Membership>,
	to: Id<Membership>,
) -> leptoskit_db::Result<()> {
	let given = ProjectAccess::query()
		.filter(|row| row.membership_id.eq(from))
		.all(tx)
		.await?;
	give(
		tx,
		to,
		given
			.into_iter()
			.map(|row| (row.project_id, row.role, row.granted_by)),
	)
	.await
}

/// Gives `membership` each project's role, given by someone, unless it has
/// one that covers it.
async fn give(
	tx: &Tx,
	membership: Id<Membership>,
	roles: impl ExactSizeIterator<Item = (Id<Project>, ProjectRole, Id<Account>)>,
) -> leptoskit_db::Result<()> {
	if roles.len() == 0 {
		return Ok(());
	}

	let mut had: HashMap<Id<Project>, ProjectAccess> = ProjectAccess::query()
		.filter(|row| row.membership_id.eq(membership))
		.all(tx)
		.await?
		.into_iter()
		.map(|row| (row.project_id, row))
		.collect();

	for (project_id, role, granted_by) in roles {
		match had.remove(&project_id) {
			Some(had) if had.role.covers(role) => {}
			Some(mut had) => {
				had.role = role;
				had.granted_by = granted_by;
				had.save(tx).await?;
			}
			None => {
				NewProjectAccess {
					membership_id: membership,
					project_id,
					role,
					granted_by,
				}
				.insert(tx)
				.await?;
			}
		}
	}

	Ok(())
}

/// The projects each of `invitations` comes with, by slug.
pub(super) async fn projects_of(
	db: &impl leptoskit_db::Read,
	invitations: Vec<Id<Invitation>>,
) -> leptoskit_db::Result<HashMap<Id<Invitation>, Vec<ProjectGrant>>> {
	if invitations.is_empty() {
		return Ok(HashMap::new());
	}

	let rows = InvitationProject::query()
		.filter(|row| row.invitation_id.in_list(invitations))
		.all(db)
		.await?;

	if rows.is_empty() {
		return Ok(HashMap::new());
	}

	let slugs: HashMap<Id<Project>, String> = Project::query()
		.filter(|row| {
			row.id
				.in_list(rows.iter().map(|row| row.project_id).collect::<Vec<_>>())
		})
		.all(db)
		.await?
		.into_iter()
		.map(|project| (project.id, project.slug))
		.collect();
	let mut projects: HashMap<Id<Invitation>, Vec<ProjectGrant>> = HashMap::new();

	for row in rows {
		if let Some(slug) = slugs.get(&row.project_id) {
			projects
				.entry(row.invitation_id)
				.or_default()
				.push(ProjectGrant {
					project: slug.clone(),
					role: row.role,
				});
		}
	}

	for projects in projects.values_mut() {
		projects.sort_by(|one, other| one.project.cmp(&other.project));
	}

	Ok(projects)
}

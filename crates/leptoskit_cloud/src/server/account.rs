//! The bodies of [`crate::account`]'s operations.

use std::time::Duration;

use leptoskit_auth::Account;
use leptoskit_auth::Invitation;
use leptoskit_auth::InvitationOutcome;
use leptoskit_auth::InvitationRow;
use leptoskit_auth::Mailer as _;
use leptoskit_auth::Membership;
use leptoskit_auth::Organization;
use leptoskit_auth::organization_rows;
use leptoskit_db::Id;
use leptoskit_rpc as rpc;
use uuid::Uuid;

use super::audit;
use super::audit::Actor;
use super::authorize;
use super::identity::Caller;
use super::identity::caller;
use super::identity::client;
use super::jobs;
use super::organizations::Directory;
use super::organizations::NewOrg;
use super::organizations::Org;
use super::organizations::membership_of;
use super::organizations::writing;
use super::secret;
use super::services;
use crate::access::Permission;
use crate::access::RESERVED_ORGANIZATION_SLUGS;
use crate::access::Role;
use crate::account::CallerToken;
use crate::account::Member;
use crate::account::OrganizationSummary;
use crate::account::PendingInvitation;
use crate::account::WhoAmI;
use crate::project_access::ProjectGrant;
use crate::tables::ApiToken;
use crate::tables::Project;

/// How long an invitation's link works.
const INVITATION_LIFETIME: chrono::TimeDelta = chrono::TimeDelta::days(7);

/// The console's page an invitation's link opens, with `?invitation=`: the
/// cloud's own invitations and auth's both link there.
pub(crate) const INVITATION_PAGE: &str = "/organizations/join";

/// The console's page an organisation's setup link opens, with `?setup=`,
/// where its IT admin sets up single sign-on and directory sync.
pub(crate) const SETUP_PAGE: &str = "/organizations/setup";

/// The longest organisation name.
const MAX_NAME_LEN: usize = 100;

/// The most pending invitations one organisation may have, so nobody can
/// grow the table without bound. It doesn't bound the mail: inviting an
/// address again replaces its invitation, which
/// [`MAX_INVITATION_MAIL_PER_ADDRESS`] counts.
const MAX_PENDING_INVITATIONS: u64 = 100;

/// The most invitation mails one organisation may send one address in
/// [`INVITATION_MAIL_WINDOW`], in the style of sign-in's limit on codes: an
/// address anyone can invite shouldn't hear from the platform without end.
const MAX_INVITATION_MAIL_PER_ADDRESS: u64 = 5;
const INVITATION_MAIL_WINDOW: Duration = Duration::from_hours(1);

pub(crate) async fn whoami(cx: &rpc::QueryCx) -> rpc::Result<WhoAmI> {
	let caller = caller(cx.context())?;
	let services = &services(cx.context())?.with_pricing(cx.db()).await?;
	let account = caller.account();
	let organizations =
		visible_organizations(cx.db(), caller, services.shipping().starting_plan()).await?;

	let (email, operator, token) = match caller {
		Caller::Person { .. } => (
			super::primary_email(services.db(), account).await?,
			super::is_operator(cx.db(), account).await?,
			None,
		),
		Caller::Token(token) => {
			let organization = Org::get(cx.db(), token.organization).await?;
			let project = match token.project {
				Some(project) => Some(
					Project::query()
						.filter(|row| row.id.eq(project))
						.one(cx.db())
						.await?
						.slug,
				),
				None => None,
			};

			(
				None,
				false,
				Some(CallerToken {
					id: token.id.uuid(),
					name: token.name.clone(),
					prefix: token.prefix.clone(),
					organization: organization.slug,
					project,
					scopes: token.scopes.clone(),
					expires_at: token.expires_at,
				}),
			)
		}
	};

	let admitted = match caller {
		Caller::Person { .. } if services.invite_only() => {
			super::personal::is_admitted(cx.db(), account).await?
		}

		_ => true,
	};

	let waitlisted = !admitted && super::waitlist::is_waiting(cx.db(), account).await?;
	// Only a person makes organisations.
	let organization_room = match caller {
		Caller::Person { .. } => {
			super::billing::organization_room(cx.db(), services.shipping(), account).await?
		}
		Caller::Token(_) => None,
	};

	Ok(WhoAmI {
		account: account.uuid(),
		email,
		via: caller.via(),
		operator,
		admitted,
		waitlisted,
		organizations,
		token,
		organization_room,
	})
}

pub(crate) async fn organizations(cx: &rpc::QueryCx) -> rpc::Result<Vec<OrganizationSummary>> {
	let caller = caller(cx.context())?;
	visible_organizations(
		cx.db(),
		caller,
		services(cx.context())?
			.with_pricing(cx.db())
			.await?
			.shipping()
			.starting_plan(),
	)
	.await
}

/// Every organisation `caller` can see, with their role in each.
async fn visible_organizations(
	db: &impl Directory,
	caller: &Caller,
	starting: &str,
) -> rpc::Result<Vec<OrganizationSummary>> {
	let mut visible = super::seen::organizations(db, caller.account()).await?;

	if let Some(token) = caller.token() {
		visible.retain(|(organization, _)| organization.id == token.organization);
	}

	// The plan in force now, not one an ended grant left behind.
	super::plans::current(
		db,
		starting,
		visible.iter_mut().map(|(organization, _)| organization),
	)
	.await?;
	let mut pictures = super::pictures::of_organizations(
		db,
		visible.iter().map(|(organization, _)| organization.id),
	)
	.await?;
	Ok(visible
		.iter()
		.map(|(organization, role)| OrganizationSummary {
			picture: pictures.remove(&organization.id),
			..summary(organization, *role)
		})
		.collect())
}

pub(crate) fn summary(organization: &Org, role: Role) -> OrganizationSummary {
	OrganizationSummary {
		id: organization.id.uuid(),
		slug: organization.slug.clone(),
		name: organization.name.clone(),
		plan: organization.plan.clone(),
		personal: organization.personal_owner.is_some(),
		role,
		picture: None,
	}
}

/// `summary` of `organization` with its logo.
async fn pictured(
	db: &impl leptoskit_db::Read,
	organization: &Org,
	role: Role,
) -> rpc::Result<OrganizationSummary> {
	Ok(OrganizationSummary {
		picture: super::pictures::of_organization(db, organization.id).await?,
		..summary(organization, role)
	})
}

/// Checks a slug for an organisation: the slug rules, and none of the
/// console's own route words.
///
/// # Errors
///
/// `Invalid`, saying which rule it breaks.
pub(crate) fn check_organization_slug(slug: &str) -> rpc::Result<()> {
	crate::slug::Slug::parse(slug)
		.map_err(|error| rpc::Error::invalid(format!("invalid_slug: {error}")))?;

	if RESERVED_ORGANIZATION_SLUGS.contains(&slug) {
		return Err(rpc::Error::invalid(format!(
			"invalid_slug: `{slug}` is one of the console's own addresses; choose another"
		)));
	}

	Ok(())
}

/// Checks a display name: 1 to 100 characters, not only spaces, and no
/// control characters.
pub(crate) fn check_name(name: &str) -> rpc::Result<String> {
	let name = name.trim();

	if name.is_empty() || name.chars().count() > MAX_NAME_LEN || name.chars().any(char::is_control)
	{
		return Err(rpc::Error::invalid(format!(
			"invalid_name: a name has 1 to {MAX_NAME_LEN} characters and no control characters"
		)));
	}

	Ok(name.to_owned())
}

pub(crate) async fn create_organization(
	cx: &rpc::MutationCx,
	slug: String,
	name: String,
) -> rpc::Result<OrganizationSummary> {
	let caller = caller(cx.context())?;

	let Caller::Person { account, .. } = caller else {
		return Err(authorize::person_required("create an organisation"));
	};

	let services = &services(cx.context())?.with_pricing(cx.tx()).await?;

	if services.invite_only() && !super::personal::is_admitted(cx.tx(), *account).await? {
		return Err(super::personal::invite_required());
	}

	check_organization_slug(&slug)?;
	let name = check_name(&name)?;
	super::billing::refuse_another_organization(cx.tx(), services.shipping(), *account).await?;
	let organization = Org::create(
		cx.tx(),
		NewOrg {
			slug: &slug,
			name: &name,
			plan: services.shipping().starting_plan(),
			personal_owner: None,
			owner: *account,
		},
	)
	.await
	.map_err(|error| auth_refusal(error, &slug))?;
	audit::record(
		cx.tx(),
		&Actor::from(caller),
		"organization.create",
		Some(organization.id),
		None,
		Some(slug),
		&client(cx.context()),
	)
	.await?;

	Ok(summary(&organization, Role::Owner))
}

pub(crate) async fn rename_organization(
	cx: &rpc::MutationCx,
	organization: &str,
	slug: Option<String>,
	name: Option<String>,
) -> rpc::Result<OrganizationSummary> {
	let access = authorize::organization(
		cx.tx(),
		cx.context(),
		organization,
		Permission::ManageOwners,
	)
	.await?;

	if slug.is_none() && name.is_none() {
		return Err(rpc::Error::invalid(
			"nothing_to_change: give a new slug, a new name, or both",
		));
	}

	if let Some(slug) = &slug {
		check_organization_slug(slug)?;
	}

	let name = name.as_deref().map(check_name).transpose()?;
	let mut row = access.organization.clone();
	let old_slug = row.slug.clone();
	let old_name = row.name.clone();
	let new_slug = slug.unwrap_or_else(|| old_slug.clone());
	let new_name = name.unwrap_or_else(|| old_name.clone());

	if new_slug == old_slug && new_name == old_name {
		return pictured(cx.tx(), &row, access.role).await;
	}

	if new_slug != old_slug {
		refuse_while_deploying(cx.tx(), &row).await?;
	}

	row.slug.clone_from(&new_slug);
	row.name.clone_from(&new_name);
	organization_rows(&writing(cx.tx())?)
		.rename(row.id, &new_slug, &new_name)
		.await
		.map_err(|error| auth_refusal(error, &new_slug))?;
	audit::record(
		cx.tx(),
		&Actor::from(&access.caller),
		"organization.rename",
		Some(row.id),
		None,
		Some(rename_target(&old_slug, &new_slug, &old_name, &new_name)),
		&client(cx.context()),
	)
	.await?;

	pictured(cx.tx(), &row, access.role).await
}

/// `Conflict` (`deployment_in_flight`) while a deployment of `organization`
/// is queued, building, or rolling out: its build and release were queued
/// naming the old slug, and its sheet and logs would answer under one that
/// no longer finds it.
async fn refuse_while_deploying(
	db: &impl leptoskit_db::Read,
	organization: &Org,
) -> rpc::Result<()> {
	if let Some(under_way) = super::deployments::under_way_in(db, organization.id).await? {
		let super::deployments::UnderWay {
			number,
			project,
			environment,
			doing,
		} = under_way;
		return Err(rpc::Error::conflict(format!(
			"deployment_in_flight: deployment #{number} of `{project}/{environment}` is {doing}, \
			 and its build carries the slug; change the slug once it's done (`lk cloud \
			 deployments --org {} --project {project} --environment {environment}` lists it)",
			organization.slug
		)));
	}

	Ok(())
}

/// What the audit log says a rename changed.
fn rename_target(old_slug: &str, new_slug: &str, old_name: &str, new_name: &str) -> String {
	let mut changes = Vec::new();

	if old_slug != new_slug {
		changes.push(format!("slug {old_slug} -> {new_slug}"));
	}

	if old_name != new_name {
		changes.push(format!("name {old_name:?} -> {new_name:?}"));
	}

	changes.join("; ")
}

/// Auth's refusal of a slug or name as the cloud says it: `Conflict`
/// (`slug_taken`) for a slug in use, `Invalid` for one auth won't keep, and
/// anything else as itself.
pub(crate) fn auth_refusal(error: leptoskit_auth::AuthError, slug: &str) -> rpc::Error {
	match error {
		leptoskit_auth::AuthError::SlugTaken => {
			rpc::Error::conflict(format!("slug_taken: `{slug}` is taken; choose another"))
		}
		leptoskit_auth::AuthError::Db(error) => error.into(),
		other => rpc::Error::invalid(format!("invalid_slug: {other}")),
	}
}

/// A unique violation on a slug as `Conflict` (`slug_taken`); anything else
/// as itself.
pub(crate) fn slug_taken(error: leptoskit_db::DbError, slug: &str) -> rpc::Error {
	match error {
		leptoskit_db::DbError::Conflict { .. } => {
			rpc::Error::conflict(format!("slug_taken: `{slug}` is taken; choose another"))
		}
		other => other.into(),
	}
}

pub(crate) async fn members(cx: &rpc::QueryCx, organization: &str) -> rpc::Result<Vec<Member>> {
	let access =
		authorize::organization(cx.db(), cx.context(), organization, Permission::ViewMembers)
			.await?;
	let services = services(cx.context())?;
	let rows = super::organizations::members_of(cx.db(), access.organization.id).await?;
	let mut emails =
		super::primary_emails(services.db(), rows.iter().map(|(row, _)| row.account_id)).await?;
	// Each person's picture is their personal organisation's logo: two
	// statements for the whole list.
	let personal = crate::tables::Tenant::query()
		.filter(|tenant| {
			tenant.personal_owner.in_list(
				rows.iter()
					.map(|(row, _)| row.account_id)
					.collect::<Vec<_>>(),
			)
		})
		.all(cx.db())
		.await?;
	let mut pictures =
		super::pictures::of_organizations(cx.db(), personal.iter().map(|tenant| tenant.id)).await?;
	let mut pictures: std::collections::HashMap<Id<Account>, String> = personal
		.into_iter()
		.filter_map(|tenant| Some((tenant.personal_owner?, pictures.remove(&tenant.id)?)))
		.collect();
	Ok(rows
		.into_iter()
		.map(|(row, role)| Member {
			account: row.account_id.uuid(),
			email: emails.remove(&row.account_id),
			role,
			joined_at: row.created_at,
			picture: pictures.remove(&row.account_id),
		})
		.collect())
}

/// An address as invitations keep it: trimmed, lowercased, and checked.
pub(super) fn normalize_email(email: &str) -> rpc::Result<leptoskit_db::Email> {
	leptoskit_db::Email::parse(email.trim().to_ascii_lowercase())
		.map_err(|_| rpc::Error::invalid("invalid_email: that isn't an email address"))
}

/// Refuses an invitation to `email` once `organization` has mailed it
/// [`MAX_INVITATION_MAIL_PER_ADDRESS`] times in the last
/// [`INVITATION_MAIL_WINDOW`], counted from the invitations it keeps.
///
/// # Errors
///
/// `TooMany` (`rate_limited`) once the window's invitations to the address
/// reach the limit, saying how long until the oldest leaves the window;
/// when the database fails.
async fn check_invitation_mail(
	tx: &impl Directory,
	organization: Id<Organization>,
	email: &leptoskit_db::Email,
) -> rpc::Result<()> {
	let now = leptoskit_db::now();
	let window = super::delta(INVITATION_MAIL_WINDOW);
	let mailed = Invitation::query()
		.filter(|row| {
			row.organization_id.eq(organization)
				& row.email.eq(email)
				& row.created_at.gt(now - window)
		})
		.order_by(|row| row.created_at.asc())
		.limit(MAX_INVITATION_MAIL_PER_ADDRESS)
		.all(&tx.directory()?)
		.await?;
	let sent = u64::try_from(mailed.len()).unwrap_or(u64::MAX);

	// A full window: its oldest invitation is the first to leave it.
	let Some(oldest) = mailed
		.first()
		.filter(|_| sent >= MAX_INVITATION_MAIL_PER_ADDRESS)
	else {
		return Ok(());
	};

	let wait = (oldest.created_at + window - now)
		.to_std()
		.unwrap_or_default();

	Err(rpc::Error::too_many(format!(
		"rate_limited: this organisation has sent {MAX_INVITATION_MAIL_PER_ADDRESS} invitations \
		 to that address in the last hour; the next can go in {} seconds",
		wait.as_secs().max(1)
	)))
}

pub(crate) async fn invite_member(
	cx: &rpc::MutationCx,
	organization: &str,
	email: String,
	role: Role,
	grants: Vec<ProjectGrant>,
) -> rpc::Result<PendingInvitation> {
	let access = authorize::organization(
		cx.tx(),
		cx.context(),
		organization,
		Permission::ManageMembers,
	)
	.await?;
	access.require_to_give(role)?;
	let services = services(cx.context())?;
	let email = normalize_email(&email)?;
	let projects =
		super::project_access::projects_to_invite(cx.tx(), &access, role, &grants).await?;
	let organization_id = access.organization.id;
	let now = leptoskit_db::now();
	let directory = writing(cx.tx())?;
	// Inviting an address again replaces its pending invitations, which is
	// revoking each: the caller needs the authority to revoke every one,
	// so an admin can't cancel an owner's invitation this way.
	let replaced = Invitation::query()
		.filter(|row| {
			row.organization_id.eq(organization_id)
				& row.email.eq(&email)
				& row.closed_at.is_null()
				& row.expires_at.gt(now)
		})
		.all(&directory)
		.await?;

	for row in &replaced {
		access.require_to_give(Role::from_auth_name(&row.role))?;
	}

	for row in &replaced {
		revoke(&directory, row.id).await?;
	}

	// Inviting an address again mails it again, and replaces rather than
	// adds, so the cap below never grows: the mail is bounded here.
	check_invitation_mail(cx.tx(), organization_id, &email).await?;

	let pending = Invitation::query()
		.filter(|row| {
			row.organization_id.eq(organization_id)
				& row.closed_at.is_null()
				& row.expires_at.gt(now)
		})
		.count(&directory)
		.await?;

	if pending >= MAX_PENDING_INVITATIONS {
		return Err(rpc::Error::conflict(format!(
			"too_many_invitations: `{organization}` has {MAX_PENDING_INVITATIONS} pending \
			 invitations; revoke some first"
		)));
	}

	let token = secret::random_hex(32)
		.map_err(|_| rpc::Error::server("the server has no randomness to make a link with"))?;
	let invitation = organization_rows(&directory)
		.invite(InvitationRow {
			organization: organization_id,
			email: &email,
			role: role.auth_name(),
			token_hash: &secret::hash(&token),
			expires_at: now + INVITATION_LIFETIME,
			invited_by: Some(access.caller.account()),
		})
		.await
		.map_err(auth_error)?;
	super::project_access::invite_to(cx.tx(), invitation.id, &projects).await?;
	audit::record(
		cx.tx(),
		&Actor::from(&access.caller),
		"invitation.create",
		Some(organization_id),
		None,
		Some(format!(
			"{} {email} as {role}{}",
			invitation.id,
			with_projects(&grants)
		)),
		&client(cx.context()),
	)
	.await?;

	// The address is in the entry above; an address can be long enough that
	// repeating it here wouldn't fit.
	for row in &replaced {
		audit::record(
			cx.tx(),
			&Actor::from(&access.caller),
			"invitation.revoke",
			Some(organization_id),
			None,
			Some(format!("{} (replaced by {})", row.id, invitation.id)),
			&client(cx.context()),
		)
		.await?;
	}

	// The mail names the inviter by their own address, which the transaction
	// may read (only a person invites). Nobody else's address is read here:
	// that would take a second connection while this transaction holds one.
	let inviter = super::primary_email(cx.tx(), access.caller.account()).await?;
	let link = format!("{}{INVITATION_PAGE}?invitation={token}", services.origin());
	let mail = super::emails::organization_invitation_mail(
		email.to_string(),
		&super::emails::OrganizationInvitation {
			inviter: inviter.as_deref(),
			organization: &access.organization.name,
			role,
			projects: &grants,
			origin: services.origin(),
			link: &link,
			expires_at: invitation.expires_at,
		},
	);
	let mailer = services.mailer().clone();
	// The mail goes once the invitation exists, and never for a retried
	// run. A failure to send is the mailer's to log; the invitation can be
	// sent again.
	cx.after_commit(async move {
		let _ = mailer.send(mail).await;
	});

	Ok(pending_of(&invitation, grants))
}

/// The projects an invitation comes with, as the audit log says them after
/// its role: ", with web (developer), blog (viewer)". An entry holds only
/// so much, so it names the first few and counts the rest.
fn with_projects(grants: &[ProjectGrant]) -> String {
	super::project_access::listed(grants, 5)
		.map(|projects| format!(", with {projects}"))
		.unwrap_or_default()
}

fn pending_of(invitation: &Invitation, projects: Vec<ProjectGrant>) -> PendingInvitation {
	PendingInvitation {
		id: invitation.id.uuid(),
		email: invitation.email.to_string(),
		role: Role::from_auth_name(&invitation.role),
		invited_by: invitation
			.invited_by
			.map(|id| id.uuid())
			.unwrap_or_default(),
		expires_at: invitation.expires_at,
		created_at: invitation.created_at,
		projects,
	}
}

/// Takes back the invitation `id`, if it's still open.
async fn revoke(directory: &impl leptoskit_db::Connection, id: Id<Invitation>) -> rpc::Result<()> {
	organization_rows(directory)
		.close_invitation(id, InvitationOutcome::Revoked)
		.await
		.map_err(auth_error)?;
	Ok(())
}

/// An error from auth's tables, which only fail as the database does.
pub(crate) fn auth_error(error: leptoskit_auth::AuthError) -> rpc::Error {
	match error {
		leptoskit_auth::AuthError::Db(error) => error.into(),
		other => rpc::Error::server(other.to_string()),
	}
}

pub(crate) async fn accept_invitation(
	cx: &rpc::MutationCx,
	token: String,
) -> rpc::Result<OrganizationSummary> {
	let caller = caller(cx.context())?;

	let Caller::Person { account, .. } = caller else {
		return Err(authorize::person_required("accept an invitation"));
	};

	let account = *account;
	// Unknown, revoked, expired, and someone else's all read the same.
	let invalid = || {
		rpc::Error::not_found(
			"invitation_invalid: this invitation link isn't valid; ask for a new one",
		)
	};
	let hash = secret::hash(token.trim());
	let directory = writing(cx.tx())?;
	let invitation = Invitation::query()
		.filter(|row| row.token_hash.eq(hash))
		.first(&directory)
		.await?
		.ok_or_else(invalid)?;
	let now = leptoskit_db::now();
	let Some(organization) = Org::find(cx.tx(), invitation.organization_id).await? else {
		return Err(invalid());
	};
	let offered = Role::from_auth_name(&invitation.role);
	// The caller must have verified the invited address: their own rows,
	// which the auth tables' policy lets them read.
	let verified = leptoskit_auth::EmailAddress::query()
		.filter(|row| {
			row.account_id.eq(account)
				& row.address.eq(&invitation.email)
				& row.verified_at.is_not_null()
		})
		.first(cx.tx())
		.await?
		.is_some();

	if invitation.outcome == Some(InvitationOutcome::Accepted) {
		// Accepting again answers the same, for whoever holds the address
		// and is in.
		let (_, role) = membership_of(cx.tx(), organization.id, account)
			.await?
			.filter(|_| verified)
			.ok_or_else(invalid)?;

		return pictured(cx.tx(), &organization, role).await;
	}

	if invitation.closed_at.is_some() || invitation.expires_at <= now {
		return Err(invalid());
	}

	// An invitation is only as good as its inviter's authority now: one
	// whose inviter has left, or holds a role that can no longer give the
	// role it offers, is no invitation. Demoting or removing someone
	// revokes these too; this holds however their role changed.
	let inviter = match invitation.invited_by {
		Some(inviter) => membership_of(cx.tx(), organization.id, inviter).await?,
		None => None,
	};

	if !inviter.is_some_and(|(_, role)| role.may_give(offered)) {
		return Err(invalid());
	}

	if !verified {
		return Err(rpc::Error::forbidden(
			"wrong_email: sign in with the address this invitation was sent to, and verify it",
		));
	}

	// Someone already in keeps their role. An acceptance racing this one to
	// the membership retries, and answers as accepting again does.
	let (membership, role) = if let Some((membership, existing)) =
		membership_of(cx.tx(), organization.id, account).await?
	{
		(membership, existing)
	} else {
		let membership = organization_rows(&directory)
			.add_member(organization.id, account, offered.auth_name())
			.await
			.map_err(|error| match error {
				leptoskit_auth::AuthError::Db(error) => super::retry_conflict(error),
				other => auth_error(other),
			})?;

		(membership, offered)
	};

	organization_rows(&directory)
		.close_invitation(invitation.id, InvitationOutcome::Accepted)
		.await
		.map_err(auth_error)?;

	if let Some(inviter) = invitation.invited_by {
		super::project_access::accept(cx.tx(), invitation.id, membership.id, inviter).await?;
	}

	// Team members invited into an existing organisation are automatically
	// admitted when the control plane runs in invite-only mode.
	super::waitlist::admit_member(cx.tx(), account)
		.await
		.map_err(super::retry_conflict)?;

	audit::record(
		cx.tx(),
		&Actor::from(caller),
		"invitation.accept",
		Some(organization.id),
		None,
		Some(format!("{} as {role}", invitation.id)),
		&client(cx.context()),
	)
	.await?;

	pictured(cx.tx(), &organization, role).await
}

pub(crate) async fn redeem_cloud_invite(
	cx: &rpc::MutationCx,
	code: String,
) -> rpc::Result<OrganizationSummary> {
	let caller = caller(cx.context())?;

	let Caller::Person { account, .. } = caller else {
		return Err(authorize::person_required("redeem a cloud invite"));
	};

	let account = *account;
	let invalid = || {
		rpc::Error::not_found(
			"invite_invalid: that invite code is unknown, used, revoked, or expired",
		)
	};
	let parsed = crate::operator::CloudInviteCode::parse(code.trim()).ok_or_else(invalid)?;
	let tx = cx.tx();
	let invite = crate::tables::CloudInvite::query()
		.filter(|row| row.prefix.eq(parsed.lookup))
		.first(tx)
		.await?
		.ok_or_else(invalid)?;

	if !secret::matches(parsed.secret, &invite.code_hash) {
		return Err(invalid());
	}

	let client_desc = client(cx.context());
	let services = &services(cx.context())?.with_pricing(cx.tx()).await?;
	let already_admitted =
		!services.invite_only() || super::personal::is_admitted(tx, account).await?;
	// An invite that grants a plan gives the new organisation that plan
	// instead of the trial.
	let trial = super::plans::carried(services, &invite).is_none();

	// Redeeming the exact same invite again is idempotent, even if the invite
	// has since reached its use cap, expired, or been revoked, or if the plan
	// grant it gave has since ended.
	if super::plans::redeemed_by(tx, account, invite.id).await? {
		let (org, role) = owned_personal_org(tx, services, account, &client_desc, trial).await?;

		return pictured(tx, &org, role).await;
	}

	let now = leptoskit_db::now();

	if invite.revoked_at.is_some()
		|| invite.expires_at.is_some_and(|expires| expires <= now)
		|| invite.uses >= invite.max_uses
	{
		return Err(invalid());
	}

	if let Some(expected_email) = &invite.email {
		let caller_email = super::primary_email(tx, account)
			.await?
			.map(|email| email.to_ascii_lowercase());

		if caller_email.as_deref() != Some(expected_email.as_str()) {
			return Err(rpc::Error::forbidden(
				"wrong_email: sign in with the verified email address this invite code was issued \
				 for",
			));
		}
	}

	let (mut org, role) = owned_personal_org(tx, services, account, &client_desc, trial).await?;
	let (granted_plan, woke) =
		match super::plans::offer_invite_plan(tx, services, &mut org, &invite).await? {
			super::plans::OfferOutcome::Applied { woke } => (true, woke),
			super::plans::OfferOutcome::KeptExisting {
				current_plan,
				offered_plan: invite_plan,
			} if already_admitted => {
				return Err(rpc::Error::conflict(format!(
					"plan_not_applied: `{}` is already on the {} plan, so this invite's {} plan \
					 wasn't applied",
					org.slug,
					super::billing::plan_named(&current_plan),
					super::billing::plan_named(&invite_plan)
				)));
			}
			super::plans::OfferOutcome::NoPlan
			| super::plans::OfferOutcome::KeptExisting { .. } => (false, false),
		};

	let admitted_now = !already_admitted;

	if admitted_now {
		super::waitlist::admit_member(tx, account)
			.await
			.map_err(super::retry_conflict)?;
	}

	// An invite is used and permanently recorded as redeemed only when it
	// admitted the caller or gave their organisation its plan.
	if admitted_now || granted_plan {
		super::plans::record_redemption(tx, invite.id, account).await?;
		crate::tables::CloudInvite::update()
			.filter(|row| row.id.eq(invite.id))
			.set(|row| row.uses, invite.uses + 1)
			.run(tx)
			.await?;
		audit::record(
			tx,
			&Actor::from(caller),
			"cloud_invite.redeem",
			Some(org.id),
			None,
			Some(match (&invite.plan, granted_plan) {
				(Some(plan), true) => {
					format!("{} (lki_{}), granting {plan}", invite.id, invite.prefix)
				}
				_ => format!("{} (lki_{})", invite.id, invite.prefix),
			}),
			&client_desc,
		)
		.await?;
	}

	if woke {
		let waker = services.clone();
		cx.after_commit(async move { jobs::wake(&waker) });
	}

	pictured(tx, &org, role).await
}

/// The caller's personal organisation, with the role their membership there
/// carries as it stands now, inside an already-open transaction `tx`.
///
/// `personal::ensure_in_tx` finds the organisation by its `personal_owner`
/// marker, which outlives the membership: a co-owner may have removed the
/// owner, or demoted them below owner, since. Refuse such a caller here,
/// before anything about the organisation is disclosed or its plan touched:
/// only the member its membership says is its owner redeems an invite for
/// it. An organisation left without any owner keeps its marker but reaches
/// no one this way, as when its last owner's account is deleted and the
/// organisation carries on without them.
async fn owned_personal_org(
	tx: &leptoskit_db::Tx,
	services: &super::Services,
	account: Id<Account>,
	client_desc: &str,
	trial: bool,
) -> rpc::Result<(Org, Role)> {
	let org = super::personal::ensure_in_tx(tx, services, account, client_desc, trial).await?;
	let Some((_, role)) = membership_of(tx, org.id, account).await? else {
		return Err(rpc::Error::forbidden(
			"personal_organization_unavailable: you are no longer a member of your personal \
			 organisation",
		));
	};

	if role != Role::Owner {
		return Err(rpc::Error::forbidden(
			"insufficient_role: only the owner of your personal organisation can redeem an \
			 invite for it",
		));
	}

	Ok((org, role))
}

pub(crate) async fn invitations(
	cx: &rpc::QueryCx,
	organization: &str,
) -> rpc::Result<Vec<PendingInvitation>> {
	let access = authorize::organization(
		cx.db(),
		cx.context(),
		organization,
		Permission::ManageMembers,
	)
	.await?;
	let organization_id = access.organization.id;
	let now = leptoskit_db::now();
	let rows = Invitation::query()
		.filter(|row| {
			row.organization_id.eq(organization_id)
				& row.closed_at.is_null()
				& row.expires_at.gt(now)
		})
		.order_by(|row| row.created_at.asc())
		.all(&cx.db().directory()?)
		.await?;
	let mut projects =
		super::project_access::projects_of(cx.db(), rows.iter().map(|row| row.id).collect())
			.await?;
	Ok(rows
		.iter()
		.map(|row| pending_of(row, projects.remove(&row.id).unwrap_or_default()))
		.collect())
}

pub(crate) async fn revoke_invitation(
	cx: &rpc::MutationCx,
	organization: &str,
	invitation: Uuid,
) -> rpc::Result<()> {
	let access = authorize::organization(
		cx.tx(),
		cx.context(),
		organization,
		Permission::ManageMembers,
	)
	.await?;
	let organization_id = access.organization.id;
	let id: Id<Invitation> = Id::from_uuid(invitation);
	let directory = writing(cx.tx())?;
	let row = Invitation::query()
		.filter(|row| {
			row.id.eq(id) & row.organization_id.eq(organization_id) & row.closed_at.is_null()
		})
		.first(&directory)
		.await?
		.ok_or_else(|| {
			rpc::Error::not_found(format!(
				"invitation_not_found: `{organization}` has no pending invitation {invitation}"
			))
		})?;
	access.require_to_give(Role::from_auth_name(&row.role))?;
	revoke(&directory, id).await?;
	audit::record(
		cx.tx(),
		&Actor::from(&access.caller),
		"invitation.revoke",
		Some(organization_id),
		None,
		Some(format!("{invitation} {}", row.email)),
		&client(cx.context()),
	)
	.await?;
	Ok(())
}

/// The member `account` of the organisation `access` names, or `NotFound`.
async fn member(
	db: &impl Directory,
	access: &authorize::Access,
	account: Uuid,
) -> rpc::Result<(Membership, Role)> {
	membership_of(db, access.organization.id, Id::from_uuid(account))
		.await?
		.ok_or_else(|| {
			rpc::Error::not_found(format!(
				"member_not_found: {account} isn't in `{}`",
				access.organization.slug
			))
		})
}

/// `Conflict` (`last_owner`) when `member` is the organisation's only owner.
async fn keep_an_owner(
	db: &impl Directory,
	access: &authorize::Access,
	role: Role,
) -> rpc::Result<()> {
	if role != Role::Owner {
		return Ok(());
	}

	let owners = super::organizations::count_with(db, access.organization.id, Role::Owner).await?;

	if owners <= 1 {
		return Err(rpc::Error::conflict(format!(
			"last_owner: `{}` needs at least one owner; make someone else an owner first",
			access.organization.slug
		)));
	}

	Ok(())
}

pub(crate) async fn set_member_role(
	cx: &rpc::MutationCx,
	organization: &str,
	account: Uuid,
	role: Role,
) -> rpc::Result<()> {
	let access = authorize::organization(
		cx.tx(),
		cx.context(),
		organization,
		Permission::ManageMembers,
	)
	.await?;
	let (target, current) = member(cx.tx(), &access, account).await?;
	access.require_to_give(current)?;
	access.require_to_give(role)?;

	if current != role {
		if role != Role::Owner {
			keep_an_owner(cx.tx(), &access, current).await?;
		}

		organization_rows(&writing(cx.tx())?)
			.set_role(target.id, role.auth_name())
			.await
			.map_err(auth_error)?;
		audit::record(
			cx.tx(),
			&Actor::from(&access.caller),
			"member.set_role",
			Some(access.organization.id),
			None,
			Some(format!("{account} {current} -> {role}")),
			&client(cx.context()),
		)
		.await?;
		revoke_invitations_beyond(cx, &access, target.account_id, Some(role)).await?;
	}

	Ok(())
}

/// Revokes the pending invitations `inviter` sent that `role`, their role
/// now (`None` once they have gone), can't give, each with its own audit
/// entry: an invitation is only as good as its inviter's authority.
async fn revoke_invitations_beyond(
	cx: &rpc::MutationCx,
	access: &authorize::Access,
	inviter: Id<Account>,
	role: Option<Role>,
) -> rpc::Result<()> {
	let organization_id = access.organization.id;
	let now = leptoskit_db::now();
	let directory = writing(cx.tx())?;
	let pending = Invitation::query()
		.filter(|row| {
			row.organization_id.eq(organization_id)
				& row.invited_by.eq(Some(inviter))
				& row.closed_at.is_null()
				& row.expires_at.gt(now)
		})
		.all(&directory)
		.await?;

	for row in pending
		.iter()
		.filter(|row| !role.is_some_and(|role| role.may_give(Role::from_auth_name(&row.role))))
	{
		let id = row.id;
		revoke(&directory, id).await?;
		audit::record(
			cx.tx(),
			&Actor::from(&access.caller),
			"invitation.revoke",
			Some(organization_id),
			None,
			Some(format!("{id} {}", row.email)),
			&client(cx.context()),
		)
		.await?;
	}

	Ok(())
}

pub(crate) async fn remove_member(
	cx: &rpc::MutationCx,
	organization: &str,
	account: Uuid,
) -> rpc::Result<()> {
	let access = authorize::visible_organization(cx.tx(), cx.context(), organization).await?;
	let (target, role) = member(cx.tx(), &access, account).await?;
	// Anyone may leave; removing someone else is managing members.
	let leaving =
		matches!(access.caller, Caller::Person { account: me, .. } if me == target.account_id);

	if !leaving {
		access.require_to_give(role)?;
	}

	keep_an_owner(cx.tx(), &access, role).await?;
	let organization_id = access.organization.id;
	let removed_account = target.account_id;
	organization_rows(&writing(cx.tx())?)
		.remove_member(&target)
		.await
		.map_err(auth_error)?;
	// Their tokens stop with them.
	let now = leptoskit_db::now();
	ApiToken::update()
		.filter(|token| {
			token.organization_id.eq(organization_id)
				& token.created_by.eq(removed_account)
				& token.revoked_at.is_null()
		})
		.set(|token| token.revoked_at, Some(now))
		.run(cx.tx())
		.await?;
	audit::record(
		cx.tx(),
		&Actor::from(&access.caller),
		if leaving {
			"member.leave"
		} else {
			"member.remove"
		},
		Some(organization_id),
		None,
		Some(account.to_string()),
		&client(cx.context()),
	)
	.await?;
	// Their invitations go with them.
	revoke_invitations_beyond(cx, &access, removed_account, None).await?;
	Ok(())
}

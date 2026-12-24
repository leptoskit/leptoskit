//! What the cloud does when auth changes one of its organisations: through
//! auth's own organization pages and routes, single sign-on, directory
//! sync, and verified domains. The cloud's own operations change auth's
//! rows with `organization_rows`, which doesn't call this, and make these
//! checks themselves.
//!
//! The cloud's rules hold either way: only the operations make an
//! organisation, since they keep its plan and count it against a person's
//! allowance; only an owner renames one, to a slug the console can route,
//! and not while a deployment is under way; one goes only once its projects
//! and a subscription that would charge again have, and someone's own goes
//! only with their account; someone joining is let into an invite-only
//! cloud, as accepting an invitation lets them; and someone leaving takes
//! their API tokens and their invitations with them, as someone whose role
//! drops takes the invitations they could no longer send. Each change is in
//! the audit log, by the person who made it, or by the system when an
//! identity provider or a directory made it.

use leptoskit_auth::Account;
use leptoskit_auth::AuthError;
use leptoskit_auth::Invitation;
use leptoskit_auth::InvitationOutcome;
use leptoskit_auth::Joining;
use leptoskit_auth::Leaving;
use leptoskit_auth::OnOrganization;
use leptoskit_auth::Organization;
use leptoskit_auth::OrganizationChange;
use leptoskit_auth::organization_rows;
use leptoskit_db::Id;
use leptoskit_db::Tx;

use super::audit;
use super::audit::Actor;
use super::organizations::Org;
use super::organizations::membership_of;
use super::organizations::writing;
use crate::access::Role;
use crate::tables::ApiToken;

/// Where the audit log says these changes came from.
const CLIENT: &str = "auth";

/// The cloud's part in each change auth makes to an organisation, for
/// `AuthBuilder::on_organization`.
pub(crate) struct Changes;

impl OnOrganization for Changes {
	async fn on_organization(
		tx: &Tx,
		organization: Id<Organization>,
		actor: Option<Id<Account>>,
		change: OrganizationChange<'_>,
	) -> leptoskit_auth::Result<()> {
		if let OrganizationChange::Create { .. } = change {
			return Err(AuthError::organization_refused(
				"make an organisation from the console's Organisations page, or with `lk cloud \
				 org create <name>`",
			));
		}

		// Only the cloud's own organisations have a tenant; any other is
		// auth's alone.
		let Some(org) = Org::find(tx, organization).await? else {
			return Ok(());
		};

		match change {
			OrganizationChange::Update { name, slug, .. } => {
				rename(tx, &org, actor, name, slug).await
			}
			OrganizationChange::Delete => delete(tx, &org, actor).await,
			OrganizationChange::Invite { email, role } => {
				log(
					tx,
					actor,
					"member.invite",
					org.id,
					Some(format!("{email} as {}", shown(role))),
				)
				.await?;
				Ok(())
			}
			OrganizationChange::Join { account, role, how } => {
				// An invitation is only as good as its inviter's role is
				// when it's accepted, as the cloud's own acceptance holds.
				if let Joining::Invitation {
					invited_by: Some(inviter),
				} = how
				{
					let theirs = membership_of(tx, org.id, inviter)
						.await?
						.map(|(_, role)| role);

					if !theirs.is_some_and(|theirs| theirs.may_give(Role::from_auth_name(role))) {
						return Err(AuthError::organization_refused(
							"whoever invited you can no longer give that role: ask them to invite \
							 you again",
						));
					}
				}

				super::waitlist::admit_member(tx, account).await?;
				log(
					tx,
					actor,
					"member.join",
					org.id,
					Some(format!("{account} as {} {}", shown(role), joined(how))),
				)
				.await?;
				Ok(())
			}
			OrganizationChange::Accept {
				membership,
				invitation,
				..
			} => {
				// The projects it came with, given by who sent it: joining
				// checked that they still may.
				let sent = Invitation::query()
					.filter(|row| row.id.eq(invitation))
					.first(&writing(tx)?)
					.await?;

				if let Some(inviter) = sent.and_then(|row| row.invited_by) {
					super::project_access::accept(tx, invitation, membership, inviter).await?;
				}

				Ok(())
			}
			OrganizationChange::Role { account, from, to } => {
				stop_invitations(tx, &org, account, Some(Role::from_auth_name(to)), actor).await?;
				log(
					tx,
					actor,
					"member.role",
					org.id,
					Some(format!("{account} from {} to {}", shown(from), shown(to))),
				)
				.await?;
				Ok(())
			}
			OrganizationChange::Leave { account, how, .. } => {
				leave(tx, &org, account, how, actor).await
			}
			_ => Ok(()),
		}
	}
}

/// Refuses a rename the cloud's operations would: by anyone but an owner,
/// to a slug the console can't route or keeps for its own pages, or a new
/// slug while a deployment is under way, since its images and hostnames
/// were named for the old one.
async fn rename(
	tx: &Tx,
	org: &Org,
	actor: Option<Id<Account>>,
	name: &str,
	slug: &str,
) -> leptoskit_auth::Result<()> {
	if let Some(actor) = actor {
		let role = membership_of(tx, org.id, actor)
			.await?
			.map(|(_, role)| role);

		if role != Some(Role::Owner) {
			return Err(AuthError::organization_refused(
				"only an owner renames an organisation",
			));
		}
	}

	if slug != org.slug {
		super::account::check_organization_slug(slug)
			.map_err(|error| AuthError::organization_refused(error.to_string()))?;

		if let Some(under_way) = super::deployments::under_way_in(tx, org.id).await? {
			let super::deployments::UnderWay {
				number,
				project,
				environment,
				doing,
			} = under_way;
			return Err(AuthError::organization_refused(format!(
				// The drop-in says it as plain words, so the path is in
				// quotation marks here, as the username form says it.
				"Deployment #{number} of \u{201c}{project}/{environment}\u{201d} is {doing}, and its \
				 build carries the slug. Change the slug once that's done."
			)));
		}
	}

	if slug == org.slug && name == org.name {
		return Ok(());
	}

	log(
		tx,
		actor,
		"organization.rename",
		org.id,
		Some(format!("{} ({}) to {slug} ({name})", org.slug, org.name)),
	)
	.await?;
	Ok(())
}

/// Refuses to delete someone's own organisation, or one with projects or
/// with a subscription that will charge again, naming everything to do
/// first.
async fn delete(tx: &Tx, org: &Org, actor: Option<Id<Account>>) -> leptoskit_auth::Result<()> {
	// Someone's own organisation holds their username, and goes with their
	// account.
	if org.personal_owner.is_some() {
		return Err(AuthError::organization_refused(format!(
			"{} is someone's own organisation, named for their username: it goes when they \
			 delete their account",
			org.slug
		)));
	}

	let first = super::leaving::before_deleting(tx, org).await?;

	if !first.is_empty() {
		return Err(AuthError::organization_refused(format!(
			"before {} can go, {}",
			org.slug,
			super::leaving::and_list(&first)
		)));
	}

	log(
		tx,
		actor,
		"organization.delete",
		org.id,
		Some(format!("{} {}", org.id, org.slug)),
	)
	.await?;
	Ok(())
}

/// `account` leaves `org`: the API tokens they made there and the
/// invitations they sent stop.
async fn leave(
	tx: &Tx,
	org: &Org,
	account: Id<Account>,
	how: Leaving,
	actor: Option<Id<Account>>,
) -> leptoskit_auth::Result<()> {
	let organization_id = org.id;
	ApiToken::update()
		.filter(|token| {
			token.organization_id.eq(organization_id)
				& token.created_by.eq(account)
				& token.revoked_at.is_null()
		})
		.set(|token| token.revoked_at, Some(leptoskit_db::now()))
		.run(tx)
		.await?;
	stop_invitations(tx, org, account, None, actor).await?;

	let action = match how {
		Leaving::Left => "member.leave",
		Leaving::Directory => "member.deprovision",
		_ => "member.remove",
	};

	log(
		tx,
		actor,
		action,
		organization_id,
		Some(account.to_string()),
	)
	.await?;
	Ok(())
}

/// Takes back the open invitations `inviter` sent to `org` that `role`
/// couldn't send: all of them when they have none.
async fn stop_invitations(
	tx: &Tx,
	org: &Org,
	inviter: Id<Account>,
	role: Option<Role>,
	actor: Option<Id<Account>>,
) -> leptoskit_auth::Result<()> {
	let organization_id = org.id;
	let directory = writing(tx)?;
	let open = Invitation::query()
		.filter(|row| {
			row.organization_id.eq(organization_id)
				& row.invited_by.eq(Some(inviter))
				& row.closed_at.is_null()
		})
		.all(&directory)
		.await?;

	for invitation in open
		.iter()
		.filter(|row| !role.is_some_and(|role| role.may_give(Role::from_auth_name(&row.role))))
	{
		organization_rows(&directory)
			.close_invitation(invitation.id, InvitationOutcome::Revoked)
			.await?;
		log(
			tx,
			actor,
			"invitation.revoke",
			organization_id,
			Some(format!("{} {}", invitation.id, invitation.email)),
		)
		.await?;
	}

	Ok(())
}

/// Writes `action` to the audit log for `organization`, by `actor`, or by
/// the system when an identity provider or a directory made the change.
async fn log(
	tx: &Tx,
	actor: Option<Id<Account>>,
	action: &str,
	organization: Id<Organization>,
	target: Option<String>,
) -> leptoskit_db::Result<()> {
	match actor {
		Some(account) => {
			audit::record(
				tx,
				&Actor::Person(account),
				action,
				Some(organization),
				None,
				target,
				CLIENT,
			)
			.await
		}
		None => audit::record_organization_system(tx, action, organization, None, target).await,
	}
}

/// A role as the console names it: auth's `member` is the cloud's viewer.
fn shown(role: &str) -> &'static str {
	match Role::from_auth_name(role) {
		Role::Owner => "owner",
		Role::Admin => "admin",
		Role::Developer => "developer",
		Role::Billing => "billing",
		Role::Viewer => "viewer",
		Role::Contributor => "contributor",
	}
}

/// How someone joined, for the audit log.
fn joined(how: Joining) -> &'static str {
	match how {
		Joining::Invitation { .. } => "by invitation",
		Joining::Domain => "through a verified domain",
		Joining::Request => "by request",
		Joining::SingleSignOn => "through single sign-on",
		Joining::Directory => "from the directory",
		_ => "",
	}
}

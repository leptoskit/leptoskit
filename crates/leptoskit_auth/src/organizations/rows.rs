//! The organization tables, written by the app's own code.

use leptoskit_db::Connection;
use leptoskit_db::Email;
use leptoskit_db::Id;
use leptoskit_db::Timestamp;

use super::checked_name;
use super::checked_slug;
use crate::Account;
use crate::AuthError;
use crate::Invitation;
use crate::InvitationOutcome;
use crate::Membership;
use crate::MembershipRequest;
use crate::NewInvitation;
use crate::NewMembership;
use crate::NewMembershipRequest;
use crate::NewOrganization;
use crate::Organization;
use crate::Result;
use crate::Session;

/// Organizations, members, and invitations, changed by the app's own code
/// on `connection`, in its own transaction: an app with its own API for
/// teams, as `LeptosKit` Cloud has for its command line, keeps them in
/// auth's tables this way, so single sign-on, directories, and domains
/// work on them too. The tables' rules let a request read only its own
/// memberships and write none, so `connection` is usually the request's
/// transaction acting as the system, from `Tx::system`.
///
/// Nothing here asks who may, records an event, or tells the app's
/// [`OnOrganization`](crate::OnOrganization): the app has made its own
/// checks, and keeps its own records. What people do through [`Auth`]'s
/// methods does all three, as [Clerk's Backend API](https://clerk.com/docs/reference/backend/organization/create-organization)
/// and [WorkOS's Organizations API](https://workos.com/docs/reference/organization)
/// stand beside their hosted screens.
///
/// [`Auth`]: crate::Auth
pub fn organization_rows<C: Connection>(connection: &C) -> OrganizationRows<'_, C> {
	OrganizationRows { connection }
}

/// The organization tables on a connection: [`organization_rows`].
#[derive(Debug)]
pub struct OrganizationRows<'c, C> {
	connection: &'c C,
}

impl<C: Connection> OrganizationRows<'_, C> {
	/// Makes an organization named `name` at `slug`, with `owner` as its
	/// owner.
	///
	/// # Errors
	///
	/// [`AuthError::InvalidName`]; [`AuthError::OrganizationRefused`] for a
	/// slug that isn't 2 to 48 lowercase letters, digits, and dashes;
	/// [`AuthError::SlugTaken`]; when the database fails.
	pub async fn create(&self, slug: &str, name: &str, owner: Id<Account>) -> Result<Organization> {
		let organization = NewOrganization {
			slug: checked_slug(slug)?,
			name: checked_name(name)?,
			image_url: None,
			created_by: Some(owner),
			require_sso: false,
			require_second_step: false,
			session_hours: None,
		}
		.insert(self.connection)
		.await
		.map_err(taken)?;
		self.add_member(organization.id, owner, crate::OWNER_ROLE)
			.await?;
		Ok(organization)
	}

	/// Gives `organization` the slug `slug` and the name `name`.
	///
	/// # Errors
	///
	/// As [`OrganizationRows::create`].
	pub async fn rename(
		&self,
		organization: Id<Organization>,
		slug: &str,
		name: &str,
	) -> Result<()> {
		let slug = checked_slug(slug)?;
		let name = checked_name(name)?;
		Organization::update()
			.filter(|row| row.id.eq(organization))
			.set(|row| row.slug, slug)
			.set(|row| row.name, name)
			.run(self.connection)
			.await
			.map_err(taken)?;
		Ok(())
	}

	/// Deletes `organization`, with its memberships, invitations, domains,
	/// and connections. The app's rows that point at it go as their foreign
	/// keys say.
	///
	/// # Errors
	///
	/// When the database fails.
	pub async fn delete(&self, organization: Id<Organization>) -> Result<()> {
		Organization::query()
			.filter(|row| row.id.eq(organization))
			.delete(self.connection)
			.await?;
		Ok(())
	}

	/// Puts `account` in `organization` with `role`, forgetting their
	/// request to join or its refusal.
	///
	/// # Errors
	///
	/// [`AuthError::Db`] with a conflict when they're in it already; when the
	/// database fails.
	pub async fn add_member(
		&self,
		organization: Id<Organization>,
		account: Id<Account>,
		role: &str,
	) -> Result<Membership> {
		forget_request(self.connection, organization, account).await?;
		Ok(NewMembership {
			organization_id: organization,
			account_id: account,
			role: role.to_owned(),
		}
		.insert(self.connection)
		.await?)
	}

	/// Gives the member `membership` the role `role`.
	///
	/// # Errors
	///
	/// When the database fails.
	pub async fn set_role(&self, membership: Id<Membership>, role: &str) -> Result<()> {
		Membership::update()
			.filter(|row| row.id.eq(membership))
			.set(|row| row.role, role.to_owned())
			.run(self.connection)
			.await?;
		Ok(())
	}

	/// Ends `membership`: its holder's sessions stop working in the
	/// organization, and its domains stop offering it to them until an
	/// invitation, as when someone who manages its members removes them.
	///
	/// # Errors
	///
	/// When the database fails.
	pub async fn remove_member(&self, membership: &Membership) -> Result<()> {
		end_membership(self.connection, membership).await?;
		turn_away(
			self.connection,
			membership.organization_id,
			membership.account_id,
		)
		.await
	}

	/// Keeps an invitation to `organization` for `email`, joining with
	/// `role`, whose link's token hashes to `token_hash` (its SHA-256, as
	/// auth's own invitations keep it, so either's link page reads the
	/// other's), until `expires_at`. The app sends it.
	///
	/// # Errors
	///
	/// When the database fails, or another invitation has that hash.
	pub async fn invite(&self, invitation: InvitationRow<'_>) -> Result<Invitation> {
		Ok(NewInvitation {
			organization_id: invitation.organization,
			email: invitation.email.clone(),
			role: invitation.role.to_owned(),
			token_hash: invitation.token_hash.to_vec(),
			expires_at: invitation.expires_at,
			invited_by: invitation.invited_by,
			closed_at: None,
			outcome: None,
		}
		.insert(self.connection)
		.await?)
	}

	/// Closes `invitation` with `outcome`, if it's still open: its link
	/// stops working. Whether it was open.
	///
	/// # Errors
	///
	/// When the database fails.
	pub async fn close_invitation(
		&self,
		invitation: Id<Invitation>,
		outcome: InvitationOutcome,
	) -> Result<bool> {
		close(self.connection, invitation, outcome).await
	}
}

/// An invitation for [`OrganizationRows::invite`].
#[derive(Clone, Copy, Debug)]
pub struct InvitationRow<'a> {
	/// The organization it's to.
	pub organization: Id<Organization>,
	/// The address it's for, trimmed and lowercased.
	pub email: &'a Email,
	/// The role joining gives.
	pub role: &'a str,
	/// The SHA-256 of its link's token.
	pub token_hash: &'a [u8],
	/// When its link stops working.
	pub expires_at: Timestamp,
	/// Who sent it.
	pub invited_by: Option<Id<Account>>,
}

/// A unique violation on a slug as [`AuthError::SlugTaken`].
pub(super) fn taken(error: leptoskit_db::DbError) -> AuthError {
	if error.is_conflict() {
		AuthError::SlugTaken
	} else {
		error.into()
	}
}

/// Ends `membership`, and stops its holder's sessions working in its
/// organization.
pub(super) async fn end_membership(
	connection: &impl Connection,
	membership: &Membership,
) -> Result<()> {
	Membership::query()
		.filter(|row| row.id.eq(membership.id))
		.delete(connection)
		.await?;
	Session::update()
		.filter(|row| {
			row.account_id.eq(membership.account_id)
				& row.organization_id.eq(Some(membership.organization_id))
		})
		.set(|row| row.organization_id, None)
		.run(connection)
		.await?;
	Ok(())
}

/// Closes `invitation` with `outcome`, if it's still open. Whether it was.
pub(super) async fn close(
	connection: &impl Connection,
	invitation: Id<Invitation>,
	outcome: InvitationOutcome,
) -> Result<bool> {
	Ok(Invitation::update()
		.filter(|row| row.id.eq(invitation) & row.closed_at.is_null())
		.set(|row| row.closed_at, Some(leptoskit_db::now()))
		.set(|row| row.outcome, Some(outcome))
		.run(connection)
		.await?
		> 0)
}

/// Stops `organization`'s domains offering it to `account`, until an
/// invitation: someone declined or removed isn't offered it again.
pub(super) async fn turn_away(
	connection: &impl Connection,
	organization: Id<Organization>,
	account: Id<Account>,
) -> Result<()> {
	let now = leptoskit_db::now();
	let closed = MembershipRequest::update()
		.filter(|row| row.organization_id.eq(organization) & row.account_id.eq(account))
		.set(|row| row.closed_at, Some(now))
		.run(connection)
		.await?;

	if closed == 0 {
		NewMembershipRequest {
			organization_id: organization,
			account_id: account,
			email: None,
			closed_at: Some(now),
		}
		.insert(connection)
		.await?;
	}

	Ok(())
}

/// Forgets `account`'s request to join `organization`, or its refusal, as
/// they join.
pub(super) async fn forget_request(
	connection: &impl Connection,
	organization: Id<Organization>,
	account: Id<Account>,
) -> Result<()> {
	MembershipRequest::query()
		.filter(|row| row.organization_id.eq(organization) & row.account_id.eq(account))
		.delete(connection)
		.await?;
	Ok(())
}

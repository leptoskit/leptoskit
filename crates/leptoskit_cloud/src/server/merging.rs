//! What merging an account away does to the control plane's own rows.
//! `leptoskit_auth` moves the login and deletes the account itself, with
//! its sessions, passkeys and the CLI's tokens; Cloud keeps people without
//! a foreign key, so this resolves the rows that name the absorbed account
//! in the merge's transaction, or they would be left pointing at a dead
//! account whose tokens, memberships and organisations nobody could
//! revoke, leave, or own:
//!
//! - its API tokens stop, and so do the invitations it had sent that
//!   nobody accepted yet;
//! - in each organisation it was in, its membership and its role move to
//!   the survivor, unless the survivor is already in, whose role stands
//!   when it's the stronger one, so no organisation is left without a
//!   living owner; and so do its roles on projects, by the same rule;
//! - its personal organisation carries on as a team's, since the survivor
//!   already has one of their own;
//! - and its operator, cloud grant, and waitlist rows move to the
//!   survivor, or go when the survivor has one already.
//!
//! The audit log keeps naming the absorbed account by its ID, as it does
//! after anyone leaves.

use leptoskit_auth::Account;
use leptoskit_auth::Invitation;
use leptoskit_auth::InvitationOutcome;
use leptoskit_auth::Membership;
use leptoskit_auth::OnMerge;
use leptoskit_auth::organization_rows;
use leptoskit_db::Id;
use leptoskit_db::Tx;
use leptoskit_db::merge::TableName;

use super::audit;
use super::audit::Actor;
use super::organizations::writing;
use crate::access::Role;
use crate::tables::ApiToken;
use crate::tables::CloudAdmission;
use crate::tables::Operator;
use crate::tables::Tenant;

/// Where the audit log says these changes came from.
const CLIENT: &str = "account merge";

/// The control plane's part in merging an account away, for
/// `AuthBuilder::on_merge`.
pub(crate) struct Merging;

impl OnMerge for Merging {
	async fn merge_profile(
		tx: &Tx,
		survivor: Id<Account>,
		absorbed: Id<Account>,
	) -> leptoskit_auth::Result<()> {
		let actor = Actor::Person(survivor);
		let now = leptoskit_db::now();
		let directory = writing(tx)?;
		let rows = organization_rows(&directory);

		// Its tokens stop: the merge proves the survivor is the person, but
		// each token stays a credential the other account minted, to be
		// minted again here as one's own.
		ApiToken::update()
			.filter(|token| token.created_by.eq(absorbed) & token.revoked_at.is_null())
			.set(|token| token.revoked_at, Some(now))
			.run(tx)
			.await?;

		// The invitations it had sent that nobody accepted yet stop with it.
		let sent = Invitation::query()
			.filter(|row| row.invited_by.eq(Some(absorbed)) & row.closed_at.is_null())
			.all(&directory)
			.await?;

		for invitation in sent {
			rows.close_invitation(invitation.id, InvitationOutcome::Revoked)
				.await?;
		}

		// Its memberships and their roles move to the survivor, except
		// where the survivor is already in: their own membership keeps,
		// with the stronger of the two roles.
		let memberships = Membership::query()
			.filter(|row| row.account_id.eq(absorbed))
			.order_by(|row| row.created_at.asc())
			.all(&directory)
			.await?;

		for membership in memberships {
			let organization_id = membership.organization_id;
			let absorbed_role = Role::from_auth_name(&membership.role);
			let theirs = Membership::query()
				.filter(|row| row.organization_id.eq(organization_id) & row.account_id.eq(survivor))
				.first(&directory)
				.await?;

			let kept = if let Some(theirs) = theirs {
				let theirs_role = Role::from_auth_name(&theirs.role);
				let role = stronger(theirs_role, absorbed_role);

				if role != theirs_role {
					rows.set_role(theirs.id, role.auth_name()).await?;
				}

				theirs.id
			} else {
				rows.add_member(organization_id, survivor, absorbed_role.auth_name())
					.await?
					.id
			};

			// Its roles on projects go with the membership, so they move
			// before it ends.
			super::project_access::hand_over(tx, membership.id, kept).await?;
			rows.remove_member(&membership).await?;

			// Its personal organisation carries on as a team's: the
			// survivor has one of their own.
			// The absorbed account's picture was its logo, and it doesn't
			// stay as the team's.
			let personal = Tenant::update()
				.filter(|row| row.id.eq(organization_id) & row.personal_owner.eq(Some(absorbed)))
				.set(|row| row.personal_owner, None)
				.run(tx)
				.await?;

			if personal > 0 {
				super::pictures::forget_personal(tx, &actor, organization_id, CLIENT).await?;
			}

			audit::record(
				tx,
				&actor,
				"member.merge",
				Some(organization_id),
				None,
				Some(absorbed.to_string()),
				CLIENT,
			)
			.await?;
		}

		// What it was here by itself moves with it, or goes when the
		// survivor has one already.
		move_alone(tx, survivor, absorbed).await?;

		Ok(())
	}

	/// Nothing in Cloud's schema moves by the app's own code, so no table
	/// is marked `custom` and this is never called.
	#[allow(
		clippy::unused_async_trait_impl,
		reason = "the trait's method is async; there is nothing to await"
	)]
	async fn merge_custom(
		_tx: &Tx,
		_table: &TableName,
		_survivor: Id<Account>,
		_absorbed: Id<Account>,
	) -> leptoskit_auth::Result<()> {
		Ok(())
	}
}

/// The stronger of the two roles: the one that may give the other.
fn stronger(left: Role, right: Role) -> Role {
	if left.may_give(right) { left } else { right }
}

/// Moves the absorbed account's operator and cloud admission rows to the
/// survivor, merging or dropping duplicates since those are one per account.
async fn move_alone(
	tx: &Tx,
	survivor: Id<Account>,
	absorbed: Id<Account>,
) -> leptoskit_db::Result<()> {
	let operator = Operator::query()
		.filter(|row| row.account_id.eq(absorbed))
		.first(tx)
		.await?;

	if let Some(operator) = operator {
		let theirs = Operator::query()
			.filter(|row| row.account_id.eq(survivor))
			.first(tx)
			.await?;

		if theirs.is_some() {
			operator.destroy(tx).await?;
		} else {
			Operator::update()
				.filter(|row| row.id.eq(operator.id))
				.set(|row| row.account_id, survivor)
				.run(tx)
				.await?;
		}

		audit::record_system(tx, "operator.merge", Some(absorbed.to_string())).await?;
	}

	let admission = CloudAdmission::query()
		.filter(|row| row.account_id.eq(absorbed))
		.first(tx)
		.await?;

	if let Some(admission) = admission {
		let theirs = CloudAdmission::query()
			.filter(|row| row.account_id.eq(survivor))
			.first(tx)
			.await?;

		if let Some(mut theirs) = theirs {
			// Keep admission if either account was already admitted.
			if theirs.admitted_at.is_none() && admission.admitted_at.is_some() {
				theirs.admitted_at = admission.admitted_at;
				theirs.admitted_by = admission.admitted_by;
				theirs.save(tx).await?;
			}

			admission.destroy(tx).await?;
		} else {
			CloudAdmission::update()
				.filter(|row| row.id.eq(admission.id))
				.set(|row| row.account_id, survivor)
				.run(tx)
				.await?;
		}
	}

	Ok(())
}

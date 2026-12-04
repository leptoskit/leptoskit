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
//!   living owner;
//! - its personal organisation carries on as a team's, since the survivor
//!   already has one of their own;
//! - and its operator, cloud grant, and waitlist rows move to the
//!   survivor, or go when the survivor has one already.
//!
//! The audit log keeps naming the absorbed account by its ID, as it does
//! after anyone leaves.

use leptoskit_auth::Account;
use leptoskit_auth::OnMerge;
use leptoskit_db::Id;
use leptoskit_db::Tx;
use leptoskit_db::merge::TableName;

use super::audit;
use super::audit::Actor;
use crate::access::Role;
use crate::tables::ApiToken;
use crate::tables::CloudGrant;
use crate::tables::Invitation;
use crate::tables::Membership;
use crate::tables::Operator;
use crate::tables::Organization;
use crate::tables::WaitlistEntry;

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

		// Its tokens stop: the merge proves the survivor is the person, but
		// each token stays a credential the other account minted, to be
		// minted again here as one's own.
		ApiToken::update()
			.filter(|token| token.created_by.eq(absorbed) & token.revoked_at.is_null())
			.set(|token| token.revoked_at, Some(now))
			.run(tx)
			.await?;

		// The invitations it had sent that nobody accepted yet stop with it.
		Invitation::update()
			.filter(|row| {
				row.invited_by.eq(absorbed) & row.accepted_at.is_null() & row.revoked_at.is_null()
			})
			.set(|row| row.revoked_at, Some(now))
			.run(tx)
			.await?;

		// Its memberships and their roles move to the survivor, except
		// where the survivor is already in: their own membership keeps,
		// with the stronger of the two roles.
		let memberships = Membership::query()
			.filter(|row| row.account_id.eq(absorbed))
			.order_by(|row| row.created_at.asc())
			.all(tx)
			.await?;

		for membership in memberships {
			let organization_id = membership.organization_id;
			let theirs = Membership::query()
				.filter(|row| row.organization_id.eq(organization_id) & row.account_id.eq(survivor))
				.first(tx)
				.await?;

			match theirs {
				Some(theirs) => {
					let role = stronger(theirs.role, membership.role);

					if role != theirs.role {
						Membership::update()
							.filter(|row| row.id.eq(theirs.id))
							.set(|row| row.role, role)
							.run(tx)
							.await?;
					}

					membership.destroy(tx).await?;
				}
				None => {
					Membership::update()
						.filter(|row| row.id.eq(membership.id))
						.set(|row| row.account_id, survivor)
						.run(tx)
						.await?;
				}
			}

			// Its personal organisation carries on as a team's: the
			// survivor has one of their own.
			Organization::update()
				.filter(|row| row.id.eq(organization_id) & row.personal_owner.eq(Some(absorbed)))
				.set(|row| row.personal_owner, None)
				.run(tx)
				.await?;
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

/// Moves the absorbed account's operator, cloud grant, and waitlist rows
/// to the survivor, destroying each when the survivor has one already,
/// since those are one per account.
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

	let grant = CloudGrant::query()
		.filter(|row| row.account_id.eq(absorbed))
		.first(tx)
		.await?;

	if let Some(grant) = grant {
		let theirs = CloudGrant::query()
			.filter(|row| row.account_id.eq(survivor))
			.first(tx)
			.await?;

		if theirs.is_some() {
			grant.destroy(tx).await?;
		} else {
			CloudGrant::update()
				.filter(|row| row.id.eq(grant.id))
				.set(|row| row.account_id, survivor)
				.run(tx)
				.await?;
		}
	}

	let waitlist = WaitlistEntry::query()
		.filter(|row| row.account_id.eq(absorbed))
		.first(tx)
		.await?;

	if let Some(waitlist) = waitlist {
		let theirs = WaitlistEntry::query()
			.filter(|row| row.account_id.eq(survivor))
			.first(tx)
			.await?;

		if theirs.is_some() {
			waitlist.destroy(tx).await?;
		} else {
			WaitlistEntry::update()
				.filter(|row| row.id.eq(waitlist.id))
				.set(|row| row.account_id, survivor)
				.run(tx)
				.await?;
		}
	}

	Ok(())
}

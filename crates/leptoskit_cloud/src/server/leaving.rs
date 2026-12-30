//! What deleting an account does to the control plane's own rows.
//! `leptoskit_auth` deletes the account itself, with its sessions, passkeys
//! and the CLI's tokens; Cloud keeps people without a foreign key, so this
//! deals with their organisations first, in the same transaction, or
//! refuses, and then nothing is deleted:
//!
//! - an organisation only they are in goes with them, once it has no
//!   projects (which run on clusters, so they're deleted the usual way
//!   first) and no subscription that will charge again;
//! - they leave one others are in, once someone else is an owner of it,
//!   and their tokens and the invitations they sent there stop;
//! - and they stop being an operator, once someone else is one.
//!
//! A refusal names everything that has to happen first in one sentence, so
//! the person sees all of it at once. The audit log keeps naming them by
//! their account's ID, as it does after anyone leaves.

use leptoskit_auth::Account;
use leptoskit_auth::AuthError;
use leptoskit_auth::Invitation;
use leptoskit_auth::InvitationOutcome;
use leptoskit_auth::Membership;
use leptoskit_auth::OnDeleteAccount;
use leptoskit_auth::Organization;
use leptoskit_auth::organization_rows;
use leptoskit_db::Id;
use leptoskit_db::Tx;

use super::audit;
use super::audit::Actor;
use super::organizations::Directory as _;
use super::organizations::Org;
use super::organizations::writing;
use crate::access::Role;
use crate::billing::SubscriptionStatus;
use crate::tables::ApiToken;
use crate::tables::BillingAccount;
use crate::tables::CloudAdmission;
use crate::tables::Operator;
use crate::tables::Project;
use crate::tables::Tenant;

/// Where the audit log says these changes came from.
const CLIENT: &str = "account deletion";

/// The control plane's part in deleting an account, for
/// `AuthBuilder::on_delete_account`.
pub(crate) struct Leaving;

impl OnDeleteAccount for Leaving {
	async fn on_delete_account(tx: &Tx, account: Id<Account>) -> leptoskit_auth::Result<()> {
		let plan = plan(tx, account).await?;

		if !plan.first.is_empty() {
			return Err(AuthError::delete_refused(format!(
				"before your account can go, {}",
				and_list(&plan.first)
			)));
		}

		carry_out(tx, account, plan).await?;
		Ok(())
	}
}

/// What deleting the account would do, or what has to happen first.
#[derive(Default)]
struct Plan {
	/// What the person has to do first, as clauses such as "delete the
	/// projects web and api in ana".
	first: Vec<String>,
	/// Organisations only they are in, which go with them.
	delete: Vec<Org>,
	/// Their memberships of organisations others stay in.
	leave: Vec<Membership>,
	/// Whether they're an operator, with someone else to carry on.
	operator: Option<Operator>,
}

async fn plan(tx: &Tx, account: Id<Account>) -> leptoskit_db::Result<Plan> {
	let mut plan = Plan::default();
	let directory = tx.directory()?;
	let memberships = Membership::query()
		.filter(|row| row.account_id.eq(account))
		.order_by(|row| row.created_at.asc())
		.all(&directory)
		.await?;

	for membership in memberships {
		let organization_id = membership.organization_id;
		let Some(organization) = Org::find(tx, organization_id).await? else {
			continue;
		};
		let others = Membership::query()
			.filter(|row| row.organization_id.eq(organization_id) & row.account_id.ne(account))
			.all(&directory)
			.await?;

		if !others.is_empty() {
			let owner = |row: &Membership| Role::from_auth_name(&row.role) == Role::Owner;
			let another_owner = others.iter().any(owner);

			if owner(&membership) && !another_owner {
				plan.first.push(format!(
					"make someone else an owner of {}",
					organization.slug
				));
			} else {
				plan.leave.push(membership);
			}

			continue;
		}

		let first = before_deleting(tx, &organization).await?;
		let ready = first.is_empty();
		plan.first.extend(first);

		if ready {
			plan.delete.push(organization);
		}
	}

	let operator = Operator::query()
		.filter(|row| row.account_id.eq(account))
		.first(tx)
		.await?;

	if let Some(operator) = operator {
		let others = Operator::query()
			.filter(|row| row.account_id.ne(account))
			.first(tx)
			.await?;

		if others.is_some() {
			plan.operator = Some(operator);
		} else {
			plan.first
				.push("make someone else an operator of this cloud".to_owned());
		}
	}

	Ok(plan)
}

/// What has to happen before `organization` can be deleted, as clauses
/// such as "delete the projects web and api in ana": its projects go
/// first, since they run on clusters, and so does a subscription that will
/// charge again. None when it can go now.
///
/// # Errors
///
/// When the database fails.
pub(crate) async fn before_deleting(
	tx: &Tx,
	organization: &Org,
) -> leptoskit_db::Result<Vec<String>> {
	let organization_id = organization.id;
	let mut first = Vec::new();
	let projects = Project::query()
		.filter(|row| row.organization_id.eq(organization_id))
		.all(tx)
		.await?;

	if !projects.is_empty() {
		let mut names: Vec<String> = projects.into_iter().map(|project| project.slug).collect();
		names.sort();
		first.push(format!(
			"delete the {} {} in {}",
			if names.len() == 1 {
				"project"
			} else {
				"projects"
			},
			and_list(&names),
			organization.slug
		));
	}

	if renews(tx, organization_id).await? {
		first.push(format!(
			"cancel the subscription of {} in the console's Billing",
			organization.slug
		));
	}

	Ok(first)
}

/// Whether `organization`'s subscription will charge again, on either
/// rail. One that ends when what's paid for runs out won't, and neither
/// will one that's over; one whose status this build doesn't know might.
async fn renews(tx: &Tx, organization: Id<Organization>) -> leptoskit_db::Result<bool> {
	let bill = BillingAccount::query()
		.filter(|row| row.organization_id.eq(organization))
		.first(tx)
		.await?;

	Ok(bill.is_some_and(|bill| {
		bill.cancel_at_period_end != Some(true)
			&& bill
				.status
				.as_deref()
				.is_some_and(|status| !SubscriptionStatus::parse(status).is_over())
	}))
}

async fn carry_out(tx: &Tx, account: Id<Account>, plan: Plan) -> leptoskit_auth::Result<()> {
	let actor = Actor::Person(account);
	let now = leptoskit_db::now();
	let directory = writing(tx)?;
	let rows = organization_rows(&directory);

	for membership in plan.leave {
		let organization_id = membership.organization_id;
		rows.remove_member(&membership).await?;
		// Their tokens and the invitations they sent stop with them.
		ApiToken::update()
			.filter(|token| {
				token.organization_id.eq(organization_id)
					& token.created_by.eq(account)
					& token.revoked_at.is_null()
			})
			.set(|token| token.revoked_at, Some(now))
			.run(tx)
			.await?;
		let sent = Invitation::query()
			.filter(|row| {
				row.organization_id.eq(organization_id)
					& row.invited_by.eq(Some(account))
					& row.closed_at.is_null()
			})
			.all(&directory)
			.await?;

		for invitation in sent {
			rows.close_invitation(invitation.id, InvitationOutcome::Revoked)
				.await?;
		}

		// Their personal organisation, if others are in it, carries on as
		// a team's.
		// Their picture was its logo, and it doesn't stay as the team's.
		let personal = Tenant::update()
			.filter(|row| row.id.eq(organization_id) & row.personal_owner.eq(Some(account)))
			.set(|row| row.personal_owner, None)
			.run(tx)
			.await?;

		if personal > 0 {
			super::pictures::forget_personal(tx, &actor, organization_id, CLIENT).await?;
		}

		audit::record(
			tx,
			&actor,
			"member.leave",
			Some(organization_id),
			None,
			Some(account.to_string()),
			CLIENT,
		)
		.await?;
	}

	for organization in plan.delete {
		let target = format!("{} {}", organization.id, organization.slug);
		let organization_id = organization.id;
		// Its memberships, invitations, tokens and bill go with it.
		rows.delete(organization_id).await?;
		audit::record(
			tx,
			&actor,
			"organization.delete",
			Some(organization_id),
			None,
			Some(target),
			CLIENT,
		)
		.await?;
	}

	if let Some(operator) = plan.operator {
		operator.destroy(tx).await?;
		audit::record_system(tx, "operator.revoke", Some(account.to_string())).await?;
	}

	CloudAdmission::query()
		.filter(|row| row.account_id.eq(account))
		.destroy(tx)
		.await?;
	Ok(())
}

/// `a`, `a and b`, or `a, b and c`.
pub(crate) fn and_list(items: &[String]) -> String {
	match items {
		[] => String::new(),
		[only] => only.clone(),
		[rest @ .., last] => format!("{} and {last}", rest.join(", ")),
	}
}

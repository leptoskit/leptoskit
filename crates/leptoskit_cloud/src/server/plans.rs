//! The plan an organisation is on, decided in one place, and the grants
//! that put an organisation on a plan without payment.
//!
//! An organisation is on, in order:
//!
//! 1. the plan of its [`PlanGrant`], while the grant hasn't ended;
//! 2. else the plan its subscription pays for, while that subscription isn't
//!    over ([`BillingAccount::subscribed_plan`]);
//! 3. else the plan everyone starts on.
//!
//! [`decide`] is that rule and [`settle`] writes it: once an organisation
//! is made, nothing else writes `organizations.plan`. So a subscription's
//! events can't take an organisation off a grant that hasn't ended, and a
//! grant ending can't take it off a subscription that still pays.
//!
//! Grants come from an operator ([`grant_plan`]), from a redeemed invite
//! that carries a plan ([`offer_invite_plan`]), or as the trial a new
//! personal organisation starts with when the control plane has one
//! ([`Trial`], [`start_trial`]). A grant that ends, on its date
//! ([`sweep`]) or revoked, is deleted; the audit log keeps what it was. A
//! person has one personal organisation, ever, so one trial.
//!
//! On a plan with a monthly price, nobody pays for usage beyond what the
//! plan includes while the organisation has a grant and no subscription
//! runs, so its spend cap is zero (`billing::CapBasis`). A plan priced by
//! agreement, with no monthly price, keeps the catalogue's own limits and
//! cap: that is how an operator gives an organisation no limits.

use std::collections::HashMap;

use leptoskit_auth::Account;
use leptoskit_db::Id;
use leptoskit_db::Timestamp;
use leptoskit_db::Tx;
use leptoskit_rpc as rpc;

use super::Services;
use super::audit;
use super::audit::Actor;
use super::identity::client;
use super::jobs;
use super::personal::STARTING_PLAN;
use super::services;
use crate::billing::GrantedPlan;
use crate::billing::SubscriptionStatus;
use crate::operator::MAX_GRANT_DAYS;
use crate::operator::MAX_GRANT_NOTE_LEN;
use crate::operator::PlanGrantSummary;
use crate::tables::BillingAccount;
use crate::tables::CloudInvite;
use crate::tables::CloudInviteRedemption;
use crate::tables::NewCloudInviteRedemption;
use crate::tables::NewPlanGrant;
use crate::tables::Organization;
use crate::tables::PlanGrant;

/// How many organisations one listing reads at once, below SQLite's limit
/// on bound parameters.
const ORGANIZATION_BATCH: usize = 500;

/// The trial every new personal organisation starts with: a grant of
/// `plan` for `days` days. The control plane refuses to start with a plan
/// its catalogue doesn't have.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Trial {
	/// A plan in the price catalogue, such as `pro`.
	pub plan: String,
	/// How many days it runs, `1..=3_650`.
	pub days: u32,
}

/// The plan an organisation with `grant` and `account` is on at `now`.
#[must_use]
pub(crate) fn decide<'a>(
	grant: Option<&'a PlanGrant>,
	account: Option<&'a BillingAccount>,
	now: Timestamp,
) -> &'a str {
	if let Some(grant) = grant.filter(|grant| is_live(grant, now)) {
		return &grant.plan;
	}

	account.and_then(subscribed).unwrap_or(STARTING_PLAN)
}

/// Whether `grant` hasn't ended at `now`.
fn is_live(grant: &PlanGrant, now: Timestamp) -> bool {
	grant.expires_at.is_none_or(|end| end > now)
}

/// The plan `account`'s subscription pays for, while it isn't over.
fn subscribed(account: &BillingAccount) -> Option<&str> {
	let status = SubscriptionStatus::parse(account.status.as_deref()?);

	if status.is_over() {
		return None;
	}

	account.subscribed_plan.as_deref()
}

/// Whether a subscription runs for `account`, a failed payment being
/// retried included: someone pays the bill.
#[must_use]
pub(crate) fn pays(account: &BillingAccount) -> bool {
	account
		.status
		.as_deref()
		.is_some_and(|status| SubscriptionStatus::parse(status).keeps_plan())
}

async fn grant_of(
	db: &impl leptoskit_db::Read,
	organization: Id<Organization>,
) -> leptoskit_db::Result<Option<PlanGrant>> {
	PlanGrant::query()
		.filter(|row| row.organization_id.eq(organization))
		.first(db)
		.await
}

async fn account_of(
	db: &impl leptoskit_db::Read,
	organization: Id<Organization>,
) -> leptoskit_db::Result<Option<BillingAccount>> {
	BillingAccount::query()
		.filter(|row| row.organization_id.eq(organization))
		.first(db)
		.await
}

/// Puts `organization` on the plan [`decide`] answers, when it isn't on
/// it, and answers the plan it was on before. When `organization` holds an
/// expired grant that hasn't been swept yet, deletes it and writes the same
/// `plan_grant.expire` audit entry the sweeper would so the two cannot
/// disagree. Only the plan column and any expired grant change here: the
/// caller does what a move means for it, such as bringing a cap down and
/// putting to sleep what the plan no longer allows.
///
/// # Errors
///
/// When the database fails.
pub(crate) async fn settle(
	tx: &Tx,
	organization: &mut Organization,
) -> leptoskit_db::Result<Option<String>> {
	settle_at(tx, organization, leptoskit_db::now()).await
}

async fn settle_at(
	tx: &Tx,
	organization: &mut Organization,
	now: Timestamp,
) -> leptoskit_db::Result<Option<String>> {
	let grant = grant_of(tx, organization.id).await?;
	let account = account_of(tx, organization.id).await?;
	let plan = decide(grant.as_ref(), account.as_ref(), now);

	let from = if plan == organization.plan {
		None
	} else {
		let from = std::mem::replace(&mut organization.plan, plan.to_owned());
		organization.save(tx).await?;
		Some(from)
	};

	if let Some(expired) = grant.filter(|grant| !is_live(grant, now)) {
		let ended = describe(&expired);
		expired.destroy(tx).await?;
		audit::record_organization_system(
			tx,
			"plan_grant.expire",
			organization.id,
			None,
			Some(format!("{ended}; now on {}", organization.plan)),
		)
		.await?;
	}

	Ok(from)
}

/// What a grant's beginning or end does once [`settle`] moved the plan: an
/// own cap above the new plan's is brought down where usage beyond the
/// plan isn't invoiced, environments the plan no longer allows are put to
/// sleep, and ones it allows again are woken. Nothing is deleted. Answers
/// whether workers should be woken.
async fn moved(tx: &Tx, services: &Services, organization: &Organization) -> rpc::Result<bool> {
	if let Some(mut account) = account_of(tx, organization.id).await? {
		let metered = super::billing::metered_billing(services.shipping(), Some(&account));
		super::subscriptions::clamp_cap_to_plan(
			tx,
			services,
			metered,
			&mut account,
			&organization.plan,
		)
		.await?;
	}

	let suspended = super::billing::suspend_for_plan_downgrade(tx, services, organization).await?;
	let resumed =
		super::billing::resume_eligible_for_organization(tx, services, organization).await?;
	Ok(suspended > 0 || resumed > 0)
}

/// What a new grant is.
struct Terms {
	plan: String,
	days: Option<u32>,
	trial: bool,
	note: String,
	granted_by: Option<Id<Account>>,
	invite: Option<Id<CloudInvite>>,
}

/// Puts `terms` on `organization` in place of any grant it has, and
/// settles its plan. Answers the grant, and the plan the organisation was
/// on before when it moved.
async fn put_in_tx(
	tx: &Tx,
	organization: &mut Organization,
	terms: Terms,
) -> leptoskit_db::Result<(PlanGrant, Option<String>)> {
	if let Some(existing) = grant_of(tx, organization.id).await? {
		existing.destroy(tx).await?;
	}

	let expires_at = terms
		.days
		.map(|days| leptoskit_db::now() + chrono::TimeDelta::days(i64::from(days)));
	let grant = NewPlanGrant {
		organization_id: organization.id,
		plan: terms.plan,
		expires_at,
		trial: terms.trial,
		note: terms.note,
		granted_by: terms.granted_by,
		invite_id: terms.invite,
	}
	.insert(tx)
	.await?;
	let from = settle(tx, organization).await?;
	Ok((grant, from))
}

/// [`put_in_tx`] inside a serializable RPC mutation, retrying on a concurrent
/// unique-key race on `plan_grants(organization_id)`.
async fn put(
	tx: &Tx,
	organization: &mut Organization,
	terms: Terms,
) -> rpc::Result<(PlanGrant, Option<String>)> {
	put_in_tx(tx, organization, terms)
		.await
		.map_err(super::retry_conflict)
}

/// Starts `organization`, a personal organisation made in `tx`, on the
/// control plane's trial, when it has one.
///
/// # Errors
///
/// When the database fails.
pub(crate) async fn start_trial(
	tx: &Tx,
	services: &Services,
	organization: &mut Organization,
) -> leptoskit_db::Result<()> {
	let Some(trial) = &services.shipping().trial else {
		return Ok(());
	};

	put_in_tx(
		tx,
		organization,
		Terms {
			plan: trial.plan.clone(),
			days: Some(trial.days),
			trial: true,
			note: String::new(),
			granted_by: None,
			invite: None,
		},
	)
	.await?;
	audit::record_organization_system(
		tx,
		"plan_grant.trial",
		organization.id,
		None,
		Some(format!("{} for {} days", trial.plan, trial.days)),
	)
	.await
}

/// The plan `invite` grants when it is redeemed: the one it carries,
/// while the catalogue still has it. A plan taken out of the catalogue
/// since the invite was issued would leave the organisation unpriced, and
/// so unlimited.
#[must_use]
pub(crate) fn carried<'a>(services: &Services, invite: &'a CloudInvite) -> Option<&'a str> {
	let plan = invite.plan.as_deref()?;
	services
		.shipping()
		.catalogue
		.as_ref()
		.and_then(|catalogue| catalogue.plan(plan))
		.map(|_| plan)
}

/// Whether `account` has already redeemed `invite`, recorded permanently so
/// expiry or revocation of a plan grant never lets the same account redeem
/// the same invite again.
///
/// # Errors
///
/// When the database fails.
pub(crate) async fn redeemed_by(
	tx: &Tx,
	account: Id<Account>,
	invite: Id<CloudInvite>,
) -> leptoskit_db::Result<bool> {
	CloudInviteRedemption::query()
		.filter(|row| row.invite_id.eq(invite) & row.account_id.eq(account))
		.exists(tx)
		.await
}

/// Records permanently that `account` redeemed `invite`, retrying on a
/// concurrent unique-key race.
///
/// # Errors
///
/// [`rpc::Error::Contended`] on a concurrent insert of the same pair, or
/// when the database fails.
pub(crate) async fn record_redemption(
	tx: &Tx,
	invite: Id<CloudInvite>,
	account: Id<Account>,
) -> rpc::Result<()> {
	NewCloudInviteRedemption {
		invite_id: invite,
		account_id: account,
	}
	.insert(tx)
	.await
	.map_err(super::retry_conflict)?;
	Ok(())
}

/// Whether an invite's or admission's plan may be placed on an organisation
/// holding `grant` and `account` at `now`: replaces a trial or an expired
/// unswept grant, never a live operator or invite grant, and never over a
/// running subscription.
fn may_replace(
	grant: Option<&PlanGrant>,
	account: Option<&BillingAccount>,
	now: Timestamp,
) -> bool {
	if account.is_some_and(pays) {
		return false;
	}

	grant.is_none_or(|grant| grant.trial || !is_live(grant, now))
}

/// Outcome of offering an invite's carried plan to an organisation.
pub(crate) enum OfferOutcome {
	/// The invite carries no catalogued plan.
	NoPlan,
	/// The invite's plan was granted to the organisation.
	Applied { woke: bool },
	/// The organisation already holds a live non-trial grant or a running
	/// subscription on `current_plan`, so `invite_plan` was not applied.
	KeptExisting {
		current_plan: String,
		invite_plan: String,
	},
}

/// Offers `organization` the plan `invite` [`carried`]. Replaces a trial or
/// an expired unswept grant, never replaces a live operator or invite grant,
/// and is never applied over a running subscription.
///
/// # Errors
///
/// [`rpc::Error::Contended`] on a concurrent grant race, or when the
/// database fails.
pub(crate) async fn offer_invite_plan(
	tx: &Tx,
	services: &Services,
	organization: &mut Organization,
	invite: &CloudInvite,
) -> rpc::Result<OfferOutcome> {
	let Some(plan) = carried(services, invite) else {
		return Ok(OfferOutcome::NoPlan);
	};

	let now = leptoskit_db::now();
	let existing = grant_of(tx, organization.id).await?;
	let account = account_of(tx, organization.id).await?;

	if !may_replace(existing.as_ref(), account.as_ref(), now) {
		return Ok(OfferOutcome::KeptExisting {
			current_plan: decide(existing.as_ref(), account.as_ref(), now).to_owned(),
			invite_plan: plan.to_owned(),
		});
	}

	let (_, from) = put(
		tx,
		organization,
		Terms {
			plan: plan.to_owned(),
			days: invite.plan_days.and_then(|days| u32::try_from(days).ok()),
			trial: false,
			note: invite.note.clone(),
			granted_by: Some(invite.issued_by),
			invite: Some(invite.id),
		},
	)
	.await?;
	let woke = match from {
		Some(_) => moved(tx, services, organization).await?,
		None => false,
	};
	Ok(OfferOutcome::Applied { woke })
}

/// The live grant `organization` has, for the billing page: its plan, when it
/// ends, whether it is the trial, and whether nothing pays for usage beyond
/// what the plan includes. An expired grant that has not been swept is not
/// reported.
///
/// # Errors
///
/// When the database fails.
pub(crate) async fn granted(
	db: &impl leptoskit_db::Read,
	services: &Services,
	organization: Id<Organization>,
	account: Option<&BillingAccount>,
) -> leptoskit_db::Result<Option<GrantedPlan>> {
	let now = leptoskit_db::now();
	let Some(grant) = grant_of(db, organization)
		.await?
		.filter(|grant| is_live(grant, now))
	else {
		return Ok(None);
	};
	let priced = services
		.shipping()
		.catalogue
		.as_ref()
		.and_then(|catalogue| catalogue.plan(&grant.plan))
		.is_some_and(|plan| plan.monthly.is_some());
	Ok(Some(GrantedPlan {
		plan: grant.plan,
		expires_at: grant.expires_at,
		trial: grant.trial,
		unbilled: priced && !account.is_some_and(pays),
	}))
}

/// Ends every grant past its date, up to a sweep's batch, and puts each
/// organisation back on the plan [`decide`] answers. Answers how many
/// ended, and whether workers should be woken.
///
/// # Errors
///
/// When the database fails.
pub(crate) async fn sweep(services: &Services) -> rpc::Result<(u32, bool)> {
	let now = leptoskit_db::now();
	let ended = PlanGrant::query()
		.filter(|row| row.expires_at.lte(now))
		.order_by(|row| row.expires_at.asc())
		.limit(services.shipping().settings.sweep_batch())
		.all(services.db())
		.await?;
	let mut count = 0;
	let mut wake = false;

	for candidate in ended {
		let id = candidate.id;
		let owned = services.clone();
		let outcome = jobs::serializable(services.db(), move |tx| {
			let services = owned.clone();
			Box::pin(async move { end(tx, &services, id).await })
		})
		.await?;

		if let Some(woke) = outcome {
			count += 1;
			wake |= woke;
		}
	}

	Ok((count, wake))
}

/// Ends the grant `id`, when it is still there and past its date. Answers
/// `None` when it isn't, else whether workers should be woken.
async fn end(tx: &Tx, services: &Services, id: Id<PlanGrant>) -> rpc::Result<Option<bool>> {
	let now = leptoskit_db::now();
	let Some(grant) = PlanGrant::query()
		.filter(|row| row.id.eq(id) & row.expires_at.lte(now))
		.first(tx)
		.await?
	else {
		return Ok(None);
	};
	let organization_id = grant.organization_id;
	let mut organization = Organization::query()
		.filter(|row| row.id.eq(organization_id))
		.one(tx)
		.await?;
	let woke = match settle_at(tx, &mut organization, now).await? {
		Some(_) => moved(tx, services, &organization).await?,
		None => false,
	};
	Ok(Some(woke))
}

/// A grant, for the audit log: its plan, whether it is the trial, and its
/// ID.
fn describe(grant: &PlanGrant) -> String {
	let kind = if grant.trial { " trial" } else { "" };
	format!("{}{kind} ({})", grant.plan, grant.id)
}

fn summary(grant: &PlanGrant, organization: &str) -> PlanGrantSummary {
	PlanGrantSummary {
		id: grant.id.uuid(),
		organization: organization.to_owned(),
		plan: grant.plan.clone(),
		expires_at: grant.expires_at,
		trial: grant.trial,
		note: grant.note.clone(),
		granted_by: grant.granted_by.map(|id| id.uuid()),
		invite: grant.invite_id.map(|id| id.uuid()),
		created_at: grant.created_at,
	}
}

/// The organisation `slug` names.
async fn organization_named(db: &impl leptoskit_db::Read, slug: &str) -> rpc::Result<Organization> {
	Organization::query()
		.filter(|row| row.slug.eq(slug))
		.first(db)
		.await?
		.ok_or_else(|| {
			rpc::Error::not_found(format!(
				"organization_not_found: there is no `{}` organisation",
				super::shown(slug)
			))
		})
}

/// `plan` as the catalogue spells it.
///
/// # Errors
///
/// `Conflict` (`unpriced`) without a catalogue; `NotFound`
/// (`plan_not_found`) for a plan it doesn't have.
pub(crate) fn catalogued(services: &Services, plan: &str) -> rpc::Result<String> {
	let Some(catalogue) = &services.shipping().catalogue else {
		return Err(rpc::Error::conflict(
			"unpriced: this cloud wasn't given a price catalogue, so it has no plans to grant",
		));
	};
	catalogue
		.plan(plan)
		.map(|plan| plan.id.as_str().to_owned())
		.ok_or_else(|| {
			rpc::Error::not_found(format!(
				"plan_not_found: this cloud has no `{}` plan",
				super::shown(plan)
			))
		})
}

/// `days`, when it is a grant's length.
///
/// # Errors
///
/// `Invalid` (`invalid_days`) outside `1..=MAX_GRANT_DAYS`.
pub(crate) fn check_days(days: Option<u32>) -> rpc::Result<()> {
	match days {
		Some(days) if !(1..=MAX_GRANT_DAYS).contains(&days) => {
			Err(rpc::Error::invalid(format!(
				"invalid_days: a grant runs between 1 and {MAX_GRANT_DAYS} days"
			)))
		}
		_ => Ok(()),
	}
}

/// `until` for the audit log.
fn until(expires_at: Option<Timestamp>) -> String {
	expires_at.map_or_else(
		|| "until revoked".to_owned(),
		|end| format!("until {}", end.format("%Y-%m-%d %H:%M UTC")),
	)
}

pub(crate) async fn grant_plan(
	cx: &rpc::MutationCx,
	organization: &str,
	plan: &str,
	days: Option<u32>,
	note: String,
) -> rpc::Result<PlanGrantSummary> {
	let operator = super::operator::operator(cx.tx(), cx.context()).await?;
	let services = services(cx.context())?;
	let plan = catalogued(services, plan)?;
	check_days(days)?;
	let note = super::operator::check_note(&note, MAX_GRANT_NOTE_LEN)?;
	let mut organization = organization_named(cx.tx(), organization).await?;
	let replaced = grant_of(cx.tx(), organization.id)
		.await?
		.map(|grant| describe(&grant));
	let (grant, from) = put(
		cx.tx(),
		&mut organization,
		Terms {
			plan,
			days,
			trial: false,
			note,
			granted_by: Some(operator),
			invite: None,
		},
	)
	.await?;
	let woke = match &from {
		Some(_) => moved(cx.tx(), services, &organization).await?,
		None => false,
	};
	let granted = format!("{} {}", describe(&grant), until(grant.expires_at));
	let target = match replaced {
		Some(replaced) => format!("{granted}; replaced {replaced}"),
		None => granted,
	};
	audit::record(
		cx.tx(),
		&Actor::Person(operator),
		"plan_grant.grant",
		Some(organization.id),
		None,
		Some(target),
		&client(cx.context()),
	)
	.await?;

	if woke {
		let waker = services.clone();
		cx.after_commit(async move { jobs::wake(&waker) });
	}

	Ok(summary(&grant, &organization.slug))
}

pub(crate) async fn revoke_plan_grant(
	cx: &rpc::MutationCx,
	organization: &str,
) -> rpc::Result<PlanGrantSummary> {
	let operator = super::operator::operator(cx.tx(), cx.context()).await?;
	let services = services(cx.context())?;
	let mut organization = organization_named(cx.tx(), organization).await?;
	let grant = grant_of(cx.tx(), organization.id).await?.ok_or_else(|| {
		rpc::Error::not_found(format!(
			"grant_not_found: `{}` has no plan grant",
			organization.slug
		))
	})?;
	let revoked = summary(&grant, &organization.slug);
	let described = describe(&grant);
	grant.destroy(cx.tx()).await?;
	let woke = match settle(cx.tx(), &mut organization).await? {
		Some(_) => moved(cx.tx(), services, &organization).await?,
		None => false,
	};
	audit::record(
		cx.tx(),
		&Actor::Person(operator),
		"plan_grant.revoke",
		Some(organization.id),
		None,
		Some(format!("{described}; now on {}", organization.plan)),
		&client(cx.context()),
	)
	.await?;

	if woke {
		let waker = services.clone();
		cx.after_commit(async move { jobs::wake(&waker) });
	}

	Ok(revoked)
}

pub(crate) async fn plan_grants(cx: &rpc::QueryCx) -> rpc::Result<Vec<PlanGrantSummary>> {
	super::operator::operator(cx.db(), cx.context()).await?;
	let mut grants = PlanGrant::query().all(cx.db()).await?;
	grants.sort_by_key(|grant| {
		(
			grant.expires_at.is_none(),
			grant.expires_at,
			grant.created_at,
		)
	});
	let ids: Vec<Id<Organization>> = grants.iter().map(|grant| grant.organization_id).collect();
	let mut slugs: HashMap<Id<Organization>, String> = HashMap::with_capacity(ids.len());

	for chunk in ids.chunks(ORGANIZATION_BATCH) {
		for organization in Organization::query()
			.filter(|row| row.id.in_list(chunk.to_vec()))
			.all(cx.db())
			.await?
		{
			slugs.insert(organization.id, organization.slug);
		}
	}

	Ok(grants
		.iter()
		.map(|grant| {
			let slug = slugs.get(&grant.organization_id).map_or("", String::as_str);
			summary(grant, slug)
		})
		.collect())
}

#[cfg(test)]
mod tests {
	use super::*;

	fn grant(plan: &str, expires_at: Option<Timestamp>) -> PlanGrant {
		PlanGrant {
			id: Id::new(),
			organization_id: Id::new(),
			plan: plan.to_owned(),
			expires_at,
			trial: false,
			note: String::new(),
			granted_by: None,
			invite_id: None,
			created_at: leptoskit_db::now(),
			updated_at: leptoskit_db::now(),
		}
	}

	fn account(status: Option<SubscriptionStatus>, plan: Option<&str>) -> BillingAccount {
		BillingAccount {
			id: Id::new(),
			organization_id: Id::new(),
			spend_cap: None,
			customer: None,
			subscription: None,
			status: status.map(|status| status.code().to_owned()),
			period_end: None,
			cancel_at_period_end: None,
			provider: None,
			solana_subscriber: None,
			solana_plan_pda: None,
			solana_delegation_pda: None,
			solana_authority_pda: None,
			solana_mint: None,
			solana_tx_signature: None,
			subscribed_plan: plan.map(str::to_owned),
			created_at: leptoskit_db::now(),
			updated_at: leptoskit_db::now(),
		}
	}

	#[test]
	fn a_live_grant_wins_then_a_subscription_then_the_start() {
		let now = leptoskit_db::now();
		let later = Some(now + chrono::TimeDelta::days(1));
		let earlier = Some(now - chrono::TimeDelta::seconds(1));
		let paying = account(Some(SubscriptionStatus::Active), Some("pro"));
		let staff = grant("staff", None);
		let trial = grant("team", later);
		let ended = grant("team", earlier);

		assert_eq!(decide(Some(&staff), Some(&paying), now), "staff");
		assert_eq!(decide(Some(&trial), None, now), "team");
		// An ended grant falls through to what pays, then to the start.
		assert_eq!(decide(Some(&ended), Some(&paying), now), "pro");
		assert_eq!(decide(Some(&ended), None, now), STARTING_PLAN);
		assert_eq!(decide(None, Some(&paying), now), "pro");
		assert_eq!(decide(None, None, now), STARTING_PLAN);

		// A failed payment being retried still keeps the plan; one that is
		// over doesn't, whatever plan it last paid for.
		let retrying = account(Some(SubscriptionStatus::PastDue), Some("pro"));
		assert_eq!(decide(None, Some(&retrying), now), "pro");
		let over = account(Some(SubscriptionStatus::Canceled), Some("pro"));
		assert_eq!(decide(None, Some(&over), now), STARTING_PLAN);
		// A status in between, such as a first payment not through yet,
		// keeps what was paid for before.
		let waiting = account(Some(SubscriptionStatus::Incomplete), Some("pro"));
		assert_eq!(decide(None, Some(&waiting), now), "pro");
		// A bill nobody subscribed with, such as one holding only a cap.
		let capped = account(None, None);
		assert_eq!(decide(None, Some(&capped), now), STARTING_PLAN);
	}

	#[test]
	fn only_a_running_subscription_pays() {
		assert!(pays(&account(Some(SubscriptionStatus::Active), None)));
		assert!(pays(&account(Some(SubscriptionStatus::Trialing), None)));
		assert!(pays(&account(Some(SubscriptionStatus::PastDue), None)));
		assert!(!pays(&account(Some(SubscriptionStatus::Canceled), None)));
		assert!(!pays(&account(Some(SubscriptionStatus::Incomplete), None)));
		assert!(!pays(&account(None, None)));
	}

	#[test]
	fn a_grants_length_is_checked() {
		assert!(check_days(None).is_ok());
		assert!(check_days(Some(1)).is_ok());
		assert!(check_days(Some(MAX_GRANT_DAYS)).is_ok());
		assert!(check_days(Some(0)).is_err());
		assert!(check_days(Some(MAX_GRANT_DAYS + 1)).is_err());
	}

	#[test]
	fn replacement_replaces_trials_and_expired_grants_only() {
		let now = leptoskit_db::now();
		let later = Some(now + chrono::TimeDelta::days(1));
		let earlier = Some(now - chrono::TimeDelta::seconds(1));
		let mut trial = grant("pro", later);
		trial.trial = true;
		let live_operator = grant("team", later);
		let permanent = grant("staff", None);
		let expired_operator = grant("team", earlier);
		let paying = account(Some(SubscriptionStatus::Active), Some("pro"));
		let canceled = account(Some(SubscriptionStatus::Canceled), Some("pro"));

		assert!(may_replace(None, None, now));
		assert!(may_replace(None, Some(&canceled), now));
		assert!(may_replace(Some(&trial), None, now));
		assert!(may_replace(Some(&expired_operator), None, now));
		assert!(!may_replace(Some(&live_operator), None, now));
		assert!(!may_replace(Some(&permanent), None, now));
		assert!(!may_replace(None, Some(&paying), now));
		assert!(!may_replace(Some(&trial), Some(&paying), now));
		assert!(!may_replace(Some(&expired_operator), Some(&paying), now));
	}
}

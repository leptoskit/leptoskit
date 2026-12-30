//! The bodies of [`crate::billing`]'s operations, the spend cap, and the
//! plans' limits.
//!
//! Everything here reads the operator's price catalogue. A control plane
//! without one runs only because its operator opted in, and there usage is
//! counted and shown, and nothing is capped or limited, because nothing
//! says what the cap or the limit would be. An organisation whose plan the
//! catalogue doesn't have is unpriced too, and the gates refuse it instead,
//! so a plan dropped from the catalogue can't quietly uncap the
//! organisations that were on it.

use std::collections::HashMap;

use leptoskit_auth::Account;
use leptoskit_auth::Organization;
use leptoskit_db::Id;
use leptoskit_db::Tx;
use leptoskit_rpc as rpc;

use super::Services;
use super::Shipping;
use super::audit;
use super::audit::Actor;
use super::authorize;
use super::deployments;
use super::identity::caller;
use super::identity::client;
use super::jobs;
use super::jobs::Queue;
use super::jobs::StoredInput;
use super::metering;
use super::organizations::Org;
use super::payments::PaymentsConfig;
use super::services;
use crate::access::Permission;
use crate::billing::MeterPrice;
use crate::billing::MeterQuantity;
use crate::billing::PlanList;
use crate::billing::PlanSummary;
use crate::billing::ProjectUsage;
use crate::billing::SpendCap;
use crate::billing::UsageBill;
use crate::billing::UsageCost;
use crate::billing::UsageReport;
use crate::deployments::CostLine;
use crate::operator::JobState;
use crate::pricing::Catalogue;
use crate::pricing::EstimateInput;
use crate::pricing::Limits;
use crate::pricing::Meter;
use crate::pricing::Plan;
use crate::pricing::Usage;
use crate::tables::BillingAccount;
use crate::tables::Cluster;
use crate::tables::Deployment;
use crate::tables::Domain;
use crate::tables::Environment;
use crate::tables::Job;
use crate::tables::MeterExport;
use crate::tables::NewBillingAccount;
use crate::tables::PaymentEvent;
use crate::tables::Placement;
use crate::tables::Project;
use crate::workers::JobKind;
use crate::workers::JobOutcome;
use crate::workers::ReleaseOutcome;
use crate::workers::RuntimeValue;
use crate::workers::SuspendEnvironmentInput;
use crate::workers::SuspendMode;
use crate::workers::SuspendReason;

/// The catalogue and `organization`'s plan in it, or why it is unpriced.
fn priced<'s>(
	shipping: &'s Shipping,
	organization: &Org,
) -> Result<(&'s Catalogue, &'s Plan), String> {
	let Some(catalogue) = &shipping.catalogue else {
		return Err(
			"no price catalogue: this control plane wasn't given one, so nothing is priced"
				.to_owned(),
		);
	};
	let Some(plan) = catalogue.plan(&organization.plan) else {
		return Err(format!(
			"the `{}` plan isn't in the price catalogue",
			organization.plan
		));
	};
	Ok((catalogue, plan))
}

/// `organization`'s plan as people see it named: the catalogue's name for
/// it ("Hobby"), or its slug as a name when the catalogue has none, as
/// the console names it.
pub(crate) fn plan_called(shipping: &Shipping, organization: &Org) -> String {
	priced(shipping, organization).map_or_else(
		|_| plan_named(&organization.plan),
		|(_, plan)| plan.name.clone(),
	)
}

/// A plan's slug as a name ("pro" is "Pro"), where a sentence names a plan
/// with no catalogue at hand: a sentence says "the Pro plan", never its
/// slug on a chip.
pub(crate) fn plan_named(plan: &str) -> String {
	let mut letters = plan.chars();
	letters.next().map_or_else(String::new, |first| {
		first.to_uppercase().chain(letters).collect()
	})
}

/// `at`'s month as the console dates it: "December 2026".
fn month_words(at: chrono::DateTime<chrono::Utc>) -> String {
	at.format("%B %Y").to_string()
}

/// Whether the gates refuse `organization` because nothing prices it: a
/// catalogue without the organisation's plan refuses, so a dropped plan
/// can't quietly uncap the organisations that were on it, while a control
/// plane without a catalogue at all only runs because its operator opted
/// in, and the gates stay open there. One without either never starts.
fn refuse_unpriced(shipping: &Shipping, organization: &Org) -> Result<(), String> {
	if shipping.catalogue.is_none() {
		// The control plane runs without a catalogue because its operator
		// opted in, whatever went looking for a price.
		return Ok(());
	}

	priced(shipping, organization).map(|_| ())
}

/// [`refuse_unpriced`]'s refusal, as a `Forbidden` answer naming the way
/// out: a plan the catalogue has, or its price restored.
fn unpriced_error(shipping: &Shipping, organization: &Org) -> Option<rpc::Error> {
	let reason = refuse_unpriced(shipping, organization).err()?;
	Some(rpc::Error::forbidden(format!(
		"unpriced: {reason}; nothing new until the organisation is on a plan the price \
		 catalogue has"
	)))
}

/// The limits of `organization`'s plan, when it is priced. The gates refuse
/// an unpriced organisation through [`refuse_unpriced`] first, so `None`
/// here only means the whole control plane runs without a catalogue, which
/// its operator opted into.
fn limits(shipping: &Shipping, organization: &Org) -> Option<Limits> {
	priced(shipping, organization)
		.ok()
		.map(|(_, plan)| organization.overrides.apply(plan.limits))
}

fn quantities(usage: &Usage) -> Vec<MeterQuantity> {
	usage
		.iter()
		.map(|(meter, quantity)| MeterQuantity {
			meter: meter.to_string(),
			quantity,
		})
		.collect()
}

fn plan_summary(plan: &Plan) -> PlanSummary {
	PlanSummary {
		id: plan.id.as_str().to_owned(),
		name: plan.name.clone(),
		monthly: plan.monthly,
		included_usage: plan.included_usage,
		allowances: plan
			.allowances
			.iter()
			.map(|(meter, quantity)| MeterQuantity {
				meter: meter.to_string(),
				quantity: *quantity,
			})
			.collect(),
		limits: plan.limits.into(),
		spend_cap: effective_cap(plan, CapBasis::default()).0,
	}
}

pub(crate) async fn plans(cx: &rpc::QueryCx) -> rpc::Result<PlanList> {
	caller(cx.context())?;
	let services = &services(cx.context())?.with_pricing(cx.db()).await?;
	let shipping = services.shipping();
	let sells = shipping.payments.is_some() || shipping.solana_payments.is_some();
	let Some(catalogue) = &shipping.catalogue else {
		return Ok(PlanList {
			currency: None,
			plans: Vec::new(),
			prices: Vec::new(),
			sells,
		});
	};
	Ok(PlanList {
		sells,
		currency: Some(catalogue.currency().as_str().to_owned()),
		plans: catalogue.plans().iter().map(plan_summary).collect(),
		prices: catalogue
			.prices()
			.map(|(meter, price)| MeterPrice {
				meter: meter.to_string(),
				minor: price.minor(),
				per: price.per(),
			})
			.collect(),
	})
}

/// What an organisation's spend cap rests on besides its plan.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct CapBasis {
	/// The cap it set itself, if it did.
	own: Option<i64>,
	/// Whether it holds a plan grant while no subscription runs: then
	/// nobody pays for usage beyond what a priced plan includes.
	unbilled: bool,
	/// Whether usage beyond what the plan includes is invoiced under the
	/// current configuration for this account's billing provider.
	metered: bool,
}

/// Whether nothing pays for usage beyond what `plan` includes: it costs
/// nothing, or the organisation is on it by grant with no subscription
/// running. A plan priced by agreement (no monthly price) is the
/// operator's to cap, in the catalogue.
fn nothing_pays(plan: &Plan, basis: CapBasis) -> bool {
	plan.is_free() || (basis.unbilled && plan.monthly.is_some())
}

/// The cap in force on `plan` for an organisation with `basis`, and
/// whether it is the organisation's own. When nothing pays for more
/// ([`nothing_pays`]), the cap is zero whatever anyone set. When metered
/// billing is off for the account's provider, an own cap never exceeds
/// the plan's own: nothing invoices what comes after it.
fn effective_cap(plan: &Plan, basis: CapBasis) -> (Option<u64>, bool) {
	if nothing_pays(plan, basis) {
		return (Some(0), false);
	}

	match basis.own.and_then(|cap| u64::try_from(cap).ok()) {
		Some(cap) => {
			if !basis.metered
				&& let Some(most) = plan.spend_cap
				&& cap > most
			{
				(Some(most), false)
			} else {
				(Some(cap), true)
			}
		}
		None => (plan.spend_cap, false),
	}
}

async fn cap_basis(
	db: &impl leptoskit_db::Read,
	shipping: &Shipping,
	organization: Id<Organization>,
) -> leptoskit_db::Result<CapBasis> {
	let account = BillingAccount::query()
		.filter(|row| row.organization_id.eq(organization))
		.first(db)
		.await?;
	// A grant past its date decides nothing, swept or not.
	let granted = super::plans::live_grant(db, organization).await?.is_some();
	Ok(CapBasis {
		own: account.as_ref().and_then(|row| row.spend_cap),
		unbilled: granted && !account.as_ref().is_some_and(super::plans::pays),
		metered: metered_billing(shipping, account.as_ref()),
	})
}

/// Whether usage beyond what a plan includes is invoiced for `account`:
/// on Stripe, when metered billing is configured; on a Solana
/// subscription, when overages are allowed.
pub(crate) fn metered_billing(shipping: &Shipping, account: Option<&BillingAccount>) -> bool {
	let is_solana = account
		.and_then(|row| row.provider.as_deref())
		.is_some_and(|provider| provider == "solana");

	if is_solana {
		shipping
			.solana_payments
			.as_ref()
			.is_some_and(|config| config.allow_overages)
	} else {
		shipping
			.payments
			.as_ref()
			.is_some_and(PaymentsConfig::has_metered_billing)
	}
}

/// `usage` on `plan`, priced, with the cap in force.
///
/// Where nothing pays for usage beyond what the plan includes
/// ([`nothing_pays`]) and the plan lists a `notification_pushes`
/// allowance, pushes are stopped at it rather than charged
/// ([`pushes_stopped`]). The pushes a hub sends before it hears cost
/// nothing up to the allowance again, so they don't reach the cap; past
/// twice the allowance they are priced, and reach it, as they did before
/// this existed, so a hub that doesn't stop still stops deploys. A plan
/// that lists none is billed as before.
fn bill(catalogue: &Catalogue, plan: &Plan, mut usage: Usage, basis: CapBasis) -> UsageBill {
	if nothing_pays(plan, basis)
		&& let Some(allowance) = plan.allowances.get(&Meter::NotificationPushes)
	{
		let pushes = usage.get(Meter::NotificationPushes);
		let free = allowance.saturating_mul(2);
		// Up to twice the allowance counts as the allowance; past it, only
		// what is past it is billed.
		usage.limit(
			Meter::NotificationPushes,
			if pushes <= free {
				*allowance
			} else {
				allowance.saturating_add(pushes - free)
			},
		);
	}

	let estimate = crate::pricing::estimate(
		catalogue,
		plan,
		&EstimateInput {
			usage,
			assumptions: Vec::new(),
		},
	);
	let over = estimate.usage - estimate.included;
	let (spend_cap, own_spend_cap) = effective_cap(plan, basis);
	// Usage the catalogue has no price for costs nothing here, and a plan
	// nothing pays for includes none of it: an allowance always has a
	// price.
	let unpriced: Vec<String> = estimate
		.lines
		.iter()
		.filter(|line| line.unit_price.is_none() && line.billable > 0)
		.map(|line| line.meter.to_string())
		.collect();
	let free_and_unpriced = nothing_pays(plan, basis) && !unpriced.is_empty();
	UsageBill {
		currency: estimate.currency.as_str().to_owned(),
		plan_price: estimate.plan_price,
		lines: estimate
			.lines
			.iter()
			.map(|line| CostLine {
				meter: line.meter.to_string(),
				quantity: line.quantity,
				allowance: line.allowance,
				billable: line.billable,
				amount: line.amount,
			})
			.collect(),
		usage: estimate.usage,
		included: estimate.included,
		total: estimate.total,
		over,
		recorded_overage: 0,
		estimated: false,
		spend_cap,
		own_spend_cap,
		// Past what the plan includes, and at the cap: a cap of zero is
		// reached by the first minor unit, and not before.
		cap_reached: free_and_unpriced || spend_cap.is_some_and(|cap| over > 0 && over >= cap),
		unpriced,
	}
}

/// Puts into `bill` what was actually recorded or is billable for `period`
/// (`YYYY-MM`):
///
/// - `recorded_overage` sums Stripe metered exports (`meter_exports`, priced
///   through `catalogue`, net of the subscribed plan's included usage) and
///   recorded Solana collection receipts (`payment_events.collection_terms`).
/// - For a past period with recorded Solana collection receipts, `plan_price`
///   comes from the recorded base amount; otherwise it is the plan charge
///   currently in force (marked `estimated = true` for past periods).
/// - Unbillable usage (`hobby` over its zero cap, grant-waived months under R2,
///   Solana with overages off, or Stripe without metered events) never adds new
///   overage to `total`, while preserving any `recorded_overage` charged
///   earlier in the month before a grant arrived.
/// - Cap usage stays in `over` unchanged; any recomputed amount sets
///   `estimated = true`.
async fn charge(
	db: &impl leptoskit_db::Read,
	shipping: &Shipping,
	catalogue: &Catalogue,
	organization: Id<Organization>,
	(period, current_period): (&str, &str),
	bill: &mut UsageBill,
) -> leptoskit_db::Result<()> {
	let account = BillingAccount::query()
		.filter(|row| row.organization_id.eq(organization))
		.first(db)
		.await?;
	let paying = account.as_ref().filter(|row| super::plans::pays(row));
	let granted_now = super::plans::live_grant(db, organization).await?.is_some();
	let held_grant_in_period = !super::plans::held_grant(db, &[organization], period)
		.await?
		.is_empty();
	let subscribed_plan = paying
		.and_then(|row| row.subscribed_plan.as_deref())
		.and_then(|plan| catalogue.plan(plan));

	let meter_exports = MeterExport::query()
		.filter(|row| row.organization_id.eq(organization) & row.period.eq(period))
		.all(db)
		.await?;
	let recorded_stripe_gross: u64 = meter_exports
		.iter()
		.filter_map(|row| {
			let meter = row.meter.parse::<Meter>().ok()?;
			let qty = u64::try_from(row.exported_quantity).ok()?;
			let price = catalogue.price(meter)?;
			Some(price.amount(qty))
		})
		.fold(0_u64, u64::saturating_add);
	let stripe_included = subscribed_plan.map_or(0, |plan| plan.included_usage);
	let recorded_stripe_overage = recorded_stripe_gross.saturating_sub(stripe_included);

	let collections = PaymentEvent::query()
		.filter(|row| row.organization_id.eq(organization) & row.collection_terms.is_not_null())
		.all(db)
		.await?;
	let mut recorded_solana_overage = 0_u64;
	let mut recorded_solana_base = 0_u64;
	let mut has_solana_base = false;

	for row in &collections {
		let Some(terms) = &row.collection_terms else {
			continue;
		};

		if terms.0.intent.billing_period != period {
			continue;
		}

		let overage = terms.0.intent.overage_minor;
		recorded_solana_overage = recorded_solana_overage.saturating_add(overage);
		let total_minor = terms.0.intent.amount_atomic / terms.0.quote.atomic_per_minor.get();
		let base_minor = total_minor.saturating_sub(overage);

		recorded_solana_base = recorded_solana_base.saturating_add(base_minor);
		has_solana_base = true;
	}

	let recorded_overage = recorded_stripe_overage.saturating_add(recorded_solana_overage);
	bill.recorded_overage = recorded_overage;

	let is_current = period == current_period;
	let payments_configured = shipping.payments.is_some() || shipping.solana_payments.is_some();

	let (plan_price, plan_price_estimated) = if !is_current && has_solana_base {
		(Some(recorded_solana_base), false)
	} else {
		let current_plan_price = match subscribed_plan {
			Some(plan) => plan.monthly,

			None if paying.is_some() => bill.plan_price,

			None if granted_now => bill.plan_price.map(|_| 0),
			None => bill.plan_price,
		};

		(current_plan_price, !is_current)
	};

	bill.plan_price = plan_price;

	let has_pending_exports = if is_current {
		false
	} else {
		meter_exports.iter().any(|row| row.pending.is_some())
			|| account
				.as_ref()
				.and_then(|row| row.pending_export_periods.as_ref())
				.is_some_and(|periods| periods.0.iter().any(|p| p == period))
	};

	let can_bill_new_overage = paying.is_some()
		&& !held_grant_in_period
		&& plan_price.is_some_and(|price| price > 0)
		&& (!payments_configured || metered_billing(shipping, paying));
	let (billed_overage, overage_estimated) =
		if can_bill_new_overage && (is_current || has_pending_exports) {
			let projected = bill.over.max(recorded_overage);
			let estimated = projected > recorded_overage || !payments_configured;
			(projected, estimated)
		} else {
			(recorded_overage, false)
		};

	bill.total = plan_price
		.unwrap_or_default()
		.saturating_add(billed_overage);
	bill.estimated = plan_price_estimated || overage_estimated;
	Ok(())
}

pub(crate) async fn usage(
	cx: &rpc::QueryCx,
	organization: &str,
	period: Option<&str>,
) -> rpc::Result<UsageReport> {
	let access =
		authorize::organization(cx.db(), cx.context(), organization, Permission::ViewBilling)
			.await?;
	let current_period = metering::period(leptoskit_db::now());

	let month = match period {
		Some(period) if metering::is_period(period) => period.to_owned(),
		Some(period) => {
			return Err(rpc::Error::invalid(format!(
				"invalid_period: `{period}` isn't a month; write one as `2026-11`"
			)));
		}
		None => current_period.clone(),
	};

	let services = &services(cx.context())?.with_pricing(cx.db()).await?;
	let organization_id = access.organization.id;
	let rows = metering::rows(cx.db(), organization_id, &month).await?;
	let total = metering::total(&rows);
	let slugs = Project::query()
		.filter(|row| row.organization_id.eq(organization_id))
		.all(cx.db())
		.await?;
	let mut projects: Vec<ProjectUsage> = Vec::new();

	for row in &rows {
		let project = row.project_id.uuid();

		if projects.last().is_none_or(|last| last.project != project) {
			projects.push(ProjectUsage {
				project,
				slug: slugs
					.iter()
					.find(|candidate| candidate.id == row.project_id)
					.map(|candidate| candidate.slug.clone()),
				quantities: Vec::new(),
			});
		}

		if let Some(last) = projects.last_mut() {
			last.quantities.push(MeterQuantity {
				meter: row.meter.clone(),
				quantity: u64::try_from(row.quantity).unwrap_or_default(),
			});
		}
	}

	let mut organization = access.organization.clone();
	super::plans::current(
		cx.db(),
		services.shipping().starting_plan(),
		[&mut organization],
	)
	.await?;

	let cost = match priced(services.shipping(), &organization) {
		Ok((catalogue, plan)) => {
			let mut bill = bill(
				catalogue,
				plan,
				total.clone(),
				cap_basis(cx.db(), services.shipping(), organization_id).await?,
			);
			charge(
				cx.db(),
				services.shipping(),
				catalogue,
				organization_id,
				(&month, &current_period),
				&mut bill,
			)
			.await?;
			UsageCost::Bill(bill)
		}
		Err(reason) => UsageCost::Unpriced { reason },
	};

	Ok(UsageReport {
		period: month,
		plan: organization.plan,
		quantities: quantities(&total),
		cost,
		projects,
	})
}

pub(crate) async fn estimate(
	cx: &rpc::QueryCx,
	organization: &str,
	config: &crate::deployments::DeployConfig,
	plan: Option<&str>,
) -> rpc::Result<crate::deployments::CostEstimate> {
	let access = authorize::organization(
		cx.db(),
		cx.context(),
		organization,
		Permission::ViewOrganization,
	)
	.await?;
	let services = &services(cx.context())?.with_pricing(cx.db()).await?;
	let Some(catalogue) = &services.shipping().catalogue else {
		return Err(rpc::Error::conflict(
			"unpriced: this cloud wasn't given a price catalogue, so nothing is priced",
		));
	};
	let mut organization = access.organization.clone();
	super::plans::current(
		cx.db(),
		services.shipping().starting_plan(),
		[&mut organization],
	)
	.await?;
	let wanted = plan.unwrap_or(organization.plan.as_str());
	let plan = catalogue.plan(wanted).ok_or_else(|| {
		rpc::Error::not_found(format!(
			"plan_not_found: this cloud has no `{}` plan",
			super::shown(wanted)
		))
	})?;
	let cloud = crate::release::resolve_all(config)
		.map_err(|error| rpc::Error::invalid(error.to_string()))?;

	Ok(deployments::estimate(catalogue, plan, &cloud))
}

pub(crate) async fn set_spend_cap(
	cx: &rpc::MutationCx,
	organization: &str,
	cap: Option<u64>,
) -> rpc::Result<SpendCap> {
	let access = authorize::organization(
		cx.tx(),
		cx.context(),
		organization,
		Permission::ManageBilling,
	)
	.await?;
	let mut organization = access.organization.clone();
	let services = &super::plans::settle_for_check(cx, &mut organization).await?;
	let (_, plan) = priced(services.shipping(), &organization)
		.map_err(|reason| rpc::Error::conflict(format!("unpriced: {reason}")))?;
	let organization_id = organization.id;
	let basis = cap_basis(cx.tx(), services.shipping(), organization_id).await?;

	if nothing_pays(plan, basis) && cap.is_some_and(|cap| cap > 0) {
		return Err(rpc::Error::forbidden(if plan.is_free() {
			format!(
				"payment_required: the {} plan costs nothing, so nothing pays for usage beyond what \
				 it includes; its spend cap stays at zero",
				plan.name
			)
		} else {
			format!(
				"payment_required: `{}` is on the {} plan by grant, with no subscription paying for \
				 usage beyond what it includes; its spend cap stays at zero until one does",
				organization.slug, plan.name
			)
		}));
	}

	let existing = BillingAccount::query()
		.filter(|row| row.organization_id.eq(organization_id))
		.first(cx.tx())
		.await?;
	let metered_billing = metered_billing(services.shipping(), existing.as_ref());

	// Without metered billing configured (or on a fixed-allowance Solana
	// subscription when overages are disabled), usage beyond what a plan
	// includes isn't invoiced yet, so nobody raises their own cap past the
	// plan's own.
	if !metered_billing
		&& let (Some(cap), Some(most)) = (cap, plan.spend_cap)
		&& cap > most
	{
		return Err(rpc::Error::forbidden(format!(
			"cap_above_plan: the {} plan's own spend cap is the most its cap can be set to",
			plan.name
		)));
	}

	let stored = match cap {
		Some(cap) => Some(i64::try_from(cap).map_err(|_| {
			rpc::Error::invalid("invalid_cap: that is more than a spend cap can be")
		})?),
		None => None,
	};

	if let Some(mut row) = existing {
		row.spend_cap = stored;
		row.save(cx.tx()).await?;
	} else {
		NewBillingAccount {
			organization_id,
			spend_cap: stored,
			customer: None,
			subscription: None,
			status: None,
			period_end: None,
			cancel_at_period_end: None,
			provider: None,
			solana: None,
			subscribed_plan: None,
			reconcile_held: false,
			pending_export_periods: None,
		}
		.insert(cx.tx())
		.await?;
	}

	audit::record(
		cx.tx(),
		&Actor::from(&access.caller),
		"billing.set_spend_cap",
		Some(organization_id),
		None,
		Some(match cap {
			Some(cap) => format!("{cap} minor units"),
			None => "the plan's own".to_owned(),
		}),
		&client(cx.context()),
	)
	.await?;
	let (cap, own) = effective_cap(
		plan,
		CapBasis {
			own: stored,
			..basis
		},
	);
	Ok(SpendCap { cap, own })
}

/// The organisations among `organizations` whose hosted pushes are stopped
/// this month: where nothing pays for usage beyond what the plan includes
/// ([`nothing_pays`]: a plan that costs nothing, or a priced plan held by
/// grant with no subscription running), on a plan that lists a
/// `notification_pushes` allowance, with that allowance used: an allowance
/// of zero is used from the month's first moment, before any push is
/// counted. A subscription pays for pushes past its plan's allowance, and a
/// plan that lists none isn't stopped. An organisation near the allowance
/// whose plan the catalogue doesn't have is stopped, as the gates refuse it;
/// one on a control plane without a catalogue never is.
///
/// # Errors
///
/// When the database fails.
pub(crate) async fn pushes_stopped(
	db: &impl super::organizations::Directory,
	shipping: &Shipping,
	organizations: &std::collections::BTreeSet<Id<Organization>>,
) -> leptoskit_db::Result<std::collections::BTreeSet<Id<Organization>>> {
	let mut stopped = std::collections::BTreeSet::new();
	// The least any plan lets an organisation push before it is stopped,
	// were nothing paying for it: below it, nobody is stopped, and nobody's
	// plan needs reading.
	let Some(least) = shipping.catalogue.as_ref().and_then(|catalogue| {
		catalogue
			.plans()
			.iter()
			.filter_map(|plan| plan.allowances.get(&Meter::NotificationPushes).copied())
			.min()
	}) else {
		return Ok(stopped);
	};

	if organizations.is_empty() {
		return Ok(stopped);
	}

	// Both queries use the `(organization_id, period)` index, and read the
	// cluster's organisations alone: this runs on every hub's every ask.
	let month = metering::period(leptoskit_db::now());
	let rows = crate::tables::UsageTotal::query()
		.filter(|row| {
			row.organization_id
				.in_list(organizations.iter().copied().collect::<Vec<_>>())
				& row.period.eq(month.as_str())
				& row.meter.eq(Meter::NotificationPushes.code())
		})
		.all(db)
		.await?;
	let mut pushed: std::collections::BTreeMap<Id<Organization>, u64> =
		std::collections::BTreeMap::new();

	for row in rows {
		let total = pushed.entry(row.organization_id).or_default();
		*total = total.saturating_add(u64::try_from(row.quantity).unwrap_or_default());
	}

	// A plan that includes no pushes stops an organisation nothing pays for
	// from the start of the month, before it has pushed at all: every
	// organisation is near then, not only those with a row this month.
	let near: Vec<Id<Organization>> = if least == 0 {
		organizations.iter().copied().collect()
	} else {
		pushed
			.iter()
			.filter(|(_, pushed)| **pushed >= least)
			.map(|(id, _)| *id)
			.collect()
	};

	if near.is_empty() {
		return Ok(stopped);
	}

	let mut near = Org::all_of(db, near.clone()).await?;
	super::plans::current(db, shipping.starting_plan(), near.iter_mut()).await?;

	for organization in near {
		let pushed = pushed.get(&organization.id).copied().unwrap_or_default();
		// Nothing prices what a plan the catalogue dropped would cost, so
		// its pushes stop here too, as every gate refuses it.
		if refuse_unpriced(shipping, &organization).is_err() {
			stopped.insert(organization.id);
			continue;
		}

		let Ok((_, plan)) = priced(shipping, &organization) else {
			continue;
		};

		if plan
			.allowances
			.get(&Meter::NotificationPushes)
			.is_some_and(|allowance| pushed >= *allowance)
			&& nothing_pays(plan, cap_basis(db, shipping, organization.id).await?)
		{
			stopped.insert(organization.id);
		}
	}

	Ok(stopped)
}

/// `Forbidden` (`spend_cap_reached`) once what `organization` used this
/// month costs its spend cap or more beyond what its plan includes. An
/// organisation whose plan has no price is refused, whatever it has used,
/// and one on a control plane its operator opted into unpriced is never
/// refused.
///
/// # Errors
///
/// That, or when the database fails.
pub(crate) async fn refuse_over_cap(
	db: &impl leptoskit_db::Read,
	shipping: &Shipping,
	access: &authorize::Access,
) -> rpc::Result<()> {
	let organization = &access.organization;

	if let Some(error) = unpriced_error(shipping, organization) {
		return Err(error);
	}

	let Ok((catalogue, plan)) = priced(shipping, organization) else {
		return Ok(());
	};
	let month = metering::period(leptoskit_db::now());
	let rows = metering::rows(db, organization.id, &month).await?;
	let basis = cap_basis(db, shipping, organization.id).await?;
	let bill = bill(catalogue, plan, metering::total(&rows), basis);

	if !bill.cap_reached {
		return Ok(());
	}

	// The words are the stop's, said to the reader as `lk cloud status`
	// and the console's stop card say it.
	Err(rpc::Error::forbidden(
		at_the_cap_for(db, shipping, access).await?,
	))
}

/// The way to a plan that allows more than `slug`'s does: in the
/// console's Billing where this cloud sells plans, or from its operators
/// where it sells none.
fn way_to_more(shipping: &Shipping, slug: &str) -> String {
	if shipping.payments.is_some() || shipping.solana_payments.is_some() {
		format!("move `{slug}` to a plan that allows more in the console's Billing")
	} else {
		format!("ask this cloud's operators to grant `{slug}` a plan that allows more")
	}
}

/// What reaching the cap is, for `plan` and whether anything pays beyond
/// what it includes, as the console's stop card words it: a free or
/// granted plan has used what it includes; a paid one, its spend cap.
fn at_the_cap(slug: &str, plan: &Plan, pays_nothing: bool) -> String {
	let month = month_words(leptoskit_db::now());
	let name = &plan.name;

	if plan.is_free() {
		format!("`{slug}` has used everything the {name} plan includes this month ({month})")
	} else if pays_nothing {
		format!(
			"`{slug}` has used everything the {name} plan includes this month ({month}), and no \
			 subscription pays for more while the plan is granted"
		)
	} else {
		format!(
			"the usage of `{slug}` this month ({month}) has reached its spend cap beyond what \
			 the {name} plan includes"
		)
	}
}

/// How a stop at the cap ends, in the console's words for the way past
/// it ([`PastTheCap`](crate::billing::PastTheCap)): "until 1 January or
/// until …", the first day of the next month, as the console dates it.
fn until_cap_ends(past: crate::billing::PastTheCap, slug: &str, operates: bool) -> String {
	use crate::billing::PastTheCap;

	let way_on = match past {
		PastTheCap::CapRaised => "the cap is raised".to_owned(),
		// Said to one of the operators, as the console's stop card says it.
		PastTheCap::OperatorsGrant if operates => {
			format!("you or another operator grants `{slug}` another plan")
		}

		PastTheCap::OperatorsGrant => format!("this cloud's operators grant `{slug}` another plan"),
		PastTheCap::PaidPlan => format!("`{slug}` moves to a paid plan"),
		PastTheCap::Subscription => "a subscription pays for more".to_owned(),
	};

	format!(
		"until {} or until {way_on}",
		next_month(leptoskit_db::now())
	)
}

/// The first day of the month after `now`'s, as "1 January".
fn next_month(now: chrono::DateTime<chrono::Utc>) -> String {
	use chrono::Datelike as _;
	now.date_naive()
		.with_day(1)
		.and_then(|first| first.checked_add_months(chrono::Months::new(1)))
		.map_or_else(
			|| "next month".to_owned(),
			|first| first.format("%-d %B").to_string(),
		)
}

/// How an environment of `organization` stopped at the cap starts again
/// before next month, for its plan and what pays for it: what
/// `environment_status` tells the console, and the refusals say.
///
/// # Errors
///
/// When the database fails.
pub(crate) async fn past_the_cap(
	db: &impl leptoskit_db::Read,
	shipping: &Shipping,
	organization: &Org,
) -> rpc::Result<crate::billing::PastTheCap> {
	let sells = shipping.payments.is_some() || shipping.solana_payments.is_some();
	Ok(match priced(shipping, organization) {
		Ok((_, plan)) => crate::billing::PastTheCap::of(
			sells,
			plan.is_free(),
			nothing_pays(plan, cap_basis(db, shipping, organization.id).await?),
		),
		// Unpriced: only a plan that allows more moves it on.
		Err(_) => crate::billing::PastTheCap::of(sells, true, true),
	})
}

/// The refusal for an environment the cloud stopped at its organisation's
/// cap, in [`refuse_over_cap`]'s words, said to the reader as
/// [`at_the_cap_for`] says it.
///
/// # Errors
///
/// When the database fails.
pub(crate) async fn stopped_at_cap_for(
	db: &impl leptoskit_db::Read,
	shipping: &Shipping,
	access: &authorize::Access,
) -> rpc::Result<rpc::Error> {
	Ok(rpc::Error::conflict(
		at_the_cap_for(db, shipping, access).await?,
	))
}

/// A stop at the cap said to the reader, in the order of the console's
/// stop card: what happened, what stops and what's kept, then the way on.
/// A free or granted plan has no cap to raise, so it starts again next
/// month, or once a paid plan (or, where this cloud sells none, its
/// operators) gives it more; a paid one, once the cap is raised. Someone
/// who may change the plan and the cap is told it's theirs; anyone else is
/// told whose it is, and where, with `lk cloud org members` to find them,
/// and the usage only where their role may see it; one of this cloud's
/// operators, where the way on is theirs, the command that grants it.
async fn at_the_cap_for(
	db: &impl leptoskit_db::Read,
	shipping: &Shipping,
	access: &authorize::Access,
) -> rpc::Result<String> {
	use crate::billing::PastTheCap;

	let (organization, role) = (&access.organization, access.role);
	let slug = &organization.slug;
	let listed = access.where_members_are();
	let past = past_the_cap(db, shipping, organization).await?;
	// One of this cloud's operators grants the plan themselves, as the
	// console's plan card offers them.
	let operates = past == PastTheCap::OperatorsGrant
		&& matches!(access.caller, super::identity::Caller::Person { .. })
		&& super::is_operator(db, access.caller.account()).await?;
	let until = until_cap_ends(past, slug, operates);
	let reached = cap_reached(db, shipping, organization).await?;

	let step = match past {
		// The way on is the operators', and `until` already says so.
		PastTheCap::OperatorsGrant => None,
		PastTheCap::CapRaised => Some("raise the cap"),
		PastTheCap::PaidPlan => Some("change the plan"),
		PastTheCap::Subscription => Some("subscribe"),
	};

	// An operator grants it in the console's Operator or with a command:
	// said with the usage, in one sentence, where they see that too.
	let grant = format!(
		"grant `{slug}` another plan in the console's Operator or with `lk cloud operator plan \
		 grant {slug} --plan <plan>`"
	);
	// The way on comes last, after what stops and what's kept, said to the
	// reader: what they can do themselves (see the usage, change the
	// plan), then whose the rest is and how to find them.
	let usage = "the console's Billing (or with `lk cloud usage`)";
	let step = match (
		role.allows(Permission::ManageBilling),
		role.allows(Permission::ViewBilling),
		step,
	) {
		(true, _, Some(step)) => format!(
			" You can {step} in the console's Billing, and see the usage there (or with `lk cloud \
			 usage`)."
		),

		(_, true, None) if operates => format!(" You can see the usage in {usage}, and {grant}."),
		(_, true, None) => format!(" You can see the usage in {usage}."),
		(false, true, Some(step)) => format!(
			" You can see the usage in {usage}; the {} of `{slug}` {step} there{listed}.",
			crate::access::who_may(Permission::ManageBilling)
		),
		(false, false, Some(step)) => format!(
			" The {} of `{slug}` {step} in the console's Billing{listed}.",
			crate::access::who_may(Permission::ManageBilling)
		),

		(_, false, None) if operates => format!(" You can {grant}."),
		(_, false, None) => String::new(),
	};
	Ok(format!(
		"spend_cap_reached: {reached}. Nothing new ships, and its environments stay stopped \
		 {until}. Their data, domains and secrets are kept.{step}"
	))
}

/// What a refusal at the cap says happened, for the plan `organization`
/// is on.
async fn cap_reached(
	db: &impl leptoskit_db::Read,
	shipping: &Shipping,
	organization: &Org,
) -> rpc::Result<String> {
	let slug = &organization.slug;
	Ok(match priced(shipping, organization) {
		Ok((_, plan)) => {
			let pays_nothing = nothing_pays(plan, cap_basis(db, shipping, organization.id).await?);
			at_the_cap(slug, plan, pays_nothing)
		}
		Err(_) => format!(
			"`{slug}` has used what its plan allows this month ({})",
			month_words(leptoskit_db::now())
		),
	})
}

/// Each process of `scale` over `organization`'s plan limits, the app
/// first, with the scale nearest its own that the plan allows
/// ([`ProcessScale::within_plan`](crate::projects::ProcessScale::within_plan)),
/// as the console's over-the-limits card offers it.
pub(crate) fn over_limits(
	shipping: &Shipping,
	organization: &Org,
	scale: &crate::projects::EnvironmentScale,
) -> Vec<crate::projects::ProcessOver> {
	let Some(limits) = limits(shipping, organization) else {
		return Vec::new();
	};
	processes_over(shipping, organization, scale)
		.into_iter()
		.filter_map(|process| {
			let current = if process == "app" {
				Some(&scale.app)
			} else {
				scale.services.get(&process)
			}?;

			Some(crate::projects::ProcessOver {
				fits: current.within_plan(
					limits.max_size,
					limits.max_replicas,
					limits.require_sleep,
				),
				process,
			})
		})
		.collect()
}

/// The refusal for an environment the cloud stopped over its plan's
/// limits: it names the organisation and its plan, and each process over
/// them with a command that brings it within them ([`over_limits`], the
/// scale the console's card offers); or, where this cloud sells plans, a
/// plan that allows this one; where it sells none, its operators grant
/// one.
pub(crate) fn stopped_over_limits(
	shipping: &Shipping,
	organization: &Org,
	environment: &Environment,
) -> rpc::Error {
	let sells = shipping.payments.is_some() || shipping.solana_payments.is_some();
	let name = &environment.name;
	let slug = &organization.slug;
	let plan = plan_called(shipping, organization);
	let command = |over: &crate::projects::ProcessOver| {
		let which = if over.process == "app" {
			String::new()
		} else {
			format!(" --process {}", over.process)
		};

		format!("`lk cloud env update {name}{which} {}`", over.fits.flags())
	};
	let over = over_limits(shipping, organization, &environment.scale.0);

	if over.is_empty() {
		// The plan or the scale changed since it stopped, and nothing has
		// started it again yet.
		return rpc::Error::conflict(format!(
			"plan_limit_exceeded: `{name}` stopped for asking more than the {plan} plan of \
			 `{slug}` allowed, and every process fits now: `lk cloud env wake {name}` starts \
			 it again. Its data, domains and secrets are kept"
		));
	}

	let change = match over.as_slice() {
		[one] => format!(
			"the `{}` process is over the plan's limits; change its scale with {}",
			one.process,
			command(one)
		),
		several => format!(
			"the {} processes are over the plan's limits; change each one's scale: {}",
			list(
				&several
					.iter()
					.map(|one| format!("`{}`", one.process))
					.collect::<Vec<_>>()
			),
			list(&several.iter().map(command).collect::<Vec<_>>())
		),
	};

	rpc::Error::conflict(format!(
		"plan_limit_exceeded: `{name}` asks for more than the {plan} plan of `{slug}` allows: \
		 {change}. It starts again once every process fits, {}. Its data, domains and secrets \
		 are kept",
		if sells {
			format!("or once `{slug}` moves to a plan that allows this one")
		} else {
			format!("or once this cloud's operators grant `{slug}` a plan that allows this one")
		}
	))
}

/// [`stopped_over_limits`] as `access`'s caller reads it on the
/// environment's status: someone who may change the scale and wake it gets
/// the refusal's commands; anyone else is told who does, as the console
/// tells them, with no command they couldn't run.
pub(crate) fn stopped_over_limits_for(
	shipping: &Shipping,
	access: &authorize::Access,
	environment: &Environment,
) -> rpc::Error {
	use crate::access::who_may;

	let organization = &access.organization;

	if access.role_allows(Permission::ManageEnvironments) && access.role_allows(Permission::Deploy)
	{
		return stopped_over_limits(shipping, organization, environment);
	}

	let sells = shipping.payments.is_some() || shipping.solana_payments.is_some();
	let name = &environment.name;
	let slug = &organization.slug;
	let plan = plan_called(shipping, organization);
	let either = |permission| who_may(permission).replace(" and ", " or ");
	let listed = access.where_members_are();

	if over_limits(shipping, organization, &environment.scale.0).is_empty() {
		return rpc::Error::conflict(format!(
			"plan_limit_exceeded: `{name}` stopped for asking more than the {plan} plan of \
			 `{slug}` allowed, and every process fits now: it starts again once one of the {} of \
			 `{slug}` wakes it{listed}. Its data, domains and secrets are kept",
			either(Permission::Deploy)
		));
	}

	// Someone who may change the plan is told that's their step, and
	// where, as the console's card links them to Billing.
	let move_it = if !sells {
		format!("or once this cloud's operators grant `{slug}` a plan that allows this one")
	} else if access.role.allows(Permission::ManageBilling) {
		format!("or once you move `{slug}` to a plan that allows this one in the console's Billing")
	} else {
		format!("or once `{slug}` moves to a plan that allows this one")
	};

	rpc::Error::conflict(format!(
		"plan_limit_exceeded: `{name}` asks for more than the {plan} plan of `{slug}` allows. It \
		 starts again once one of the {} of `{slug}` changes its scale to one the {plan} plan \
		 allows{listed}, {move_it}. Its data, domains and secrets are kept",
		either(Permission::ManageEnvironments),
	))
}

/// `a`, `a and b`, `a, b and c`.
fn list(items: &[String]) -> String {
	match items {
		[] => String::new(),
		[one] => one.clone(),
		[head @ .., last] => format!("{} and {last}", head.join(", ")),
	}
}

/// The processes of `scale` over `organization`'s plan limits, by name,
/// the app first.
fn processes_over(
	shipping: &Shipping,
	organization: &Org,
	scale: &crate::projects::EnvironmentScale,
) -> Vec<String> {
	let over = |process: &crate::projects::ProcessScale| {
		let alone = crate::projects::EnvironmentScale {
			app: *process,
			services: std::collections::BTreeMap::new(),
		};
		refuse_scale_above_plan(shipping, organization, &alone, ScaleFrom::Release).is_err()
	};
	std::iter::once(("app", &scale.app))
		.chain(
			scale
				.services
				.iter()
				.map(|(name, process)| (name.as_str(), process)),
		)
		.filter(|(_, process)| over(process))
		.map(|(name, _)| name.to_owned())
		.collect()
}

/// `Forbidden` (`quota_exceeded`) when `account` has made as many unpaid
/// organisations (on the starting plan, or on a live grant, with no
/// subscription running) as the starting plan lets one person make. Every
/// allowance and limit is an organisation's, so without this one person has
/// as many of each as they care to make organisations, or can slip past the
/// limit during a trial. An organisation a subscription pays for never
/// counts, whatever plan a grant puts it on.
///
/// # Errors
///
/// That, or when the database fails.
pub(crate) async fn refuse_another_organization(
	db: &impl leptoskit_db::Read,
	shipping: &Shipping,
	account: Id<Account>,
) -> rpc::Result<()> {
	match organization_room(db, shipping, account).await? {
		Some(room) if room.full() => {
			// An operator is told where the limit is set, as the console
			// tells them.
			let operator = super::is_operator(db, account).await?;
			Err(rpc::Error::forbidden(format!(
				"quota_exceeded: {} ({}): {}",
				room.at_limit(),
				room.counted(),
				room.way_on(operator)
			)))
		}

		_ => Ok(()),
	}
}

/// How many unpaid organisations `account` may make and has made
/// ([`refuse_another_organization`]'s count), or `None` where the
/// starting plan sets no limit.
///
/// # Errors
///
/// When the database fails.
pub(crate) async fn organization_room(
	db: &impl leptoskit_db::Read,
	shipping: &Shipping,
	account: Id<Account>,
) -> rpc::Result<Option<crate::account::OrganizationRoom>> {
	let plan = shipping.starting_plan();
	let Some(starting) = shipping
		.catalogue
		.as_ref()
		.and_then(|catalogue| catalogue.plan(plan))
	else {
		return Ok(None);
	};
	let personal = crate::tables::Tenant::query()
		.filter(|row| row.personal_owner.eq(Some(account)))
		.first(db)
		.await?;
	let overrides = personal
		.and_then(|tenant| tenant.limit_overrides)
		.map(|limits| limits.0)
		.unwrap_or_default();
	let Some(limit) = overrides
		.organizations
		.resolve(starting.limits.organizations)
	else {
		return Ok(None);
	};
	let made: Vec<Id<Organization>> = crate::tables::Tenant::query()
		.filter(|row| row.created_by.eq(account))
		.all(db)
		.await?
		.into_iter()
		.map(|organization| organization.id)
		.collect();
	let mut grants = HashMap::new();
	let mut accounts = HashMap::new();

	for chunk in made.chunks(ENFORCE_CHUNK) {
		for billing in BillingAccount::query()
			.filter(|row| row.organization_id.in_list(chunk.to_vec()))
			.all(db)
			.await?
		{
			accounts.insert(billing.organization_id, billing);
		}

		for grant in crate::tables::PlanGrant::query()
			.filter(|row| row.organization_id.in_list(chunk.to_vec()))
			.all(db)
			.await?
		{
			grants.insert(grant.organization_id, grant);
		}
	}

	let now = leptoskit_db::now();
	// Payment first: what a subscription pays for never counts. Of the rest,
	// one on a live grant counts, and so does one on the starting plan by
	// the rule, a grant past its date being no grant.
	let count = made
		.iter()
		.filter(|id| {
			let account = accounts.get(id);

			if account.is_some_and(super::plans::pays) {
				return false;
			}

			let grant = grants.get(id);
			grant.is_some_and(|grant| super::plans::is_live(grant, now))
				|| super::plans::decide(plan, grant, account, now) == plan
		})
		.count();
	let count = u64::try_from(count).unwrap_or(u64::MAX);

	let sells = shipping.payments.is_some() || shipping.solana_payments.is_some();
	Ok(Some(crate::account::OrganizationRoom {
		limit,
		made: count,
		plan: starting.name.clone(),
		sells,
	}))
}

/// `Forbidden` (`quota_exceeded`) when `organization` has as many projects
/// as its plan allows.
///
/// # Errors
///
/// That, or when the database fails.
pub(crate) async fn refuse_another_project(
	db: &impl leptoskit_db::Read,
	shipping: &Shipping,
	organization: &Org,
	role: crate::access::Role,
	account: Id<Account>,
) -> rpc::Result<()> {
	if let Some(error) = unpriced_error(shipping, organization) {
		return Err(error);
	}

	let Some(Limits {
		projects: Some(limit),
		..
	}) = limits(shipping, organization)
	else {
		return Ok(());
	};
	let organization_id = organization.id;
	let count = Project::query()
		.filter(|row| row.organization_id.eq(organization_id))
		.count(db)
		.await?;

	if count >= limit {
		// What makes room depends on who asks, as the console's New project
		// says it.
		let sells = shipping.payments.is_some() || shipping.solana_payments.is_some();
		let operator = !sells && super::is_operator(db, account).await?;
		return Err(rpc::Error::forbidden(format!(
			"quota_exceeded: {}: {}",
			crate::billing::projects_at_limit(
				&organization.name,
				count,
				limit,
				&plan_called(shipping, organization)
			),
			crate::billing::project_room(
				&organization.name,
				&organization.slug,
				role,
				sells,
				operator,
				crate::billing::Said::CommandLine,
			),
		)));
	}

	Ok(())
}

/// Where a scale over the plan came from, so its refusal names the change
/// that lasts.
#[derive(Clone, Copy, Debug)]
pub(crate) enum ScaleFrom<'a> {
	/// A release's own, as a rollback returns to it: the refusal names the
	/// scale that fits, and no command.
	Release,
	/// The environment's saved scale, set with `lk cloud env update` (named
	/// here), which is what changes it.
	Saved(&'a str),
	/// `leptoskit.toml`'s `[cloud.environments.<name>]`, as a deployment
	/// reads it: the keys to change there, and `lk cloud env update`, which
	/// lasts one deployment, as the one-off.
	Config(&'a str),
}

/// `Forbidden` (`quota_exceeded`) when any process scale exceeds the
/// organisation's plan limits (`max_size`, `max_replicas`, or `require_sleep`),
/// naming the change that fits the scale `from` where it came from.
///
/// # Errors
///
/// `Forbidden` (`quota_exceeded`) when a process asks for more than the plan
/// allows.
pub(crate) fn refuse_scale_above_plan(
	shipping: &Shipping,
	organization: &Org,
	scale: &crate::projects::EnvironmentScale,
	from: ScaleFrom<'_>,
) -> rpc::Result<()> {
	refuse_changed_scale_above_plan(shipping, organization, None, scale, from)
}

/// [`refuse_scale_above_plan`] for an edit of `before`: only a process the
/// edit changes, or names for the first time, is held to the plan. A
/// process left as it was isn't refused, so an environment with several
/// processes over its plan's limits is brought within them one process at
/// a time, as the console's over-the-limits card offers; the edit that
/// leaves none over is the one that starts it again
/// (`deployments::apply_live_scale`).
///
/// The refusal names the organisation and its plan, every limit the
/// process passes at once, and the way on: the scale nearest the asked one
/// that the plan allows ([`ProcessScale::within_plan`], as
/// [`stopped_over_limits`] and the console's card offer it), or another
/// plan, as this cloud gives one.
///
/// # Errors
///
/// `Forbidden` (`quota_exceeded`) when a process the edit changes asks for
/// more than the plan allows.
///
/// [`ProcessScale::within_plan`]: crate::projects::ProcessScale::within_plan
pub(crate) fn refuse_changed_scale_above_plan(
	shipping: &Shipping,
	organization: &Org,
	before: Option<&crate::projects::EnvironmentScale>,
	scale: &crate::projects::EnvironmentScale,
	from: ScaleFrom<'_>,
) -> rpc::Result<()> {
	if let Some(error) = unpriced_error(shipping, organization) {
		return Err(error);
	}

	let Some(plan_limits) = limits(shipping, organization) else {
		return Ok(());
	};
	let slug = &organization.slug;
	let plan = plan_called(shipping, organization);
	let sells = shipping.payments.is_some() || shipping.solana_payments.is_some();
	let check_process = |name: &str, process: &crate::projects::ProcessScale| -> rpc::Result<()> {
		let mut asks = Vec::new();
		let mut allows = Vec::new();

		if let Some(max_size) = plan_limits.max_size
			&& process.size > max_size
		{
			asks.push(format!("size `{}`", process.size));
			allows.push(format!("sizes up to `{max_size}`"));
		}

		if let Some(max_replicas) = plan_limits.max_replicas
			&& (process.max > max_replicas || process.min > max_replicas)
		{
			let most = process.max.max(process.min);
			asks.push(format!(
				"up to {most} instance{}",
				if most == 1 { "" } else { "s" }
			));
			allows.push(format!(
				"at most {max_replicas} instance{}",
				if max_replicas == 1 { "" } else { "s" }
			));
		}

		if plan_limits.require_sleep
			&& (process.sleep != crate::size::Sleep::WhenIdle || process.min > 0)
		{
			asks.push("to stay awake".to_owned());
			allows.push("processes that sleep when idle".to_owned());
		}

		if asks.is_empty() {
			return Ok(());
		}

		let fits = process
			.within_plan(
				plan_limits.max_size,
				plan_limits.max_replicas,
				plan_limits.require_sleep,
			)
			.flags();
		let fitting = process.within_plan(
			plan_limits.max_size,
			plan_limits.max_replicas,
			plan_limits.require_sleep,
		);
		let update = |environment: &str| {
			let which = if name == "app" {
				String::new()
			} else {
				format!(" --process {name}")
			};

			format!("`lk cloud env update {environment}{which} {fits}`")
		};
		let other = if sells {
			format!("or move `{slug}` to a plan that allows it")
		} else {
			format!("or this cloud's operators can grant `{slug}` a plan that allows it")
		};

		let way = match from {
			ScaleFrom::Release => format!("the scale `{fits}` fits, {other}"),
			ScaleFrom::Saved(environment) => format!("{} fits, {other}", update(environment)),
			ScaleFrom::Config(environment) => {
				let keys = config_keys(process, &fitting, name == "app");
				if keys.is_empty() {
					// A service over only for staying awake sleeps as the
					// app does: the command says it whole.
					return Err(rpc::Error::forbidden(format!(
						"quota_exceeded: `{name}` asks for {}, and the {plan} plan of `{slug}` \
						 allows {}; {} fits, {other}",
						list(&asks),
						list(&allows),
						update(environment),
					)));
				}
				let table = if name == "app" {
					format!("[cloud.environments.{environment}]")
				} else {
					format!("[cloud.environments.{environment}.services.{name}]")
				};

				format!(
					"to fit, set {} under `{table}` in `leptoskit.toml` (for one deployment only, \
					 {} fits), {other}",
					list(&keys),
					update(environment),
				)
			}
		};

		Err(rpc::Error::forbidden(format!(
			"quota_exceeded: `{name}` asks for {}, and the {plan} plan of `{slug}` allows {}; {way}",
			list(&asks),
			list(&allows),
		)))
	};

	if before.is_none_or(|before| before.app != scale.app) {
		check_process("app", &scale.app)?;
	}

	for (name, service) in &scale.services {
		if before.is_none_or(|before| before.services.get(name) != Some(service)) {
			check_process(name, service)?;
		}
	}

	Ok(())
}

/// The `leptoskit.toml` keys that differ between `asked` and `fits`, as
/// they're written there: `size = "xs"`, `min = 0`. A service has no
/// `sleep` key: it sleeps as the app does.
fn config_keys(
	asked: &crate::projects::ProcessScale,
	fits: &crate::projects::ProcessScale,
	app: bool,
) -> Vec<String> {
	asked.keys_to(fits, app)
}

/// `Forbidden` (`quota_exceeded`) when `organization` has as many custom
/// domains as its plan allows, over every environment it has.
///
/// # Errors
///
/// That, or when the database fails.
pub(crate) async fn refuse_another_domain(
	db: &impl leptoskit_db::Read,
	shipping: &Shipping,
	organization: &Org,
) -> rpc::Result<()> {
	let Some((limit, count)) = domains_allowed(db, shipping, organization).await? else {
		return Ok(());
	};

	if count < limit {
		return Ok(());
	}

	let slug = &organization.slug;
	Err(rpc::Error::forbidden(if limit == 0 {
		format!(
			"quota_exceeded: custom domains aren't part of the {} plan of `{slug}`: to add one, {}",
			plan_called(shipping, organization),
			way_to_more(shipping, slug),
		)
	} else {
		format!(
			"quota_exceeded: the {} plan of `{slug}` allows {limit} custom domain{}, and it has \
			 that many over all its projects: remove one it no longer needs (`lk cloud domain \
			 list` lists an environment's), or {}",
			plan_called(shipping, organization),
			if limit == 1 { "" } else { "s" },
			way_to_more(shipping, slug),
		)
	}))
}

/// `Forbidden` (`quota_exceeded`) when `project`, with its `moving` custom
/// domains, would take `organization` past what its plan allows.
///
/// # Errors
///
/// That, or when the database fails.
pub(crate) async fn refuse_domains_moving_in(
	db: &impl leptoskit_db::Read,
	shipping: &Shipping,
	organization: &Org,
	project: &str,
	moving: u64,
) -> rpc::Result<()> {
	if moving == 0 {
		return Ok(());
	}

	let Some((limit, count)) = domains_allowed(db, shipping, organization).await? else {
		return Ok(());
	};

	if count.saturating_add(moving) <= limit {
		return Ok(());
	}

	let slug = &organization.slug;
	let domains =
		|count: u64| format!("{count} custom domain{}", if count == 1 { "" } else { "s" });
	let allows = match (limit, count) {
		(0, _) => "allows none".to_owned(),
		(_, 0) => format!("allows {limit}"),
		_ => format!("allows {limit}, of which it uses {count}"),
	};
	Err(rpc::Error::forbidden(format!(
		"quota_exceeded: `{project}` has {}, and the {} plan of `{slug}` {allows}: remove those it \
		 can do without first (`lk cloud domain remove <hostname> --confirm <hostname>`), or {}",
		domains(moving),
		plan_called(shipping, organization),
		way_to_more(shipping, slug),
	)))
}

/// How many custom domains `organization`'s plan allows, and how many it
/// has over every environment. `None` when its plan sets no limit.
///
/// # Errors
///
/// `Forbidden` when its plan has no price, or when the database fails.
async fn domains_allowed(
	db: &impl leptoskit_db::Read,
	shipping: &Shipping,
	organization: &Org,
) -> rpc::Result<Option<(u64, u64)>> {
	if let Some(error) = unpriced_error(shipping, organization) {
		return Err(error);
	}

	let Some(Limits {
		custom_domains: Some(limit),
		..
	}) = limits(shipping, organization)
	else {
		return Ok(None);
	};
	let organization_id = organization.id;
	let projects: Vec<Id<Project>> = Project::query()
		.filter(|row| row.organization_id.eq(organization_id))
		.all(db)
		.await?
		.into_iter()
		.map(|row| row.id)
		.collect();
	let environments: Vec<Id<Environment>> = if projects.is_empty() {
		Vec::new()
	} else {
		Environment::query()
			.filter(|row| row.project_id.in_list(projects.clone()))
			.all(db)
			.await?
			.into_iter()
			.map(|row| row.id)
			.collect()
	};
	let count = if environments.is_empty() {
		0
	} else {
		Domain::query()
			.filter(|row| row.environment_id.in_list(environments.clone()))
			.count(db)
			.await?
	};

	Ok(Some((limit, count)))
}

/// Chunk size for batched `IN (...)` queries in limit enforcement.
const ENFORCE_CHUNK: usize = 500;

/// Whether `organization` has reached its monthly spend cap (or exhausted a
/// free plan's included usage). Unpriced organisations never reach a cap:
/// there is no bill, and [`plan_limits_exceeded`] refuses them instead.
async fn is_cap_reached(
	db: &impl leptoskit_db::Read,
	shipping: &Shipping,
	organization: &Org,
	month: &str,
) -> leptoskit_db::Result<bool> {
	let Ok((catalogue, plan)) = priced(shipping, organization) else {
		return Ok(false);
	};
	let rows = metering::rows(db, organization.id, month).await?;
	let summary = bill(
		catalogue,
		plan,
		metering::total(&rows),
		cap_basis(db, shipping, organization.id).await?,
	);
	Ok(summary.cap_reached)
}

/// Synthetic `meter_exports.meter` code tracking cumulative Solana metered
/// overage minor units already collected for an organisation in a UTC month.
pub(crate) const SOLANA_OVERAGE_METER: &str = "solana_overage_minor";

/// Maximum organisations per batched `IN (...)` lookup in billing queries.
const BILLING_ORG_BATCH: usize = 500;

/// Computes `(pending_overage_minor, spend_cap_minor)` for each
/// `(organization, account)` pair in `accounts`, batching plan-grant,
/// usage-total, and collected-overage lookups across all organisations.
pub(crate) async fn pending_solana_overages(
	db: &impl leptoskit_db::Read,
	shipping: &Shipping,
	accounts: &[(&Org, &BillingAccount)],
	period: &str,
) -> leptoskit_db::Result<HashMap<Id<Organization>, (u64, Option<u64>)>> {
	if accounts.is_empty() {
		return Ok(HashMap::new());
	}

	let allow_overages = shipping
		.solana_payments
		.as_ref()
		.is_some_and(|config| config.allow_overages);
	let mut results: HashMap<Id<Organization>, (u64, Option<u64>)> =
		HashMap::with_capacity(accounts.len());
	struct PendingSolanaOverageCheck<'a> {
		org_id: Id<Organization>,
		catalogue: &'a Catalogue,
		plan: &'a Plan,
		basis: CapBasis,
		spend_cap: Option<u64>,
	}

	let mut pending_checks: Vec<PendingSolanaOverageCheck<'_>> = Vec::new();

	for &(organization, account) in accounts {
		let Some((catalogue, plan)) = shipping.catalogue.as_ref().and_then(|catalogue| {
			account
				.subscribed_plan
				.as_deref()
				.and_then(|plan| catalogue.plan(plan))
				.map(|plan| (catalogue, plan))
		}) else {
			results.insert(organization.id, (0, None));
			continue;
		};

		// The subscription pays: its own cap, on its own plan.
		let basis = CapBasis {
			own: account.spend_cap,
			unbilled: false,
			metered: metered_billing(shipping, Some(account)),
		};
		let (spend_cap, _) = effective_cap(plan, basis);

		if plan.monthly.is_none() || plan.is_free() || !allow_overages {
			results.insert(organization.id, (0, spend_cap));
			continue;
		}

		pending_checks.push(PendingSolanaOverageCheck {
			org_id: organization.id,
			catalogue,
			plan,
			basis,
			spend_cap,
		});
	}

	if pending_checks.is_empty() {
		return Ok(results);
	}

	let mut candidate_ids: Vec<Id<Organization>> =
		pending_checks.iter().map(|check| check.org_id).collect();
	candidate_ids.sort_unstable();
	candidate_ids.dedup();
	let granted = super::plans::held_grant(db, &candidate_ids, period).await?;
	let mut billable_ids: Vec<Id<Organization>> = Vec::with_capacity(candidate_ids.len());

	for check in &pending_checks {
		if granted.contains(&check.org_id) {
			results.insert(check.org_id, (0, check.spend_cap));
		} else {
			billable_ids.push(check.org_id);
		}
	}

	billable_ids.sort_unstable();
	billable_ids.dedup();

	if billable_ids.is_empty() {
		return Ok(results);
	}

	let mut usage_by_org: HashMap<Id<Organization>, Vec<crate::tables::UsageTotal>> =
		HashMap::with_capacity(billable_ids.len());
	let mut collected_by_org: HashMap<Id<Organization>, u64> =
		HashMap::with_capacity(billable_ids.len());

	for batch in billable_ids.chunks(BILLING_ORG_BATCH) {
		for row in crate::tables::UsageTotal::query()
			.filter(|row| row.organization_id.in_list(batch.to_vec()) & row.period.eq(period))
			.all(db)
			.await?
		{
			usage_by_org
				.entry(row.organization_id)
				.or_default()
				.push(row);
		}

		for row in MeterExport::query()
			.filter(|row| {
				row.organization_id.in_list(batch.to_vec())
					& row.period.eq(period)
					& row.meter.eq(SOLANA_OVERAGE_METER)
			})
			.all(db)
			.await?
		{
			collected_by_org.insert(
				row.organization_id,
				u64::try_from(row.exported_quantity.max(0)).unwrap_or(0),
			);
		}
	}

	for check in pending_checks {
		if granted.contains(&check.org_id) {
			continue;
		}

		let rows = usage_by_org
			.get(&check.org_id)
			.map_or(&[][..], Vec::as_slice);
		let summary = bill(
			check.catalogue,
			check.plan,
			metering::total(rows),
			check.basis,
		);
		let capped_over = match summary.spend_cap {
			Some(cap) => summary.over.min(cap),
			None => summary.over,
		};
		let already_collected = collected_by_org.get(&check.org_id).copied().unwrap_or(0);
		results.insert(
			check.org_id,
			(
				capped_over.saturating_sub(already_collected),
				summary.spend_cap,
			),
		);
	}

	Ok(results)
}

#[cfg(test)]
pub(crate) async fn pending_solana_overage(
	db: &impl leptoskit_db::Read,
	shipping: &Shipping,
	organization: &Org,
	account: &BillingAccount,
	period: &str,
) -> leptoskit_db::Result<(u64, Option<u64>)> {
	let mut map = pending_solana_overages(db, shipping, &[(organization, account)], period).await?;
	Ok(map.remove(&organization.id).unwrap_or((0, None)))
}

/// Whether `live`'s planned processes exceed `organization`'s current plan
/// limits (`max_size`, `max_replicas`, or `require_sleep`). An organisation
/// whose plan has no price exceeds whatever limits would be: it is refused
/// and put to sleep, whatever its scale, so a plan dropped from the
/// catalogue can't keep anything running unlimited.
fn plan_limits_exceeded(
	shipping: &Shipping,
	organization: &Org,
	environment_name: &str,
	live: &Deployment,
	cluster_wakes_sleeping: bool,
) -> bool {
	if refuse_unpriced(shipping, organization).is_err() {
		return true;
	}

	let Some(plan_limits) = limits(shipping, organization) else {
		return false;
	};
	let resolved = (!cluster_wakes_sleeping)
		.then(|| crate::release::resolve(&live.config.0, environment_name).ok())
		.flatten();

	live.plan.0.processes.iter().any(|process| {
		if let Some(max_size) = plan_limits.max_size
			&& process.size > max_size
		{
			return true;
		}
		if let Some(max_replicas) = plan_limits.max_replicas
			&& (process.max > max_replicas || process.min > max_replicas)
		{
			return true;
		}
		if plan_limits.require_sleep && (!process.sleep || process.min > 0) {
			if cluster_wakes_sleeping {
				return true;
			}

			// On a cluster without KEDA wake-from-zero, `release::plan`
			// upgrades sleeping processes to `min = 1, sleep = false`.
			// Only flag `require_sleep` when the config itself requested
			// staying awake.
			if let Some(resolved) = &resolved {
				let stays_awake = if process.kind == leptoskit_cloud_runtime::ProcessKind::App {
					resolved.app.sleep != crate::size::Sleep::WhenIdle
						|| resolved.app.scale.min() > 0
				} else {
					resolved.services.get(&process.name).is_some_and(|svc| {
						svc.process.sleep != crate::size::Sleep::WhenIdle
							|| svc.process.scale.min() > 0
					})
				};
				if stays_awake {
					return true;
				}
			}
		}

		false
	})
}

/// Refuses waking or resuming `live` when `organization`'s current plan limits
/// no longer permit `live`'s planned scale.
///
/// # Errors
///
/// `Conflict` (`plan_limit_exceeded`) when `live` exceeds `organization`'s
/// current plan limits, or when the database fails.
pub(crate) async fn refuse_plan_limits_for_live(
	tx: &Tx,
	shipping: &Shipping,
	organization: &Org,
	environment: &Environment,
	placement: &Placement,
	live: &Deployment,
) -> rpc::Result<()> {
	let cluster_id = placement.cluster_id;
	let cluster = Cluster::query()
		.filter(|row| row.id.eq(cluster_id))
		.one(tx)
		.await?;

	if let Some(unpriced) = unpriced_error(shipping, organization) {
		return Err(unpriced);
	}
	if plan_limits_exceeded(
		shipping,
		organization,
		&environment.name,
		live,
		cluster.facts.0.wakes_sleeping,
	) {
		if over_limits(shipping, organization, &environment.scale.0).is_empty() {
			// The saved scale fits, but the live deployment was built before
			// it: waking replays that deployment, so only a new one starts
			// the environment within the plan.
			let name = &environment.name;
			return Err(rpc::Error::conflict(format!(
				"plan_limit_exceeded: the live deployment of `{name}` asks for more than the {} \
				 plan of `{}` allows, and its saved scale fits: a new deployment, from the app's \
				 folder, ships the code there now at the saved scale (`lk cloud deploy \
				 --environment {name}`)",
				plan_called(shipping, organization),
				organization.slug,
			)));
		}

		return Err(stopped_over_limits(shipping, organization, environment));
	}
	Ok(())
}

pub(crate) async fn environment_has_active_job(
	tx: &Tx,
	environment_id: Id<Environment>,
) -> leptoskit_db::Result<bool> {
	Job::query()
		.filter(|job| {
			job.environment_id.eq(Some(environment_id))
				& (job.state.eq(JobState::Queued)
					| job.state.eq(JobState::Leased)
					| job.state.eq(JobState::Unknown))
		})
		.exists(tx)
		.await
}

/// Marks `placement` suspended and queues a `SuspendEnvironment` job in `tx`,
/// returning `true` when queued. Never touches databases, volumes, domains,
/// or secrets.
async fn queue_suspend_in_tx(
	tx: &Tx,
	organization: &Org,
	project: &Project,
	environment: &Environment,
	placement: &mut Placement,
	reason: SuspendReason,
	mode: SuspendMode,
) -> rpc::Result<bool> {
	if placement.removing
		|| placement.suspended_reason.is_some()
		|| environment_has_active_job(tx, environment.id).await?
	{
		return Ok(false);
	}

	placement.suspended_reason = Some(reason.as_str().to_owned());
	placement.save(tx).await?;

	let env_ref = deployments::environment_ref(organization, project, environment);
	jobs::queue(
		tx,
		Queue {
			organization: organization.id,
			deployment: None,
			environment: Some(environment.id),
			cluster: Some(placement.cluster_id),
			requirements: Vec::new(),
			max_attempts: 1,
			input: StoredInput::SuspendEnvironment(SuspendEnvironmentInput {
				environment: RuntimeValue(env_ref),
				reason,
				mode,
			}),
		},
	)
	.await?;

	let action = match reason {
		SuspendReason::IdleHibernation => "environment.hibernate",
		SuspendReason::SpendCapReached | SuspendReason::PlanLimitExceeded => "environment.suspend",
	};

	audit::record_organization_system(
		tx,
		action,
		organization.id,
		Some(project.id),
		Some(format!("{} ({reason})", environment.name)),
	)
	.await?;
	Ok(true)
}

/// Immediately suspends any active live environments belonging to
/// `organization` whose scale exceeds its newly applied plan limits (for
/// example right after a Stripe downgrade webhook). Returns the number of
/// environments queued for suspension.
///
/// # Errors
///
/// When the database fails.
pub(crate) async fn suspend_for_plan_downgrade(
	tx: &Tx,
	services: &Services,
	organization: &Org,
) -> rpc::Result<u32> {
	let shipping = services.shipping();
	// An organisation whose plan has no price is suspended by
	// `plan_limits_exceeded` below, whatever its scale.
	if refuse_unpriced(shipping, organization).is_ok() && limits(shipping, organization).is_none() {
		return Ok(0);
	}

	let org_id = organization.id;
	let projects = Project::query()
		.filter(|row| row.organization_id.eq(org_id))
		.all(tx)
		.await?;

	if projects.is_empty() {
		return Ok(0);
	}

	let project_map: HashMap<Id<Project>, Project> =
		projects.into_iter().map(|p| (p.id, p)).collect();
	let project_ids: Vec<Id<Project>> = project_map.keys().copied().collect();

	let mut environments = Vec::new();

	for chunk in project_ids.chunks(ENFORCE_CHUNK) {
		environments.extend(
			Environment::query()
				.filter(|row| row.project_id.in_list(chunk.to_vec()))
				.all(tx)
				.await?,
		);
	}

	if environments.is_empty() {
		return Ok(0);
	}

	let mut suspended = 0_u32;

	for environment in environments {
		let env_id = environment.id;
		let Some(mut placement) = Placement::query()
			.filter(|row| {
				row.environment_id.eq(env_id)
					& row.removing.eq(false)
					& row.suspended_reason.is_null()
			})
			.first(tx)
			.await?
		else {
			continue;
		};
		let Some(live) = Deployment::query()
			.filter(|row| row.live_environment.eq(Some(env_id)))
			.first(tx)
			.await?
		else {
			continue;
		};
		let cluster_id = placement.cluster_id;

		let cluster = Cluster::query()
			.filter(|row| row.id.eq(cluster_id))
			.one(tx)
			.await?;
		if !plan_limits_exceeded(
			shipping,
			organization,
			&environment.name,
			&live,
			cluster.facts.0.wakes_sleeping,
		) {
			continue;
		}
		let Some(project) = project_map.get(&environment.project_id) else {
			continue;
		};
		if queue_suspend_in_tx(
			tx,
			organization,
			project,
			&environment,
			&mut placement,
			SuspendReason::PlanLimitExceeded,
			SuspendMode::Sleep,
		)
		.await?
		{
			suspended += 1;
		}
	}

	Ok(suspended)
}

/// A transient failure gets another chance on the next eligible sweep.
/// After two failures, leave time for the cluster to recover, even if
/// multiple control planes sweep every second. A successful release
/// starts a fresh sequence. The deployment index bounds the lookup.
const RESUME_RETRY_DELAY: chrono::TimeDelta = chrono::TimeDelta::minutes(15);

/// Both plan changes and sweeps leave the suspension in place until the
/// live release applies. A queued, leased or unknown job holds its turn.
async fn queue_automatic_resume(
	tx: &Tx,
	organization: &Org,
	project: &Project,
	environment: &Environment,
	placement: &Placement,
	live: &Deployment,
) -> rpc::Result<bool> {
	let Some(reason @ ("spend_cap_reached" | "plan_limit_exceeded")) =
		placement.suspended_reason.as_deref()
	else {
		return Ok(false);
	};

	if placement.schema_uncertain
		|| live.unknown
		|| environment_has_active_job(tx, environment.id).await?
	{
		return Ok(false);
	}

	let releases = Job::query()
		.filter(|job| job.deployment_id.eq(Some(live.id)) & job.kind.eq(JobKind::Release))
		.order_by(|job| job.created_at.desc())
		.order_by(|job| job.id.desc())
		.limit(2)
		.all(tx)
		.await?;

	if let Some(last) = releases.first() {
		if matches!(
			last.outcome.0,
			Some(JobOutcome::Release(ReleaseOutcome::MigrationsFailed { .. }))
		) {
			return Ok(false);
		}

		if releases.len() == 2
			&& last.updated_at > leptoskit_db::now() - RESUME_RETRY_DELAY
			&& releases.iter().all(|job| {
				!matches!(
					job.outcome.0,
					Some(JobOutcome::Release(ReleaseOutcome::Applied))
				)
			}) {
			return Ok(false);
		}
	}

	if !deployments::queue_resume_release(
		tx,
		organization,
		project,
		environment,
		placement,
		live,
		deployments::RESUMING,
	)
	.await?
	{
		return Ok(false);
	}
	audit::record_organization_system(
		tx,
		"environment.resume",
		organization.id,
		Some(project.id),
		Some(format!("{} (was {reason})", environment.name)),
	)
	.await?;
	Ok(true)
}

/// Immediately queues resume `Release` jobs inside `tx` for placed
/// environments of `organization` that were suspended for `plan_limit_exceeded`
/// or `spend_cap_reached` and are now back within the organisation's plan
/// limits and spend cap (for example right after upgrading via Solana
/// Subscriptions). Returns the number of environments queued to resume.
///
/// # Errors
///
/// When the database fails.
pub(crate) async fn resume_eligible_for_organization(
	tx: &Tx,
	services: &Services,
	organization: &Org,
) -> rpc::Result<u32> {
	let shipping = services.shipping();

	if shipping.catalogue.is_none() {
		return Ok(0);
	}

	let month = metering::period(leptoskit_db::now());

	if is_cap_reached(tx, shipping, organization, &month).await? {
		return Ok(0);
	}

	let org_id = organization.id;
	let projects = Project::query()
		.filter(|row| row.organization_id.eq(org_id))
		.all(tx)
		.await?;

	if projects.is_empty() {
		return Ok(0);
	}

	let project_map: HashMap<Id<Project>, Project> =
		projects.into_iter().map(|p| (p.id, p)).collect();
	let project_ids: Vec<Id<Project>> = project_map.keys().copied().collect();

	let mut environments = Vec::new();

	for chunk in project_ids.chunks(ENFORCE_CHUNK) {
		environments.extend(
			Environment::query()
				.filter(|row| row.project_id.in_list(chunk.to_vec()))
				.all(tx)
				.await?,
		);
	}

	if environments.is_empty() {
		return Ok(0);
	}

	let mut resumed = 0_u32;

	for environment in environments {
		let env_id = environment.id;
		let Some(placement) = Placement::query()
			.filter(|row| {
				row.environment_id.eq(env_id)
					& row.removing.eq(false)
					& row.suspended_reason.is_not_null()
			})
			.first(tx)
			.await?
		else {
			continue;
		};
		let Some(live) = Deployment::query()
			.filter(|row| row.live_environment.eq(Some(env_id)))
			.first(tx)
			.await?
		else {
			continue;
		};
		let cluster_id = placement.cluster_id;

		let cluster = Cluster::query()
			.filter(|row| row.id.eq(cluster_id))
			.one(tx)
			.await?;
		if plan_limits_exceeded(
			shipping,
			organization,
			&environment.name,
			&live,
			cluster.facts.0.wakes_sleeping,
		) {
			continue;
		}
		let Some(project) = project_map.get(&environment.project_id) else {
			continue;
		};

		if queue_automatic_resume(tx, organization, project, &environment, &placement, &live)
			.await?
		{
			resumed += 1;
		}
	}

	Ok(resumed)
}

/// Clears `suspended_reason` if a `SuspendEnvironment` job failed, so the next
/// sweeper pass can retry enforcing the limit.
///
/// # Errors
///
/// When the database fails.
pub(crate) async fn suspend_failed(tx: &Tx, job: &Job) -> rpc::Result<()> {
	let Some(environment_id) = job.environment_id else {
		return Ok(());
	};

	if let Some(mut placement) = Placement::query()
		.filter(|row| row.environment_id.eq(environment_id) & row.removing.eq(false))
		.first(tx)
		.await?
	{
		placement.suspended_reason = None;
		placement.save(tx).await?;
	}
	Ok(())
}

/// Enforces spend caps and plan limits across all placed live environments,
/// queueing `SuspendEnvironment` (`Sleep`) jobs for environments over their
/// cap or plan limits and queueing resume `Release` jobs once an organisation
/// is back within limits (for example after raising its cap, upgrading plans,
/// or rolling into a new UTC billing month).
///
/// Returns `(suspended, resumed)` counts.
///
/// # Errors
///
/// When the database fails.
pub(crate) async fn enforce_limits(services: &Services) -> rpc::Result<(u32, u32)> {
	let shipping = services.shipping();

	if shipping.catalogue.is_none() {
		return Ok((0, 0));
	}

	let db = services.db();
	let month = metering::period(leptoskit_db::now());
	let mut cap_cache: HashMap<Id<Organization>, bool> = HashMap::new();
	let mut suspended = 0_u32;
	let mut resumed = 0_u32;
	let mut cursor: Option<Id<Placement>> = None;

	loop {
		let placements = Placement::query()
			.filter(|row| {
				let active = row.removing.eq(false);
				match cursor {
					Some(after) => active & row.id.gt(after),
					None => active,
				}
			})
			.order_by(|row| row.id.asc())
			.limit(ENFORCE_CHUNK as u64)
			.all(db)
			.await?;
		let page_len = placements.len();

		if placements.is_empty() {
			break;
		}

		cursor = placements.last().map(|row| row.id);

		let ctx = load_enforcement_context(shipping, db, &placements).await?;

		for placement in placements {
			let outcome =
				enforce_one_placement(services, &placement, &ctx, &month, &mut cap_cache).await?;
			suspended += u32::from(outcome == EnforcementAction::Suspended);
			resumed += u32::from(outcome == EnforcementAction::Resumed);
		}

		if page_len < ENFORCE_CHUNK {
			break;
		}
	}

	Ok((suspended, resumed))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum EnforcementAction {
	None,
	Suspended,
	Resumed,
}

struct EnforcementContext {
	envs: HashMap<Id<Environment>, Environment>,
	lives: HashMap<Id<Environment>, Deployment>,
	projects: HashMap<Id<Project>, Project>,
	orgs: HashMap<Id<Organization>, Org>,
	clusters: HashMap<Id<Cluster>, Cluster>,
}

async fn load_enforcement_context(
	shipping: &Shipping,
	db: &leptoskit_db::Db,
	placements: &[Placement],
) -> leptoskit_db::Result<EnforcementContext> {
	let env_ids: Vec<Id<Environment>> = placements.iter().map(|p| p.environment_id).collect();
	let envs: HashMap<Id<Environment>, Environment> = Environment::query()
		.filter(|row| row.id.in_list(env_ids.clone()))
		.all(db)
		.await?
		.into_iter()
		.map(|e| (e.id, e))
		.collect();
	let lives: HashMap<Id<Environment>, Deployment> = Deployment::query()
		.filter(|row| row.live_environment.in_list(env_ids))
		.all(db)
		.await?
		.into_iter()
		.filter_map(|d| d.live_environment.map(|id| (id, d)))
		.collect();
	let mut project_ids: Vec<Id<Project>> = envs.values().map(|e| e.project_id).collect();
	project_ids.sort_unstable();
	project_ids.dedup();
	let projects: HashMap<Id<Project>, Project> = if project_ids.is_empty() {
		HashMap::new()
	} else {
		Project::query()
			.filter(|row| row.id.in_list(project_ids))
			.all(db)
			.await?
			.into_iter()
			.map(|p| (p.id, p))
			.collect()
	};

	let mut org_ids: Vec<Id<Organization>> = projects.values().map(|p| p.organization_id).collect();
	org_ids.sort_unstable();
	org_ids.dedup();
	let mut orgs: HashMap<Id<Organization>, Org> = if org_ids.is_empty() {
		HashMap::new()
	} else {
		Org::all_of(db, org_ids)
			.await?
			.into_iter()
			.map(|o| (o.id, o))
			.collect()
	};

	// A grant that passed its date after the sweeper ended the last batch
	// decides nothing either.
	super::plans::current(db, shipping.starting_plan(), orgs.values_mut()).await?;
	let mut cluster_ids: Vec<Id<Cluster>> = placements.iter().map(|p| p.cluster_id).collect();
	cluster_ids.sort_unstable();
	cluster_ids.dedup();
	let clusters: HashMap<Id<Cluster>, Cluster> = Cluster::query()
		.filter(|row| row.id.in_list(cluster_ids))
		.all(db)
		.await?
		.into_iter()
		.map(|c| (c.id, c))
		.collect();

	Ok(EnforcementContext {
		envs,
		lives,
		projects,
		orgs,
		clusters,
	})
}

async fn enforce_one_placement(
	services: &Services,
	placement: &Placement,
	ctx: &EnforcementContext,
	month: &str,
	cap_cache: &mut HashMap<Id<Organization>, bool>,
) -> rpc::Result<EnforcementAction> {
	let Some(environment) = ctx.envs.get(&placement.environment_id) else {
		return Ok(EnforcementAction::None);
	};
	let Some(live) = ctx.lives.get(&placement.environment_id) else {
		return Ok(EnforcementAction::None);
	};
	let Some(project) = ctx.projects.get(&environment.project_id) else {
		return Ok(EnforcementAction::None);
	};
	let Some(organization) = ctx.orgs.get(&project.organization_id) else {
		return Ok(EnforcementAction::None);
	};
	let Some(cluster) = ctx.clusters.get(&placement.cluster_id) else {
		return Ok(EnforcementAction::None);
	};

	let shipping = services.shipping();
	let db = services.db();
	let over_cap = if let Some(&cached) = cap_cache.get(&organization.id) {
		cached
	} else {
		let reached = is_cap_reached(db, shipping, organization, month).await?;
		cap_cache.insert(organization.id, reached);
		reached
	};

	let over_plan = plan_limits_exceeded(
		shipping,
		organization,
		&environment.name,
		live,
		cluster.facts.0.wakes_sleeping,
	);

	let desired_reason = if over_cap {
		Some(SuspendReason::SpendCapReached)
	} else if over_plan {
		Some(SuspendReason::PlanLimitExceeded)
	} else {
		None
	};

	match placement.suspended_reason.as_deref() {
		None => {
			if desired_reason.is_some() && try_suspend_placement(services, placement.id).await? {
				return Ok(EnforcementAction::Suspended);
			}
		}
		Some(existing @ ("spend_cap_reached" | "plan_limit_exceeded")) => {
			let Some(reason) = desired_reason else {
				if try_resume_placement(services, placement.id).await? {
					return Ok(EnforcementAction::Resumed);
				}
				return Ok(EnforcementAction::None);
			};
			let target = reason.as_str();
			if existing != target {
				update_suspended_reason(db, placement.id, existing, target).await?;
			}
		}
		Some(_) => {}
	}

	Ok(EnforcementAction::None)
}

async fn update_suspended_reason(
	db: &leptoskit_db::Db,
	placement_id: Id<Placement>,
	existing: &str,
	target: &'static str,
) -> rpc::Result<()> {
	let existing = existing.to_owned();
	jobs::serializable(db, move |tx| {
		let existing = existing.clone();
		Box::pin(async move {
			// A pending wake owns its suspension until it finishes.
			if let Some(mut row) = Placement::query()
				.filter(|p| {
					p.id.eq(placement_id)
						& p.removing.eq(false)
						& p.suspended_reason.eq(existing.as_str())
				})
				.first(tx)
				.await? && !environment_has_active_job(tx, row.environment_id).await?
			{
				row.suspended_reason = Some(target.to_owned());
				row.save(tx).await?;
			}
			Ok(())
		})
	})
	.await
}

/// What an environment's placement runs, read in the transaction that acts
/// on it.
struct Placed {
	environment: Environment,
	project: Project,
	/// On the plan [`super::plans::decide`] gives it at the time of reading.
	organization: Org,
	live: Deployment,
}

/// What `placement` runs, read in `tx`, and why it should sleep by what is
/// in force now: its organisation over its spend cap, or its live
/// deployment over the limits of the plan the organisation is on now. A
/// grant that ended since the sweep decided decides nothing here, and one
/// put since then does. `None` when the environment isn't deployed.
async fn decide_in_tx(
	tx: &Tx,
	shipping: &Shipping,
	placement: &Placement,
) -> rpc::Result<Option<(Placed, Option<SuspendReason>)>> {
	let env_id = placement.environment_id;
	let Some(live) = Deployment::query()
		.filter(|row| row.live_environment.eq(Some(env_id)))
		.first(tx)
		.await?
	else {
		return Ok(None);
	};
	let Some(environment) = Environment::query()
		.filter(|row| row.id.eq(env_id))
		.first(tx)
		.await?
	else {
		return Ok(None);
	};
	let project_id = environment.project_id;
	let Some(project) = Project::query()
		.filter(|row| row.id.eq(project_id))
		.first(tx)
		.await?
	else {
		return Ok(None);
	};
	let org_id = project.organization_id;
	let Some(mut organization) = Org::find(tx, org_id).await? else {
		return Ok(None);
	};
	let cluster_id = placement.cluster_id;
	let cluster = Cluster::query()
		.filter(|row| row.id.eq(cluster_id))
		.one(tx)
		.await?;
	super::plans::current(
		tx,
		shipping.starting_plan(),
		std::iter::once(&mut organization),
	)
	.await?;
	let month = metering::period(leptoskit_db::now());
	let reason = if is_cap_reached(tx, shipping, &organization, &month).await? {
		Some(SuspendReason::SpendCapReached)
	} else if plan_limits_exceeded(
		shipping,
		&organization,
		&environment.name,
		&live,
		cluster.facts.0.wakes_sleeping,
	) {
		Some(SuspendReason::PlanLimitExceeded)
	} else {
		None
	};

	Ok(Some((
		Placed {
			environment,
			project,
			organization,
			live,
		},
		reason,
	)))
}

/// Puts the environment `placement_id` is for to sleep when, decided again
/// in this transaction ([`decide_in_tx`]), it is over its cap or its plan's
/// limits, for that reason. Answers whether it queued the sleep.
pub(crate) async fn try_suspend_placement(
	services: &Services,
	placement_id: Id<Placement>,
) -> rpc::Result<bool> {
	let owned = services.clone();
	jobs::serializable(services.db(), move |tx| {
		let services = owned.clone();
		Box::pin(async move {
			let Some(mut placement) = Placement::query()
				.filter(|row| {
					row.id.eq(placement_id)
						& row.removing.eq(false)
						& row.suspended_reason.is_null()
				})
				.first(tx)
				.await?
			else {
				return Ok(false);
			};
			let Some((placed, Some(reason))) =
				decide_in_tx(tx, services.with_pricing(tx).await?.shipping(), &placement).await?
			else {
				return Ok(false);
			};
			queue_suspend_in_tx(
				tx,
				&placed.organization,
				&placed.project,
				&placed.environment,
				&mut placement,
				reason,
				SuspendMode::Sleep,
			)
			.await
		})
	})
	.await
}

/// Wakes the environment `placement_id` is for, asleep for its cap or its
/// plan's limits, when, decided again in this transaction
/// ([`decide_in_tx`]), it is within both. Answers whether it queued the
/// wake.
pub(crate) async fn try_resume_placement(
	services: &Services,
	placement_id: Id<Placement>,
) -> rpc::Result<bool> {
	let owned = services.clone();
	jobs::serializable(services.db(), move |tx| {
		let services = owned.clone();
		Box::pin(async move {
			let Some(placement) = Placement::query()
				.filter(|row| {
					row.id.eq(placement_id)
						& row.removing.eq(false)
						& row.suspended_reason.is_not_null()
				})
				.first(tx)
				.await?
			else {
				return Ok(false);
			};
			let Some((placed, None)) =
				decide_in_tx(tx, services.with_pricing(tx).await?.shipping(), &placement).await?
			else {
				return Ok(false);
			};

			queue_automatic_resume(
				tx,
				&placed.organization,
				&placed.project,
				&placed.environment,
				&placement,
				&placed.live,
			)
			.await
		})
	})
	.await
}

/// Whether `live`'s planned processes are all configured to sleep at zero
/// replicas (never always-on with `min > 0` or `sleep == false`).
fn live_allows_hibernation(live: &Deployment) -> bool {
	!live.plan.0.processes.is_empty()
		&& live
			.plan
			.0
			.processes
			.iter()
			.all(|process| process.sleep && process.min == 0)
}

/// Whether `status` observes any process with running or desired replicas.
fn status_has_running_replicas(status: &crate::tables::StatusReport) -> bool {
	status
		.observed
		.0
		.processes
		.iter()
		.any(|process| process.ready_replicas > 0 || process.desired_replicas > 0)
}

/// Queues `SuspendEnvironment` (`Hibernate`) for sleeping environments that
/// have had zero running replicas and no deployment or activity since
/// `hibernation_after_days` ago. Never deletes `Placement`, `Database`,
/// `Domain`, `NotificationTenant`, secrets, or the live `Deployment`.
///
/// # Errors
///
/// When the database fails.
pub(crate) async fn hibernate_idle_environments(services: &Services) -> rpc::Result<u32> {
	let Some(days) = services.shipping().settings.hibernation_after_days else {
		return Ok(0);
	};

	if days == 0 {
		return Ok(0);
	}

	let db = services.db();
	let cutoff = leptoskit_db::now() - chrono::TimeDelta::days(i64::from(days));
	let batch = services.shipping().settings.sweep_batch();
	let candidates = Placement::query()
		.filter(|row| {
			row.removing.eq(false) & row.suspended_reason.is_null() & row.updated_at.lt(cutoff)
		})
		.order_by(|row| row.updated_at.asc())
		.limit(batch)
		.all(db)
		.await?;

	if candidates.is_empty() {
		return Ok(0);
	}

	let mut hibernated = 0_u32;

	for chunk in candidates.chunks(ENFORCE_CHUNK) {
		let env_ids: Vec<Id<Environment>> = chunk.iter().map(|row| row.environment_id).collect();
		let lives: HashMap<Id<Environment>, Deployment> = Deployment::query()
			.filter(|row| row.live_environment.in_list(env_ids.clone()))
			.all(db)
			.await?
			.into_iter()
			.filter_map(|row| row.live_environment.map(|id| (id, row)))
			.collect();
		let statuses: HashMap<Id<Environment>, crate::tables::StatusReport> =
			crate::tables::StatusReport::query()
				.filter(|row| row.environment_id.in_list(env_ids))
				.all(db)
				.await?
				.into_iter()
				.map(|row| (row.environment_id, row))
				.collect();

		for placement in chunk {
			let Some(live) = lives.get(&placement.environment_id) else {
				continue;
			};

			if live.updated_at >= cutoff || !live_allows_hibernation(live) {
				continue;
			}

			if statuses
				.get(&placement.environment_id)
				.is_some_and(status_has_running_replicas)
			{
				continue;
			}

			if try_hibernate_placement(services, placement.id, cutoff).await? {
				hibernated += 1;
			}
		}
	}

	Ok(hibernated)
}

async fn try_hibernate_placement(
	services: &Services,
	placement_id: Id<Placement>,
	cutoff: leptoskit_db::Timestamp,
) -> rpc::Result<bool> {
	jobs::serializable(services.db(), move |tx| {
		Box::pin(async move {
			let Some(mut placement) = Placement::query()
				.filter(|row| {
					row.id.eq(placement_id)
						& row.removing.eq(false)
						& row.suspended_reason.is_null()
						& row.updated_at.lt(cutoff)
				})
				.first(tx)
				.await?
			else {
				return Ok(false);
			};
			let env_id = placement.environment_id;
			let Some(live) = Deployment::query()
				.filter(|row| row.live_environment.eq(Some(env_id)))
				.first(tx)
				.await?
			else {
				return Ok(false);
			};
			if live.updated_at >= cutoff || !live_allows_hibernation(&live) {
				return Ok(false);
			}
			if let Some(status) = crate::tables::StatusReport::query()
				.filter(|row| row.environment_id.eq(env_id))
				.first(tx)
				.await? && status_has_running_replicas(&status)
			{
				return Ok(false);
			}
			let Some(environment) = Environment::query()
				.filter(|row| row.id.eq(env_id))
				.first(tx)
				.await?
			else {
				return Ok(false);
			};
			let project_id = environment.project_id;
			let Some(project) = Project::query()
				.filter(|row| row.id.eq(project_id))
				.first(tx)
				.await?
			else {
				return Ok(false);
			};
			let org_id = project.organization_id;
			let Some(organization) = Org::find(tx, org_id).await? else {
				return Ok(false);
			};
			queue_suspend_in_tx(
				tx,
				&organization,
				&project,
				&environment,
				&mut placement,
				SuspendReason::IdleHibernation,
				SuspendMode::Hibernate,
			)
			.await
		})
	})
	.await
}

#[cfg(test)]
mod tests {
	use std::collections::BTreeMap;

	use super::*;
	use crate::pricing::Currency;
	use crate::pricing::Meter;
	use crate::pricing::UnitPrice;
	use crate::slug::Slug;

	fn plan(id: &str, monthly: Option<u64>, included: u64, cap: Option<u64>) -> Plan {
		Plan {
			id: Slug::parse(id).expect("a slug"),
			name: id.to_owned(),
			monthly,
			included_usage: included,
			allowances: BTreeMap::from([(Meter::LinuxBuildMinutes, 10)]),
			limits: Limits::default(),
			spend_cap: cap,
		}
	}

	fn seconds(size: crate::size::Size, count: u64) -> Usage {
		let mut usage = Usage::default();
		usage.add(Meter::Compute(size), count);
		usage
	}

	fn catalogue(plans: Vec<Plan>) -> Catalogue {
		Catalogue::new(
			Currency::parse("usd").expect("a currency"),
			plans,
			// A made-up price: one minor unit a build minute.
			BTreeMap::from([(
				Meter::LinuxBuildMinutes,
				UnitPrice::new(1, 1).expect("a price"),
			)]),
		)
		.expect("a catalogue")
	}

	fn minutes(count: u64) -> Usage {
		let mut usage = Usage::default();
		usage.add(Meter::LinuxBuildMinutes, count);
		usage
	}

	#[test]
	fn months_are_named_as_the_console_names_them() {
		use chrono::TimeZone as _;
		let at = chrono::Utc
			.with_ymd_and_hms(2026, 12, 10, 9, 0, 0)
			.single()
			.expect("a time");
		assert_eq!(month_words(at), "December 2026");
		assert_eq!(next_month(at), "1 January");
	}

	#[test]
	fn the_keys_to_change_are_the_ones_that_differ() {
		use crate::projects::ProcessScale;
		use crate::size::Size;
		use crate::size::Sleep;
		let asked = ProcessScale {
			size: Size::M,
			min: 1,
			max: 3,
			sleep: Sleep::Never,
		};
		let fits = ProcessScale {
			size: Size::S,
			min: 0,
			max: 1,
			sleep: Sleep::WhenIdle,
		};
		assert_eq!(
			config_keys(&asked, &fits, true),
			[
				"`size = \"s\"`",
				"`min = 0`",
				"`max = 1`",
				"`sleep = \"when-idle\"`"
			]
		);
		// A service has no `sleep` of its own.
		assert_eq!(config_keys(&asked, &fits, false).len(), 3);
	}

	fn own(cap: i64) -> CapBasis {
		CapBasis {
			own: Some(cap),
			unbilled: false,
			metered: true,
		}
	}

	#[test]
	fn a_free_plan_is_capped_at_what_it_includes() {
		let free = plan("hobby", Some(0), 0, Some(500));
		let catalogue = catalogue(vec![free.clone()]);
		assert_eq!(effective_cap(&free, own(900)), (Some(0), false));
		assert!(!bill(&catalogue, &free, minutes(10), CapBasis::default()).cap_reached);
		let over = bill(&catalogue, &free, minutes(11), own(900));
		assert_eq!(
			(over.over, over.spend_cap, over.cap_reached),
			(1, Some(0), true)
		);
	}

	#[test]
	fn usage_without_a_price_stops_a_free_plan_and_is_named() {
		let free = plan("hobby", Some(0), 0, None);
		let pro = plan("pro", Some(2000), 0, Some(50));
		let catalogue = catalogue(vec![free.clone(), pro.clone()]);
		let used = seconds(crate::size::Size::S, 1);
		let on_free = bill(&catalogue, &free, used.clone(), CapBasis::default());
		assert_eq!(on_free.over, 0);
		assert_eq!(on_free.unpriced, ["compute_seconds_s"]);
		assert!(on_free.cap_reached);

		let on_pro = bill(&catalogue, &pro, used, CapBasis::default());
		assert_eq!(on_pro.unpriced, ["compute_seconds_s"]);
		assert!(!on_pro.cap_reached);
	}

	#[test]
	fn a_paid_plan_is_capped_beyond_what_it_includes() {
		let pro = plan("pro", Some(2000), 100, Some(50));
		let catalogue = catalogue(vec![pro.clone()]);
		// 10 free minutes, then 100 minor units included, then the cap.
		let within = bill(&catalogue, &pro, minutes(159), CapBasis::default());
		assert_eq!((within.usage, within.included, within.over), (149, 100, 49));
		assert!(!within.cap_reached);
		assert_eq!(within.total, 2049);
		let at = bill(&catalogue, &pro, minutes(160), CapBasis::default());
		assert!(at.cap_reached);

		// Its own cap replaces the plan's.
		let raised = bill(&catalogue, &pro, minutes(160), own(500));
		assert_eq!((raised.spend_cap, raised.own_spend_cap), (Some(500), true));
		assert!(!raised.cap_reached);
		// A plan with no cap of its own has none until one is set.
		let scale = plan("scale", None, 0, None);
		assert!(!bill(&catalogue, &scale, minutes(1_000_000), CapBasis::default()).cap_reached);
		assert!(bill(&catalogue, &scale, minutes(1_000_000), own(5)).cap_reached);
	}

	#[test]
	fn an_own_cap_over_the_plan_holds_only_while_metered_billing_is_on() {
		let pro = plan("pro", Some(2000), 100, Some(50));
		let raised = CapBasis {
			own: Some(5000),
			unbilled: false,
			metered: true,
		};
		assert_eq!(effective_cap(&pro, raised), (Some(5000), true));
		// Metered billing off, the plan's own ceiling is in force again,
		// whatever a stored cap says.
		assert_eq!(
			effective_cap(
				&pro,
				CapBasis {
					metered: false,
					..raised
				}
			),
			(Some(50), false)
		);
	}

	#[test]
	fn a_granted_plan_nothing_pays_for_stops_at_what_it_includes() {
		let pro = plan("pro", Some(2000), 100, Some(50));
		let staff = plan("staff", None, 0, None);
		let catalogue = catalogue(vec![pro.clone(), staff.clone()]);
		let unbilled = CapBasis {
			own: Some(500),
			unbilled: true,
			metered: false,
		};
		// What a priced plan includes is still free; past it, the cap is zero
		// whatever was set.
		assert_eq!(effective_cap(&pro, unbilled), (Some(0), false));
		assert!(!bill(&catalogue, &pro, minutes(110), unbilled).cap_reached);
		let over = bill(&catalogue, &pro, minutes(111), unbilled);
		assert_eq!((over.over, over.cap_reached), (1, true));

		// Usage with no price stops it too, as on a free plan.
		assert!(bill(&catalogue, &pro, seconds(crate::size::Size::S, 1), unbilled).cap_reached);
		// A plan priced by agreement has no price to stop at: it has the
		// catalogue's limits, and a cap only if one is set.
		let agreed = CapBasis {
			own: None,
			unbilled: true,
			metered: false,
		};
		assert_eq!(effective_cap(&staff, agreed), (None, false));
		assert!(!bill(&catalogue, &staff, minutes(1_000_000), agreed).cap_reached);
	}

	/// Solana overage is priced on the plan the subscription pays for, never
	/// on a granted one, and nothing is collectible for a month in which the
	/// organisation held a grant, even once the grant is gone.
	#[tokio::test]
	async fn pending_solana_overage_follows_the_subscribed_plan_outside_grant_months() {
		let dir = tempfile::tempdir().expect("tempdir");
		let db = leptoskit_db::testing::sqlite_migrated(crate::MIGRATIONS).await;
		let system = db.system("test");
		let hobby = plan("hobby", Some(0), 0, None);
		let pro = plan("pro", Some(2000), 20, Some(50));
		let staff = Plan {
			id: Slug::parse("staff").expect("slug"),
			name: "Staff".to_owned(),
			monthly: None,
			included_usage: 0,
			allowances: BTreeMap::new(),
			limits: Limits::default(),
			spend_cap: None,
		};
		let shipping = Shipping {
			store: super::super::storage::ObjectStore::new(
				&super::super::storage::StorageConfig::Local {
					directory: dir.path().to_path_buf(),
				},
				"http://127.0.0.1:0",
			)
			.expect("local store"),
			apps_domain: "apps.example.test".to_owned(),
			relay: None,
			images: super::super::images::Images::new(
				"http://127.0.0.1:0",
				Some("registry.example.test"),
				&leptoskit_auth::Keys::single("test", [0; 32]),
			),
			catalogue: Some(catalogue(vec![hobby, pro, staff])),
			trial: None,
			settings: super::super::ShippingSettings::default(),
			jobs: std::sync::Arc::new(tokio::sync::Notify::new()),
			_jobs_listener: None,
			redactions: std::sync::Arc::from([]),
			vault: super::super::vault::Vault::new(
				leptoskit_auth::Keys::parse(&format!("test:{}", "A".repeat(43)))
					.expect("vault key"),
			),
			resolver: std::sync::Arc::new(
				super::super::dns::DnsOverHttps::new("https://cloudflare-dns.com/dns-query")
					.expect("dns"),
			),
			payments: None,
			solana_payments: Some(super::super::solana_payments::SolanaPaymentsConfig {
				rpc: std::sync::Arc::new(super::super::solana_payments::FakeSolanaRpc::new()),
				rpc_url_public: "https://api.devnet.solana.com".to_owned(),
				cluster: "devnet".to_owned(),
				program_id: crate::solana::subscriptions_program_id(),
				merchant: crate::solana::SolanaAddress::from_bytes([1; 32]),
				mint: crate::solana::usdc_devnet_mint(),
				token_program: crate::solana::spl_token_program_id(),
				plans: BTreeMap::new(),
				allow_overages: true,
				collection_rate: None,
			}),
			rates: super::super::RateLimits::default(),
			throttle: std::sync::Arc::default(),
			distributed_throttle: false,
			client_ip_header: None,
		};

		let org = super::super::organizations::made(&db, "staff-solana", "staff").await;
		let account = NewBillingAccount {
			organization_id: org.id,
			spend_cap: None,
			customer: None,
			subscription: None,
			status: Some(crate::billing::SubscriptionStatus::Active.code().to_owned()),
			period_end: None,
			cancel_at_period_end: None,
			provider: Some("solana".to_owned()),
			solana: None,
			subscribed_plan: Some("pro".to_owned()),
			reconcile_held: false,
			pending_export_periods: None,
		}
		.insert(&system)
		.await
		.expect("billing account");
		let grant = crate::tables::NewPlanGrant {
			organization_id: org.id,
			plan: "staff".to_owned(),
			expires_at: None,
			trial: false,
			note: "staff".to_owned(),
			granted_by: None,
			invite_id: None,
		}
		.insert(&system)
		.await
		.expect("grant");
		let month = metering::period(leptoskit_db::now());
		crate::tables::NewUsageTotal {
			organization_id: org.id,
			project_id: Id::from_uuid(uuid::Uuid::nil()),
			period: month.clone(),
			meter: Meter::LinuxBuildMinutes.code().to_owned(),
			quantity: 50,
		}
		.insert(&system)
		.await
		.expect("usage");

		// On `staff` by grant this month: nothing collectible, and the cap is
		// the subscribed `pro`'s own.
		let (overage, cap) = pending_solana_overage(&system, &shipping, &org, &account, &month)
			.await
			.expect("pending overage");
		assert_eq!(overage, 0, "a month with a grant has no Solana overage");
		assert_eq!(cap, Some(50));

		// The grant gone and its month recorded as this one: still nothing.
		grant.destroy(&system).await.expect("end the grant");
		let mark = crate::tables::NewGrantMonth {
			organization_id: org.id,
			month: month.clone(),
		}
		.insert(&system)
		.await
		.expect("a grant month");
		let (overage, _) = pending_solana_overage(&system, &shipping, &org, &account, &month)
			.await
			.expect("pending overage");
		assert_eq!(overage, 0, "an ended grant's month stays free of overage");

		// A month after the last one with a grant: `pro`'s own overage. Forty
		// minutes past its allowance at one minor unit each, less the twenty
		// it includes.
		crate::tables::GrantMonth::update()
			.filter(|row| row.id.eq(mark.id))
			.set(|row| row.month, "2000-01".to_owned())
			.run(&system)
			.await
			.expect("an older grant month");
		let (overage, cap) = pending_solana_overage(&system, &shipping, &org, &account, &month)
			.await
			.expect("pending overage");
		assert_eq!((overage, cap), (20, Some(50)));
	}

	fn test_solana_shipping(
		dir: &std::path::Path,
		cat: Catalogue,
		allow_overages: bool,
	) -> Shipping {
		let solana = super::super::solana_payments::SolanaPaymentsConfig {
			rpc: std::sync::Arc::new(super::super::solana_payments::FakeSolanaRpc::new()),
			rpc_url_public: "https://api.devnet.solana.com".to_owned(),
			cluster: "devnet".to_owned(),
			program_id: crate::solana::subscriptions_program_id(),
			merchant: crate::solana::SolanaAddress::from_bytes([1; 32]),
			mint: crate::solana::usdc_devnet_mint(),
			token_program: crate::solana::spl_token_program_id(),
			plans: BTreeMap::new(),
			allow_overages,
			collection_rate: None,
		};
		Shipping {
			store: super::super::storage::ObjectStore::new(
				&super::super::storage::StorageConfig::Local {
					directory: dir.to_path_buf(),
				},
				"http://127.0.0.1:0",
			)
			.expect("local store"),
			apps_domain: "apps.example.test".to_owned(),
			relay: None,
			images: super::super::images::Images::new(
				"http://127.0.0.1:0",
				Some("registry.example.test"),
				&leptoskit_auth::Keys::single("test", [0; 32]),
			),
			catalogue: Some(cat),
			trial: None,
			settings: super::super::ShippingSettings::default(),
			jobs: std::sync::Arc::new(tokio::sync::Notify::new()),
			_jobs_listener: None,
			redactions: std::sync::Arc::from([]),
			vault: super::super::vault::Vault::new(
				leptoskit_auth::Keys::parse(&format!("test:{}", "A".repeat(43)))
					.expect("vault key"),
			),
			resolver: std::sync::Arc::new(
				super::super::dns::DnsOverHttps::new("https://cloudflare-dns.com/dns-query")
					.expect("dns"),
			),
			payments: None,
			solana_payments: Some(solana),
			rates: super::super::RateLimits::default(),
			throttle: std::sync::Arc::default(),
			distributed_throttle: false,
			client_ip_header: None,
		}
	}

	/// Issue #1158 item 4: `charge` reports recorded Stripe exports (including
	/// pre-grant overage under R2) and Solana collection receipts, keeps cap
	/// usage in `over`, does not add unbillable overage (`hobby`, R2 waived
	/// months, Solana with `allow_overages = false`) into `total`, and marks
	/// recomputed values with `estimated = true`.
	#[tokio::test]
	async fn charge_reports_recorded_overage_and_labels_estimates() {
		let dir = tempfile::tempdir().expect("tempdir");
		let db = leptoskit_db::testing::sqlite_migrated(crate::MIGRATIONS).await;
		let hobby = plan("hobby", Some(0), 0, Some(0));
		let pro = plan("pro", Some(2000), 20, Some(50));
		let cat = catalogue(vec![hobby.clone(), pro.clone()]);

		let shipping_no_overage = test_solana_shipping(dir.path(), cat.clone(), false);
		let shipping_overage = test_solana_shipping(dir.path(), cat.clone(), true);

		let summary = |b: &UsageBill| {
			(
				b.plan_price,
				b.over,
				b.recorded_overage,
				b.total,
				b.estimated,
			)
		};

		// 1. Hobby over its cap: `over` stays 20 (cap usage), `total` is 0.
		let free_org = super::super::organizations::made(&db, "free-org", "hobby").await;
		let mut usage = Usage::default();
		usage.add(Meter::LinuxBuildMinutes, 30);
		let mut b = bill(&cat, &hobby, usage, CapBasis::default());
		charge(
			&db,
			&shipping_no_overage,
			&cat,
			free_org.id,
			("2026-11", "2026-11"),
			&mut b,
		)
		.await
		.expect("charge");
		assert_eq!(summary(&b), (Some(0), 20, 0, 0, false));

		// 2. Solana with `allow_overages = false`: `over = 30`, `total = 2000`.
		let sol_org = super::super::organizations::made(&db, "sol-fixed", "pro").await;
		NewBillingAccount {
			organization_id: sol_org.id,
			spend_cap: None,
			customer: None,
			subscription: None,
			status: Some(crate::billing::SubscriptionStatus::Active.code().to_owned()),
			period_end: None,
			cancel_at_period_end: None,
			provider: Some("solana".to_owned()),
			solana: None,
			subscribed_plan: Some("pro".to_owned()),
			reconcile_held: false,
			pending_export_periods: None,
		}
		.insert(&db)
		.await
		.expect("sol account");
		let mut heavy_usage = Usage::default();
		heavy_usage.add(Meter::LinuxBuildMinutes, 60);
		let mut b = bill(&cat, &pro, heavy_usage.clone(), CapBasis::default());
		charge(
			&db,
			&shipping_no_overage,
			&cat,
			sol_org.id,
			("2026-11", "2026-11"),
			&mut b,
		)
		.await
		.expect("charge solana fixed");
		assert_eq!(summary(&b), (Some(2000), 30, 0, 2000, false));

		// 3. Pre-grant exported overage (Rule R2): 35 units exported before a
		// grant arrives (`35 - 20 included = 15` recorded_overage) stays shown
		// in `total` even after a grant waives new overage for the month.
		crate::tables::NewMeterExport {
			organization_id: sol_org.id,
			period: "2026-11".to_owned(),
			meter: Meter::LinuxBuildMinutes.code().to_owned(),
			exported_quantity: 35,
			pending: None,
		}
		.insert(&db)
		.await
		.expect("meter export");
		crate::tables::NewGrantMonth {
			organization_id: sol_org.id,
			month: "2026-11".to_owned(),
		}
		.insert(&db)
		.await
		.expect("grant month");
		let mut b = bill(&cat, &pro, heavy_usage.clone(), CapBasis::default());
		charge(
			&db,
			&shipping_overage,
			&cat,
			sol_org.id,
			("2026-11", "2026-11"),
			&mut b,
		)
		.await
		.expect("charge pre-grant R2");
		assert_eq!(summary(&b), (Some(2000), 30, 15, 2015, false));

		// 4. Past period priced from today's plan with no recorded receipt is
		// labeled `estimated = true` and does not bill unrecorded overage.
		let mut b = bill(&cat, &pro, heavy_usage, CapBasis::default());
		charge(
			&db,
			&shipping_overage,
			&cat,
			sol_org.id,
			("2026-10", "2026-11"),
			&mut b,
		)
		.await
		.expect("charge past period");
		assert_eq!(summary(&b), (Some(2000), 30, 0, 2000, true));
	}
}

//! Operator catalogue and per-tenant exceptions. Read through the operation's
//! own connection so a live session and every replica see committed edits.

use std::sync::Arc;

use leptoskit_db::Id;
use leptoskit_db::Json;
use leptoskit_rpc as rpc;
use uuid::Uuid;

use super::ControlError;
use super::Services;
use super::Shipping;
use super::audit;
use super::control;
use super::identity::client;
use super::operator::operator;
use super::organizations::Org;
use super::plans;
use super::services;
use crate::operator::CatalogueSettings;
use crate::operator::Ceiling;
use crate::operator::LimitOverrides;
use crate::operator::OrganizationLimitSummary;
use crate::pricing::Catalogue;
use crate::tables::BillingAccount;
use crate::tables::CloudInvite;
use crate::tables::NewPriceCatalogue;
use crate::tables::PlanGrant;
use crate::tables::PriceCatalogue;
use crate::tables::Tenant;

impl Services {
	/// Snapshot the active catalogue once for a pricing decision. Keep the
	/// deployment defaults available for reset and share the worker signals.
	pub(super) async fn with_pricing(&self, db: &impl leptoskit_db::Read) -> rpc::Result<Self> {
		let priced = PriceCatalogue::query().first(db).await?.map(|row| {
			Arc::new(Shipping {
				catalogue: Some(row.catalogue.0),
				..self.inner.shipping.clone()
			})
		});
		Ok(Self {
			inner: self.inner.clone(),
			priced,
		})
	}
}

pub(super) fn validate(shipping: &Shipping, catalogue: &Catalogue) -> Result<(), ControlError> {
	let Some(base) = &shipping.catalogue else {
		return Err(ControlError::Config(
			"a saved catalogue needs a deployment catalogue".into(),
		));
	};

	if catalogue.currency() != base.currency() {
		return Err(ControlError::Config(
			"the currency must match the deployment catalogue".into(),
		));
	}

	control::check_catalogue(Some(catalogue), false)?;
	control::check_trial(shipping.trial.as_ref(), Some(catalogue))?;
	control::check_payments(shipping.payments.as_ref(), Some(catalogue))?;
	control::check_solana_payments(shipping.solana_payments.as_ref(), Some(catalogue))
}

/// Refuses to start on a saved catalogue the deployment's settings no
/// longer fit, such as a trial or payment plan the operator since removed.
pub(super) async fn validate_saved(services: &Services) -> Result<(), ControlError> {
	let Some(row) = PriceCatalogue::query().first(services.db()).await? else {
		return Ok(());
	};

	validate(services.shipping(), &row.catalogue.0)
}

fn settings(
	base: Option<&Catalogue>,
	row: Option<&PriceCatalogue>,
) -> rpc::Result<CatalogueSettings> {
	let catalogue = row.map(|row| &row.catalogue.0).or(base);
	Ok(CatalogueSettings {
		revision: row.map(|row| row.id.uuid()),
		json: catalogue
			.map(serde_json::to_string_pretty)
			.transpose()
			.map_err(|_| rpc::Error::server("cannot serialize catalogue"))?,
	})
}

pub(crate) async fn catalogue(cx: &rpc::QueryCx) -> rpc::Result<CatalogueSettings> {
	operator(cx.db(), cx.context()).await?;
	let base = services(cx.context())?.shipping().catalogue.as_ref();
	settings(base, PriceCatalogue::query().first(cx.db()).await?.as_ref())
}

pub(crate) async fn replace(
	cx: &rpc::MutationCx,
	revision: Option<Uuid>,
	json: Option<String>,
) -> rpc::Result<CatalogueSettings> {
	let actor = operator(cx.tx(), cx.context()).await?;
	let shipping = services(cx.context())?.shipping();
	let base = shipping.catalogue.as_ref().ok_or_else(unpriced)?;
	let old = PriceCatalogue::query().first(cx.tx()).await?;

	if old.as_ref().map(|row| row.id.uuid()) != revision {
		return Err(rpc::Error::conflict(
			"stale_revision: reload the catalogue before saving",
		));
	}

	let invalid = |error: ControlError| rpc::Error::invalid(format!("invalid_catalogue: {error}"));
	let next = json
		.as_deref()
		.map(control::catalogue_from_json)
		.transpose()
		.map_err(invalid)?;
	let active = next.as_ref().unwrap_or(base);
	validate(shipping, active).map_err(invalid)?;

	if next.is_some()
		&& !active
			.plan(active.starting_plan())
			.is_some_and(crate::pricing::Plan::is_free)
	{
		return Err(rpc::Error::invalid(
			"invalid_catalogue: the starting plan must be free",
		));
	}
	// A removed plan must not strand a subscription or invalidate a live offer.
	for plan in old.as_ref().map_or(base, |row| &row.catalogue.0).plans() {
		let id = plan.id.as_str();

		if active.plan(id).is_none() && in_use(cx.tx(), id).await? {
			return Err(rpc::Error::conflict(format!(
				"plan_in_use: {id} still has a grant, subscription or outstanding invite"
			)));
		}
	}

	if let Some(old) = old {
		old.destroy(cx.tx()).await?;
	}

	let saved = match next {
		Some(catalogue) => Some(
			NewPriceCatalogue {
				slot: 1,
				catalogue: Json(catalogue),
			}
			.insert(cx.tx())
			.await
			.map_err(super::retry_conflict)?,
		),
		None => None,
	};

	let result = settings(Some(base), saved.as_ref())?;
	audit::record(
		cx.tx(),
		&audit::Actor::Person(actor),
		"pricing.catalogue",
		None,
		None,
		Some(format!("{revision:?} to {:?}", result.revision)),
		&client(cx.context()),
	)
	.await?;
	Ok(result)
}

async fn in_use(db: &impl leptoskit_db::Read, plan: &str) -> rpc::Result<bool> {
	let now = leptoskit_db::now();

	if PlanGrant::query()
		.filter(|row| row.plan.eq(plan))
		.exists(db)
		.await?
	{
		return Ok(true);
	}

	if BillingAccount::query()
		.filter(|row| row.subscribed_plan.eq(Some(plan.to_owned())))
		.all(db)
		.await?
		.iter()
		.any(plans::pays)
	{
		return Ok(true);
	}
	Ok(CloudInvite::query()
		.filter(|row| row.plan.eq(Some(plan.to_owned())) & row.revoked_at.is_null())
		.all(db)
		.await?
		.iter()
		.any(|invite| {
			invite.uses < invite.max_uses && invite.expires_at.is_none_or(|end| end > now)
		}))
}

fn unpriced() -> rpc::Error {
	rpc::Error::conflict("unpriced: configure a price catalogue first")
}

fn summary(shipping: &Shipping, org: &Org) -> rpc::Result<OrganizationLimitSummary> {
	let catalogue = shipping.catalogue.as_ref().ok_or_else(unpriced)?;
	let mut limits = catalogue.plan(&org.plan).ok_or_else(unpriced)?.limits;
	// The organisation count is a personal allowance on the starting plan.
	limits.organizations = catalogue
		.plan(catalogue.starting_plan())
		.and_then(|p| p.limits.organizations);
	Ok(OrganizationLimitSummary {
		id: org.id.uuid(),
		organization: org.slug.clone(),
		personal: org.personal_owner.is_some(),
		plan: org.plan.clone(),
		overrides: org.overrides,
		effective: org.overrides.apply(limits).into(),
	})
}

pub(crate) async fn lookup(cx: &rpc::QueryCx, slug: &str) -> rpc::Result<OrganizationLimitSummary> {
	operator(cx.db(), cx.context()).await?;
	let services = services(cx.context())?.with_pricing(cx.db()).await?;
	let mut org = plans::organization_named(cx.db(), slug).await?;
	plans::current(cx.db(), services.shipping().starting_plan(), [&mut org]).await?;
	summary(services.shipping(), &org)
}

pub(crate) async fn set_limits(
	cx: &rpc::MutationCx,
	id: Uuid,
	previous: LimitOverrides,
	overrides: LimitOverrides,
) -> rpc::Result<OrganizationLimitSummary> {
	let actor = operator(cx.tx(), cx.context()).await?;
	let mut org = Org::get(cx.tx(), Id::from_uuid(id)).await?;

	if org.overrides != previous {
		return Err(rpc::Error::conflict(
			"stale_revision: reload the organisation before saving",
		));
	}

	if org.personal_owner.is_none() && overrides.organizations != Ceiling::Inherit {
		return Err(rpc::Error::invalid(
			"invalid_limits: only a personal organisation sets its owner's organisation limit",
		));
	}

	if overrides.max_replicas == Ceiling::Set(0) {
		return Err(rpc::Error::invalid(
			"invalid_limits: max_replicas must be positive",
		));
	}

	let services = services(cx.context())?.with_pricing(cx.tx()).await?;
	let moved = plans::settle(cx.tx(), services.shipping().starting_plan(), &mut org)
		.await?
		.is_some();
	org.overrides = overrides;
	let result = summary(services.shipping(), &org)?;
	let value = (overrides != LimitOverrides::default()).then_some(Json(overrides));
	Tenant::update()
		.filter(|row| row.id.eq(org.id))
		.set(|row| row.limit_overrides, value)
		.run(cx.tx())
		.await?;
	audit::record(
		cx.tx(),
		&audit::Actor::Person(actor),
		"pricing.limits",
		Some(org.id),
		None,
		Some(format!("{overrides:?}")),
		&client(cx.context()),
	)
	.await?;
	let wake = if moved {
		plans::moved(cx.tx(), &services, &org).await?
	} else if previous.max_replicas != overrides.max_replicas
		|| previous.max_size != overrides.max_size
		|| previous.require_sleep != overrides.require_sleep
	{
		plans::reconcile_limits(cx.tx(), &services, &org).await?
	} else {
		false
	};

	if wake {
		cx.after_commit(async move { super::jobs::wake(&services) });
	}

	Ok(result)
}

//! The bodies of [`crate::billing`]'s `subscription`, `checkout` and
//! `portal`, and what the payment provider's events do.
//!
//! An organisation's plan is changed in one place: [`apply`], from what
//! the provider says a subscription is now. `checkout` and `portal` only
//! hand out a page at the provider; leaving that page changes nothing
//! here. Each call to the provider is made outside any transaction, after
//! a query or a mutation has checked who is asking.
//!
//! Events can arrive late, twice, out of order, or not at all. So what is
//! written is checked against the provider once more after it is written
//! ([`follow`]), and the sweeper asks again about every subscription whose
//! paid time ran out without a word ([`sweep`]).

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::collections::HashMap;
use std::collections::HashSet;
use std::future::Future;

use leptoskit_auth::Organization;
use leptoskit_axum::axum::body::Body;
use leptoskit_axum::axum::extract::State;
use leptoskit_axum::axum::http::HeaderMap;
use leptoskit_axum::axum::http::StatusCode;
use leptoskit_db::Id;
use leptoskit_rpc as rpc;
use serde::Deserialize;
use serde::Serialize;
use uuid::Uuid;

use super::Services;
use super::audit;
use super::audit::Actor;
use super::authorize;
use super::identity::client;
use super::jobs;
use super::metering;
use super::organizations::Org;
use super::payments;
use super::payments::Checkout;
use super::payments::Event;
use super::payments::EventError;
use super::payments::MeterEvent;
use super::payments::NewCustomer;
use super::payments::PaymentError;
use super::payments::PaymentsConfig;
use super::payments::Subscription;
use super::personal::STARTING_PLAN;
use super::plans;
use super::services;
use super::solana_payments;
use super::solana_payments::SolanaBillingError;
use super::solana_payments::SolanaPaymentsConfig;
use super::solana_payments::SolanaRpcError;
use super::solana_payments::SyncedSolanaSubscription;
use super::solana_payments::VerifiedSolanaSubscription;
use crate::access::Permission;
use crate::billing::BillingLink;
use crate::billing::BillingProvider;
use crate::billing::SolanaPlanInfo;
use crate::billing::SolanaSubscriptionInfo;
use crate::billing::SubscriptionStatus;
use crate::billing::SubscriptionSummary;
use crate::pricing::Meter;
use crate::solana::PreparedSolanaAction;
use crate::solana::PreparedSolanaSubscription;
use crate::solana::SUBSCRIPTIONS_PROGRAM_ID;
use crate::solana::SolanaAddress;
use crate::solana::find_subscription_delegation;
use crate::tables::BillingAccount;
use crate::tables::MeterExport;
use crate::tables::NewBillingAccount;
use crate::tables::NewMeterExport;
use crate::tables::NewPaymentEvent;
use crate::tables::NewPendingExportPeriod;
use crate::tables::NewPendingMeterExport;
use crate::tables::NewSubscriptionReconcileHold;
use crate::tables::PaymentEvent;
use crate::tables::PendingExportPeriod;
use crate::tables::PendingMeterExport;
use crate::tables::SubscriptionReconcileHold;

/// Where the payment provider sends its events.
pub const STRIPE_WEBHOOK_PATH: &str = "/webhooks/stripe";

/// How many times in a row a subscription is asked about and written
/// before the next event or sweep is left to catch up.
const FOLLOW_ROUNDS: usize = 3;

/// How long after a subscription's paid time ends the sweeper waits for
/// the provider's own word before asking.
const ASK_AFTER: chrono::TimeDelta = chrono::TimeDelta::hours(1);

/// The most Stripe subscriptions one sweep asks the provider about.
const ASK_BATCH: u64 = 20;

/// The most Solana subscriptions one sweep syncs in a single batched
/// `getMultipleAccounts` round-trip (up to 4 unique PDAs per subscription
/// stays within the 100-account RPC chunk limit).
const SOLANA_SYNC_BATCH: u64 = 25;

fn unavailable() -> rpc::Error {
	rpc::Error::conflict("payments_unavailable: this cloud doesn't take payment")
}

fn unreachable_provider(_: PaymentError) -> rpc::Error {
	rpc::Error::conflict(
		"payments_unavailable: the payment provider couldn't be reached just now; try again",
	)
}

async fn account(
	db: &impl leptoskit_db::Read,
	organization: Id<Organization>,
) -> leptoskit_db::Result<Option<BillingAccount>> {
	BillingAccount::query()
		.filter(|row| row.organization_id.eq(organization))
		.first(db)
		.await
}

fn status(account: &BillingAccount) -> Option<SubscriptionStatus> {
	account.status.as_deref().map(SubscriptionStatus::parse)
}

fn provider_of(account: &BillingAccount) -> Option<BillingProvider> {
	account
		.provider
		.as_deref()
		.and_then(BillingProvider::parse)
		.or_else(|| {
			account
				.subscription
				.is_some()
				.then_some(BillingProvider::Stripe)
		})
}

/// The plans `config` has a price for and the catalogue sells for money.
fn sold(services: &Services, config: &PaymentsConfig) -> Vec<String> {
	let Some(catalogue) = &services.shipping().catalogue else {
		return Vec::new();
	};
	catalogue
		.plans()
		.iter()
		.filter(|plan| !plan.is_free() && config.prices.contains_key(plan.id.as_str()))
		.map(|plan| plan.id.as_str().to_owned())
		.collect()
}

/// The paid plans configured for on-chain Solana Subscriptions.
fn solana_sold(services: &Services, config: &SolanaPaymentsConfig) -> Vec<SolanaPlanInfo> {
	let Some(catalogue) = &services.shipping().catalogue else {
		return Vec::new();
	};
	catalogue
		.plans()
		.iter()
		.filter(|plan| !plan.is_free())
		.filter_map(|plan| {
			let spec = config.plan_spec(plan.id.as_str())?;
			Some(SolanaPlanInfo {
				plan: plan.id.as_str().to_owned(),
				plan_pda: spec.plan_pda.to_string(),
				plan_id: spec.plan_id,
				mint: config.mint.to_string(),
				amount: spec.amount,
				period_hours: spec.period_hours,
			})
		})
		.collect()
}

fn solana_info(services: &Services, account: &BillingAccount) -> Option<SolanaSubscriptionInfo> {
	if provider_of(account) != Some(BillingProvider::Solana) {
		return None;
	}
	let subscriber = account.solana_subscriber.clone()?;
	let plan_pda = account.solana_plan_pda.clone()?;
	let delegation_pda = account.solana_delegation_pda.clone()?;
	let authority_pda = account.solana_authority_pda.clone()?;
	let mint = account.solana_mint.clone()?;
	let (cluster, program_id) = match &services.shipping().solana_payments {
		Some(config) => (config.cluster.clone(), config.program_id.to_string()),
		None => (String::new(), SUBSCRIPTIONS_PROGRAM_ID.to_owned()),
	};
	Some(SolanaSubscriptionInfo {
		cluster,
		program_id,
		subscriber,
		plan_pda,
		delegation_pda,
		authority_pda,
		mint,
		tx_signature: account.solana_tx_signature.clone(),
	})
}

fn build_subscription_summary(
	services: &Services,
	plan: String,
	account: Option<&BillingAccount>,
	grant: Option<crate::billing::GrantedPlan>,
) -> SubscriptionSummary {
	let stripe = services.shipping().payments.as_ref();
	let solana_cfg = services.shipping().solana_payments.as_ref();
	SubscriptionSummary {
		plan,
		payments: stripe.is_some(),
		sold: stripe.map_or_else(Vec::new, |config| sold(services, config)),
		status: account.and_then(status),
		period_end: account.and_then(|account| account.period_end),
		cancel_at_period_end: account
			.and_then(|account| account.cancel_at_period_end)
			.unwrap_or(false),
		provider: account.and_then(provider_of),
		solana_payments: solana_cfg.is_some(),
		solana_sold: solana_cfg.map_or_else(Vec::new, |config| solana_sold(services, config)),
		solana: account.and_then(|account| solana_info(services, account)),
		grant,
	}
}

pub(crate) async fn subscription(
	cx: &rpc::QueryCx,
	organization: &str,
) -> rpc::Result<SubscriptionSummary> {
	let access =
		authorize::organization(cx.db(), cx.context(), organization, Permission::ViewBilling)
			.await?;
	let services = services(cx.context())?;
	let mut organization = access.organization;
	// A grant past its date that the sweeper hasn't ended yet is no plan.
	plans::current(cx.db(), [&mut organization]).await?;
	let account = account(cx.db(), organization.id).await?;
	let grant = plans::granted(cx.db(), services, organization.id, account.as_ref()).await?;
	Ok(build_subscription_summary(
		services,
		organization.plan,
		account.as_ref(),
		grant,
	))
}

/// What `checkout` needs to know before it asks the provider, checked and
/// kept as the caller: who may not manage the bill never causes a call.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct StartCheckout {
	organization: String,
	plan: String,
	/// The customer the provider just made, when the organisation had none.
	made: Option<String>,
}

/// What [`StartCheckout`] answers.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Started {
	organization: Uuid,
	slug: String,
	/// The organisation's customer, or `None` when one must be made first.
	customer: Option<String>,
	price: String,
}

impl rpc::Operation for StartCheckout {
	type Context = rpc::MutationCx;
	type Output = Started;

	const KIND: rpc::Kind = rpc::Kind::Mutation;
	const NAME: &'static str = "checkout";

	fn run(self, cx: &rpc::MutationCx) -> impl Future<Output = rpc::Result<Started>> + Send {
		start_checkout(cx, self)
	}
}

async fn start_checkout(cx: &rpc::MutationCx, args: StartCheckout) -> rpc::Result<Started> {
	let access = authorize::organization(
		cx.tx(),
		cx.context(),
		&args.organization,
		Permission::ManageBilling,
	)
	.await?;
	let services = services(cx.context())?;
	let Some(config) = &services.shipping().payments else {
		return Err(unavailable());
	};
	let plan = services
		.shipping()
		.catalogue
		.as_ref()
		.and_then(|catalogue| catalogue.plan(&args.plan))
		.ok_or_else(|| {
			rpc::Error::not_found(format!(
				"plan_not_found: this cloud has no `{}` plan",
				super::shown(&args.plan)
			))
		})?;
	let price = config
		.prices
		.get(plan.id.as_str())
		.filter(|_| !plan.is_free())
		.ok_or_else(|| {
			rpc::Error::conflict(format!(
				"plan_not_sold: the `{}` plan can't be subscribed to here",
				plan.id
			))
		})?
		.clone();
	let organization_id = access.organization.id;
	let existing = account(cx.tx(), organization_id).await?;

	if let Some(active) = existing
		.as_ref()
		.filter(|account| status(account).is_some_and(SubscriptionStatus::keeps_plan))
	{
		if provider_of(active) == Some(BillingProvider::Solana) {
			return Err(rpc::Error::conflict(format!(
				"already_subscribed: `{}` already has an active Solana subscription; cancel it \
				 before starting a Stripe subscription",
				access.organization.slug
			)));
		}
		return Err(rpc::Error::conflict(format!(
			"already_subscribed: `{}` has a subscription; change or cancel it with `portal`",
			access.organization.slug
		)));
	}

	// Counted before anything is asked of the provider or written down: a
	// caller past the rate causes no call out and no audit row. The second
	// pass of one checkout, which brings the customer just made, is the
	// same page.
	if args.made.is_none() {
		pace(cx.tx(), services, organization_id).await?;
	}

	let made = args.made.filter(|customer| payments::is_id(customer));
	// The first customer kept is the organisation's: a second checkout
	// racing the first uses it, and never a second customer.
	let customer = match existing {
		Some(account) if account.customer.is_some() => account.customer,
		Some(mut account) => {
			if made.is_some() {
				account.customer.clone_from(&made);
				account.save(cx.tx()).await?;
			}

			made
		}
		None => {
			if made.is_some() {
				match (NewBillingAccount {
					organization_id,
					spend_cap: None,
					customer: made.clone(),
					subscription: None,
					status: None,
					period_end: None,
					cancel_at_period_end: None,
					provider: None,
					solana_subscriber: None,
					solana_plan_pda: None,
					solana_delegation_pda: None,
					solana_authority_pda: None,
					solana_mint: None,
					solana_tx_signature: None,
					subscribed_plan: None,
				})
				.insert(cx.tx())
				.await
				{
					Ok(_) => made,
					Err(leptoskit_db::DbError::Conflict { .. }) => {
						let mut raced = account(cx.tx(), organization_id)
							.await?
							.ok_or_else(|| rpc::Error::conflict("billing account raced"))?;
						if raced.customer.is_none() {
							raced.customer.clone_from(&made);
							raced.save(cx.tx()).await?;
						}
						raced.customer
					}
					Err(error) => return Err(error.into()),
				}
			} else {
				made
			}
		}
	};

	if customer.is_some() {
		audit::record(
			cx.tx(),
			&Actor::from(&access.caller),
			"billing.checkout",
			Some(organization_id),
			None,
			Some(plan.id.as_str().to_owned()),
			&client(cx.context()),
		)
		.await?;
	}

	Ok(Started {
		organization: organization_id.uuid(),
		slug: access.organization.slug.clone(),
		customer,
		price,
	})
}

/// Counts one page asked of the provider for `organization`: each is a
/// call out, made with the control plane's own key.
async fn pace(
	conn: &impl leptoskit_db::Connection,
	services: &Services,
	organization: Id<Organization>,
) -> rpc::Result<()> {
	let shipping = services.shipping();
	shipping
		.throttle
		.check(
			conn,
			shipping.distributed_throttle,
			&format!("pay:{organization}"),
			shipping.rates.payment_pages,
		)
		.await
}

fn return_url(services: &Services, slug: &str, outcome: Option<&str>) -> String {
	let page = format!("{}/{slug}/settings/billing", services.origin());

	match outcome {
		Some(outcome) => format!("{page}?checkout={outcome}"),
		None => page,
	}
}

/// `checkout`'s body: who may, then the customer, then the page.
pub(crate) async fn checkout(
	cx: &rpc::ActionCx,
	organization: String,
	plan: String,
) -> rpc::Result<BillingLink> {
	let services = services(cx.context())?;
	let mut started = Box::pin(cx.mutate(StartCheckout {
		organization: organization.clone(),
		plan: plan.clone(),
		made: None,
	}))
	.await?;
	let Some(config) = &services.shipping().payments else {
		return Err(unavailable());
	};

	if started.customer.is_none() {
		let made = config
			.provider
			.customer(NewCustomer {
				organization: started.organization,
			})
			.await
			.map_err(unreachable_provider)?;
		started = Box::pin(cx.mutate(StartCheckout {
			organization,
			plan,
			made: Some(made),
		}))
		.await?;
	}

	let Some(customer) = &started.customer else {
		return Err(unreachable_provider(PaymentError::Unavailable));
	};
	let url = config
		.provider
		.checkout(Checkout {
			customer,
			price: &started.price,
			organization: started.organization,
			success_url: &return_url(services, &started.slug, Some("done")),
			cancel_url: &return_url(services, &started.slug, Some("cancelled")),
			automatic_tax: config.automatic_tax,
		})
		.await
		.map_err(unreachable_provider)?;
	Ok(BillingLink { url })
}

/// What `portal` needs to know before it asks the provider.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct OpenPortal {
	organization: String,
}

impl rpc::Operation for OpenPortal {
	type Context = rpc::MutationCx;
	type Output = (String, String);

	const KIND: rpc::Kind = rpc::Kind::Mutation;
	const NAME: &'static str = "portal";

	fn run(
		self,
		cx: &rpc::MutationCx,
	) -> impl Future<Output = rpc::Result<(String, String)>> + Send {
		open_portal(cx, self)
	}
}

/// The organisation's slug and customer, as the caller.
async fn open_portal(cx: &rpc::MutationCx, args: OpenPortal) -> rpc::Result<(String, String)> {
	let access = authorize::organization(
		cx.tx(),
		cx.context(),
		&args.organization,
		Permission::ManageBilling,
	)
	.await?;

	if services(cx.context())?.shipping().payments.is_none() {
		return Err(unavailable());
	}

	let organization_id = access.organization.id;
	let customer = account(cx.tx(), organization_id)
		.await?
		.and_then(|account| account.customer)
		.ok_or_else(|| {
			rpc::Error::conflict(format!(
				"no_customer: `{}` has never started a subscription; start one with `checkout`",
				access.organization.slug
			))
		})?;
	pace(cx.tx(), services(cx.context())?, organization_id).await?;
	audit::record(
		cx.tx(),
		&Actor::from(&access.caller),
		"billing.portal",
		Some(organization_id),
		None,
		None,
		&client(cx.context()),
	)
	.await?;
	Ok((access.organization.slug.clone(), customer))
}

/// `portal`'s body: who may, then the page.
pub(crate) async fn portal(cx: &rpc::ActionCx, organization: String) -> rpc::Result<BillingLink> {
	let services = services(cx.context())?;
	let (slug, customer) = cx.mutate(OpenPortal { organization }).await?;
	let Some(config) = &services.shipping().payments else {
		return Err(unavailable());
	};
	let url = config
		.provider
		.portal(&customer, &return_url(services, &slug, None))
		.await
		.map_err(unreachable_provider)?;
	Ok(BillingLink { url })
}

/// What an event is a reason to do.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Reason {
	/// Ask what the subscription is now, and follow it.
	Subscription(String),
	/// Note, for the organisation's audit log, that money came back out.
	Risk {
		action: &'static str,
		/// The charge to ask the provider whose it is.
		charge: Option<String>,
	},
	/// Nothing.
	Nothing,
}

/// Why `event` matters, from its kind and the IDs in its object. Nothing
/// else in the object is believed.
fn reason(event: &Event) -> Reason {
	let object = &event.object;
	let subscription = |id: Option<String>| id.map_or(Reason::Nothing, Reason::Subscription);

	match event.kind.as_str() {
		"customer.subscription.created"
		| "customer.subscription.updated"
		| "customer.subscription.deleted"
		| "customer.subscription.paused"
		| "customer.subscription.resumed" => subscription(payments::reference(&object["id"])),
		"checkout.session.completed" | "checkout.session.async_payment_succeeded" => {
			subscription(payments::reference(&object["subscription"]))
		}
		"invoice.paid" | "invoice.payment_failed" => subscription(
			payments::reference(&object["parent"]["subscription_details"]["subscription"])
				.or_else(|| payments::reference(&object["subscription"])),
		),
		"charge.refunded" => Reason::Risk {
			action: "billing.refund",
			charge: payments::reference(&object["id"]),
		},
		"charge.dispute.created" => Reason::Risk {
			action: "billing.dispute",
			charge: payments::reference(&object["charge"]),
		},
		"radar.early_fraud_warning.created" => Reason::Risk {
			action: "billing.fraud_warning",
			charge: payments::reference(&object["charge"]),
		},
		_ => Reason::Nothing,
	}
}

/// What to write once the provider has been asked.
#[derive(Debug, Clone)]
enum Write {
	Follow(Subscription),
	Note {
		action: &'static str,
		customer: String,
	},
	Nothing,
}

/// The plan an organisation is on while `subscription` is what the
/// provider has: `None` leaves the plan as it is.
fn plan_for(
	services: &Services,
	config: &PaymentsConfig,
	subscription: &Subscription,
) -> Option<String> {
	if subscription.status.is_over() {
		return Some(STARTING_PLAN.to_owned());
	}

	if !subscription.status.keeps_plan() {
		return None;
	}

	let plan = config.plan_of(subscription.price.as_deref()?)?;
	// A price for a plan the catalogue doesn't sell for money changes
	// nothing: the organisation would be unpriced, and so uncapped.
	services
		.shipping()
		.catalogue
		.as_ref()
		.and_then(|catalogue| catalogue.plan(plan))
		.filter(|plan| !plan.is_free())
		.map(|plan| plan.id.as_str().to_owned())
}

/// Who bills `account`, and whether usage beyond what a plan includes is
/// invoiced there ([`super::billing::metered_billing`]). A cap set where
/// usage is metered can be above what a plan allows where it isn't, so a
/// change in either is a reason to bring the cap down
/// ([`clamp_cap_to_plan`]) even when the plan stays the same.
fn billed_by(services: &Services, account: &BillingAccount) -> (Option<BillingProvider>, bool) {
	(
		provider_of(account),
		super::billing::metered_billing(services.shipping(), Some(account)),
	)
}

/// Brings `account`'s own spend cap down to the cap of `plan`, the one its
/// organisation is on, whenever metered billing isn't enabled for this
/// provider or the plan is free. One that fits, or none at all, is left as
/// it is. Called when the plan moves, and when the provider or whether it
/// meters usage changes ([`billed_by`]).
pub(crate) async fn clamp_cap_to_plan(
	tx: &leptoskit_db::Tx,
	services: &Services,
	allow_metered_overage: bool,
	account: &mut BillingAccount,
	plan: &str,
) -> leptoskit_db::Result<()> {
	let target = services
		.shipping()
		.catalogue
		.as_ref()
		.and_then(|catalogue| catalogue.plan(plan));

	if allow_metered_overage && target.is_some_and(|plan| !plan.is_free()) {
		return Ok(());
	}

	let most = target
		.and_then(|plan| plan.spend_cap)
		.and_then(|most| i64::try_from(most).ok());

	if let (Some(cap), Some(most)) = (account.spend_cap, most)
		&& cap > most
	{
		account.spend_cap = Some(most);
		account.save(tx).await?;
	}

	Ok(())
}

async fn clear_reconcile_hold(
	tx: &leptoskit_db::Tx,
	subscription: &str,
) -> leptoskit_db::Result<()> {
	SubscriptionReconcileHold::query()
		.filter(|row| row.subscription.eq(subscription))
		.delete(tx)
		.await?;
	Ok(())
}

/// Makes the organisation whose customer `subscription` belongs to follow
/// it, and answers `(organization, woke_cluster_workers)`.
///
/// Another subscription than the one followed takes its place only when it
/// pays for a plan sold here and the one followed no longer keeps one: an
/// old one ending says nothing about the one that replaced it, and a
/// second one beside a running one changes nothing. The subscription only
/// says which plan it pays for; the plan the organisation is on is
/// [`plans::decide`]'s, so a grant that hasn't ended outlasts every event.
async fn apply(
	tx: &leptoskit_db::Tx,
	services: &Services,
	config: &PaymentsConfig,
	subscription: &Subscription,
) -> rpc::Result<(Option<Id<Organization>>, bool)> {
	clear_reconcile_hold(tx, &subscription.id).await?;
	let customer = subscription.customer.as_str();
	let Some(mut account) = BillingAccount::query()
		.filter(|row| row.customer.eq(customer))
		.first(tx)
		.await?
	else {
		return Ok((None, false));
	};
	let organization_id = account.organization_id;
	let follows_another = account
		.subscription
		.as_deref()
		.is_some_and(|current| current != subscription.id);
	let plan = plan_for(services, config, subscription);
	let unknown_price = subscription.status.keeps_plan() && plan.is_none();

	if unknown_price {
		audit::record_provider(
			tx,
			"billing.unknown_price",
			organization_id,
			subscription.price.clone(),
		)
		.await?;
	}

	if follows_another {
		let pays = subscription.status.keeps_plan() && plan.is_some();
		let kept = status(&account).is_some_and(SubscriptionStatus::keeps_plan);

		if pays && kept {
			audit::record_provider(
				tx,
				"billing.second_subscription",
				organization_id,
				Some(subscription.id.clone()),
			)
			.await?;
		}

		if !pays || kept {
			return Ok((Some(organization_id), false));
		}
	}

	let billed_before = billed_by(services, &account);
	account.provider = Some(BillingProvider::Stripe.code().to_owned());
	account.subscription = Some(subscription.id.clone());
	account.status = Some(subscription.status.code().to_owned());
	account.period_end = subscription.period_end;
	account.cancel_at_period_end = Some(subscription.cancel_at_period_end);
	account.solana_subscriber = None;
	account.solana_plan_pda = None;
	account.solana_delegation_pda = None;
	account.solana_authority_pda = None;
	account.solana_mint = None;
	account.solana_tx_signature = None;

	// A status that neither keeps a plan nor is over, such as a first
	// payment still being made, and a price nobody knows, change nothing.
	if subscription.status.is_over() {
		account.subscribed_plan = None;
	} else if let Some(plan) = plan {
		account.subscribed_plan = Some(plan);
	}

	account.save(tx).await?;
	let mut organization = Org::one(tx, organization_id).await?;
	let mut woke = false;
	let moved = plans::settle(tx, &mut organization).await?;

	if moved.is_some() || billed_by(services, &account) != billed_before {
		clamp_cap_to_plan(
			tx,
			services,
			config.has_metered_billing(),
			&mut account,
			&organization.plan,
		)
		.await?;
	}

	if let Some(from) = moved {
		let target = format!("{from} to {}", organization.plan);
		audit::record_provider(tx, "billing.plan_changed", organization_id, Some(target)).await?;
		let suspended =
			super::billing::suspend_for_plan_downgrade(tx, services, &organization).await?;
		woke = suspended > 0;
	}

	Ok((Some(organization_id), woke))
}

/// Writes what `subscription` is, by itself: no event is dealt with.
async fn write(services: &Services, subscription: &Subscription) -> rpc::Result<()> {
	let owned = (services.clone(), subscription.clone());
	let woke = jobs::serializable(services.db(), move |tx| {
		let (services, subscription) = owned.clone();
		Box::pin(async move {
			if let Some(config) = &services.shipping().payments {
				let (_, woke) = apply(tx, &services, config, &subscription).await?;
				return Ok(woke);
			}

			Ok(false)
		})
	})
	.await?;
	if woke {
		jobs::wake(services);
	}
	Ok(())
}

/// Asks the provider what the subscription `id` is and writes it, until
/// what is written is what the provider still says: `written` is what was
/// written last, if anything was. Two answers about one subscription can
/// be written in either order, so the older could land last; asking once
/// more after writing puts that right. Answers whether anything was
/// written.
async fn follow(
	services: &Services,
	config: &PaymentsConfig,
	id: &str,
	mut written: Option<Subscription>,
) -> bool {
	let mut wrote = false;

	for _ in 0..FOLLOW_ROUNDS {
		let Ok(now) = config.provider.subscription(id).await else {
			break;
		};

		if written.as_ref() == Some(&now) || write(services, &now).await.is_err() {
			break;
		}

		wrote = true;
		written = Some(now);
	}

	wrote
}

/// Polls overdue Stripe subscriptions and batch-syncs active Solana
/// subscriptions on chain. Answers how many subscriptions were checked.
///
/// # Errors
///
/// When the database fails.
pub(crate) async fn sweep(services: &Services) -> rpc::Result<u32> {
	let mut asked = 0;

	if let Some(config) = &services.shipping().payments {
		asked += sweep_stripe(services, config).await?;
	}
	if let Some(config) = &services.shipping().solana_payments {
		asked += sweep_solana(services, config).await?;
	}

	Ok(asked)
}

async fn sweep_stripe(services: &Services, config: &PaymentsConfig) -> rpc::Result<u32> {
	let due = leptoskit_db::now() - ASK_AFTER;
	let unheard = BillingAccount::query()
		.filter(|row| {
			(row.provider.is_null() | row.provider.eq(BillingProvider::Stripe.code()))
				& row.subscription.is_not_null()
				& row.period_end.lt(due)
				& (row.status.eq(SubscriptionStatus::Trialing.code())
					| row.status.eq(SubscriptionStatus::Active.code())
					| row.status.eq(SubscriptionStatus::PastDue.code()))
		})
		.order_by(|row| row.updated_at.asc())
		.limit(ASK_BATCH)
		.all(services.db())
		.await?;
	let mut asked = 0;
	let mut asked_about = Vec::with_capacity(unheard.len());

	for mut account in unheard {
		if let Some(id) = account.subscription.clone() {
			let wrote = follow(services, config, &id, None).await;
			if !wrote {
				// Move checked accounts to the back of the `updated_at ASC`
				// queue so a permanently stalled subscription cannot starve
				// newer overdue accounts past `ASK_BATCH`.
				let _ = account.save(services.db()).await;
			}
			asked_about.push(account.id);
			asked += 1;
		}
	}

	for account in misplaced(services, ASK_BATCH).await? {
		if asked_about.contains(&account.id) {
			continue;
		}
		if let Some(id) = account.subscription.as_deref() {
			follow(services, config, id, None).await;
			asked += 1;
		}
	}

	asked += retry_reconcile_holds(services, config).await?;

	Ok(asked)
}

/// How many running Stripe subscriptions [`reconcile_at_start`] asks the
/// provider about at once.
const RECONCILE_AT_ONCE: usize = 8;

/// Asks the provider, once per process, about every Stripe subscription
/// that runs, and writes what it says ([`follow`]), settling each
/// organisation. An earlier release, during a rollout, could leave
/// `subscribed_plan` stale while the organisation's plan was settled to
/// match it, so nothing else would notice; the first metered export of the
/// process waits for this ([`export_metered_usage`]), and the control plane
/// starts it as it starts. Accounts are read a page at a time and asked
/// about [`RECONCILE_AT_ONCE`] at a time, each at most [`FOLLOW_ROUNDS`]
/// times. If the provider fails for a subscription, a database-backed hold
/// (`subscription_reconcile_holds`) keeps it out of metered export across
/// sweeps and leader handoffs until a provider refresh succeeds in [`apply`].
pub(crate) async fn reconcile_at_start(services: &Services) {
	services
		.reconciled_at_start()
		.get_or_init(|| async {
			if let Err(error) = reconcile_running(services).await {
				eprintln!(
					"leptoskit-cloud: couldn't ask the payment provider about every running \
						 subscription at start: {error}"
				);
			}
		})
		.await;
}

async fn hold_reconcile(
	db: &leptoskit_db::Db,
	organization_id: Id<Organization>,
	subscription: &str,
) -> rpc::Result<()> {
	let subscription = subscription.to_owned();
	jobs::serializable(db, move |tx| {
		let subscription = subscription.clone();
		Box::pin(async move {
			let exists = SubscriptionReconcileHold::query()
				.filter(|row| row.subscription.eq(subscription.as_str()))
				.first(tx)
				.await?
				.is_some();
			if !exists {
				NewSubscriptionReconcileHold {
					subscription,
					organization_id,
				}
				.insert(tx)
				.await?;
			}
			Ok(())
		})
	})
	.await
}

/// Retries every database-backed [`SubscriptionReconcileHold`]. Holds whose
/// subscription is no longer an active Stripe subscription are pruned; active
/// ones are queried from the provider and cleared atomically inside [`apply`].
async fn retry_reconcile_holds(services: &Services, config: &PaymentsConfig) -> rpc::Result<u32> {
	let db = services.db();
	let mut cursor: Option<Id<SubscriptionReconcileHold>> = None;
	let mut asked = 0_u32;

	loop {
		let holds = SubscriptionReconcileHold::query()
			.filter(|row| match cursor {
				Some(after) => row.id.gt(after),
				None => row.subscription.is_not_null(),
			})
			.order_by(|row| row.id.asc())
			.limit(EXPORT_CHUNK as u64)
			.all(db)
			.await?;
		let page_len = holds.len();
		if holds.is_empty() {
			break;
		}
		cursor = holds.last().map(|row| row.id);

		for hold in holds {
			let still_active_stripe =
				account(db, hold.organization_id)
					.await?
					.is_some_and(|acct| {
						provider_of(&acct) != Some(BillingProvider::Solana)
							&& plans::pays(&acct) && acct.subscription.as_deref()
							== Some(hold.subscription.as_str())
					});
			if !still_active_stripe {
				let sub = hold.subscription.clone();
				jobs::serializable(db, move |tx| {
					let sub = sub.clone();
					Box::pin(async move {
						clear_reconcile_hold(tx, &sub).await?;
						Ok(())
					})
				})
				.await?;
				continue;
			}
			follow(services, config, &hold.subscription, None).await;
			asked = asked.saturating_add(1);
		}

		if page_len < EXPORT_CHUNK {
			break;
		}
	}

	Ok(asked)
}

async fn load_held_orgs(db: &leptoskit_db::Db) -> leptoskit_db::Result<HashSet<Id<Organization>>> {
	let mut held = HashSet::new();
	let mut cursor: Option<Id<SubscriptionReconcileHold>> = None;
	loop {
		let rows = SubscriptionReconcileHold::query()
			.filter(|row| match cursor {
				Some(after) => row.id.gt(after),
				None => row.subscription.is_not_null(),
			})
			.order_by(|row| row.id.asc())
			.limit(EXPORT_CHUNK as u64)
			.all(db)
			.await?;
		let page_len = rows.len();
		if rows.is_empty() {
			break;
		}
		cursor = rows.last().map(|row| row.id);
		for row in rows {
			held.insert(row.organization_id);
		}
		if page_len < EXPORT_CHUNK {
			break;
		}
	}
	Ok(held)
}

/// [`reconcile_at_start`]'s pass. Answers how many subscriptions it asked
/// about.
async fn reconcile_running(services: &Services) -> rpc::Result<u64> {
	use futures::StreamExt as _;

	let Some(config) = &services.shipping().payments else {
		return Ok(0);
	};
	let mut cursor: Option<Id<BillingAccount>> = None;
	let mut asked = 0_u64;

	loop {
		let accounts = BillingAccount::query()
			.filter(|row| {
				let running = (row.provider.is_null()
					| row.provider.eq(BillingProvider::Stripe.code()))
					& row.subscription.is_not_null()
					& (row.status.eq(SubscriptionStatus::Trialing.code())
						| row.status.eq(SubscriptionStatus::Active.code())
						| row.status.eq(SubscriptionStatus::PastDue.code()));
				match cursor {
					Some(after) => running & row.id.gt(after),
					None => running,
				}
			})
			.order_by(|row| row.id.asc())
			.limit(EXPORT_CHUNK as u64)
			.all(services.db())
			.await?;
		let page_len = accounts.len();
		cursor = accounts.last().map(|row| row.id);
		let items: Vec<(Id<Organization>, String)> = accounts
			.into_iter()
			.filter_map(|account| {
				account
					.subscription
					.map(|subscription| (account.organization_id, subscription))
			})
			.collect();
		asked += u64::try_from(items.len()).unwrap_or(u64::MAX);
		futures::stream::iter(items)
			.for_each_concurrent(RECONCILE_AT_ONCE, |(organization_id, id)| async move {
				if !follow(services, config, &id, None).await
					&& let Err(error) = hold_reconcile(services.db(), organization_id, &id).await
				{
					eprintln!(
						"leptoskit-cloud: couldn't persist reconcile hold for subscription {id}: \
						 {error}"
					);
				}
			})
			.await;

		if page_len < EXPORT_CHUNK {
			return Ok(asked);
		}
	}
}

/// Up to `most` running Stripe subscriptions whose organisation is not on
/// the plan [`plans::decide`] gives it, so what was written about the
/// subscription is not what it pays for: one written by an earlier release
/// that kept no `subscribed_plan`, during a rollout. Asking the provider
/// writes what it says and settles the organisation ([`apply`]).
async fn misplaced(services: &Services, most: u64) -> rpc::Result<Vec<BillingAccount>> {
	let db = services.db();
	let mut found = Vec::new();
	let mut cursor: Option<Id<BillingAccount>> = None;

	loop {
		let accounts = BillingAccount::query()
			.filter(|row| {
				let running = (row.provider.is_null()
					| row.provider.eq(BillingProvider::Stripe.code()))
					& row.subscription.is_not_null()
					& (row.status.eq(SubscriptionStatus::Trialing.code())
						| row.status.eq(SubscriptionStatus::Active.code())
						| row.status.eq(SubscriptionStatus::PastDue.code()));
				match cursor {
					Some(after) => running & row.id.gt(after),
					None => running,
				}
			})
			.order_by(|row| row.id.asc())
			.limit(EXPORT_CHUNK as u64)
			.all(db)
			.await?;
		if accounts.is_empty() {
			return Ok(found);
		}
		let page_len = accounts.len();
		cursor = accounts.last().map(|row| row.id);
		let ids: Vec<Id<Organization>> = accounts.iter().map(|row| row.organization_id).collect();
		let written = Org::all_of(db, ids).await?;
		let mut decided = written.clone();
		plans::current(db, decided.iter_mut()).await?;
		let mut wrong: Vec<Id<Organization>> = written
			.iter()
			.zip(&decided)
			.filter(|(written, decided)| written.plan != decided.plan)
			.map(|(written, _)| written.id)
			.collect();

		// A grant past its date explains the difference, and the grant
		// sweep that follows ends it: no reason to ask.
		if !wrong.is_empty() {
			let now = leptoskit_db::now();
			let ending: Vec<Id<Organization>> = crate::tables::PlanGrant::query()
				.filter(|row| row.organization_id.in_list(wrong.clone()) & row.expires_at.lte(now))
				.all(db)
				.await?
				.into_iter()
				.map(|grant| grant.organization_id)
				.collect();
			wrong.retain(|id| !ending.contains(id));
		}
		found.extend(
			accounts
				.into_iter()
				.filter(|account| wrong.contains(&account.organization_id)),
		);

		if u64::try_from(found.len()).unwrap_or(u64::MAX) >= most || page_len < EXPORT_CHUNK {
			found.truncate(usize::try_from(most).unwrap_or(usize::MAX));
			return Ok(found);
		}
	}
}

/// Batch size for paginated metered-usage export queries.
const EXPORT_CHUNK: usize = 500;

/// Returns an event timestamp guaranteed to fall within `period` (`YYYY-MM`).
///
/// When `now` is already inside `period`, returns `now`. When `period` has
/// closed (for example, catching up a held or failed export after UTC midnight
/// at month's end), clamps to the last whole second of `period`
/// (`YYYY-MM-<last_day>T23:59:59Z`) so the payment provider attributes the
/// event to the original billing month.
fn period_event_timestamp(period: &str, now: leptoskit_db::Timestamp) -> leptoskit_db::Timestamp {
	if metering::period(now) == period {
		return now;
	}
	let Some((year_str, month_str)) = period.split_once('-') else {
		return now;
	};
	let (Ok(year), Ok(month)) = (year_str.parse::<i32>(), month_str.parse::<u32>()) else {
		return now;
	};
	let (next_year, next_month) = if month == 12 {
		(year + 1, 1)
	} else {
		(year, month + 1)
	};
	chrono::NaiveDate::from_ymd_opt(next_year, next_month, 1)
		.and_then(|first_next| first_next.and_hms_opt(0, 0, 0))
		.map(|naive| chrono::DateTime::<chrono::Utc>::from_naive_utc_and_offset(naive, chrono::Utc))
		.map_or(now, |next_start| next_start - chrono::TimeDelta::seconds(1))
}

/// Exports billable monthly usage beyond each paid plan's allowances to the
/// payment provider's Billing Meter Events API.
///
/// Every event is persisted to `pending_meter_exports` before calling the
/// provider and retried with the exact same idempotency identifier, delta, and
/// timestamp until confirmed, so a lost acknowledgement or crash never
/// double-bills. Failed or held accounts carry their original period in
/// `pending_export_periods` so UTC midnight rollovers never lose a charge, and
/// `subscription_reconcile_holds` keeps unreconciled subscriptions held across
/// leader handoffs.
///
/// # Errors
///
/// When the database fails. Provider outages are logged and retried on the
/// next sweep without aborting remaining organisations.
pub(crate) async fn export_metered_usage(services: &Services) -> rpc::Result<u32> {
	let now = leptoskit_db::now();
	export_month(services, &metering::period(now), now).await
}

/// [`export_metered_usage`] for `month` (`YYYY-MM`), the month an export
/// that began at `now` bills, plus any earlier carry-over periods persisted in
/// `pending_meter_exports` or `pending_export_periods`.
///
/// # Errors
///
/// When the database fails.
pub(crate) async fn export_month(
	services: &Services,
	month: &str,
	now: leptoskit_db::Timestamp,
) -> rpc::Result<u32> {
	let Some(config) = &services.shipping().payments else {
		return Ok(0);
	};
	if !config.has_metered_billing() {
		return Ok(0);
	}
	let Some(catalogue) = &services.shipping().catalogue else {
		return Ok(0);
	};
	// Not before every running subscription's plan has been asked about
	// once in this process, and any persisted reconcile holds have been
	// retried against the provider.
	reconcile_at_start(services).await;
	retry_reconcile_holds(services, config).await?;

	let db = services.db();
	let held_orgs = load_held_orgs(db).await?;
	let mut exported = 0_u32;

	// First drain any prior periods that carried over due to a reconcile hold,
	// provider outage, or lost acknowledgement before month's end.
	let carryovers = load_carryover_orgs_by_period(db, month).await?;
	for (carry_period, org_set) in carryovers {
		let org_ids: Vec<Id<Organization>> = org_set.into_iter().collect();
		for chunk in org_ids.chunks(EXPORT_CHUNK) {
			let accounts = BillingAccount::query()
				.filter(|row| row.organization_id.in_list(chunk.to_vec()))
				.all(db)
				.await?;
			let granted = plans::held_grant(db, chunk, &carry_period).await?;
			let seen: HashSet<Id<Organization>> =
				accounts.iter().map(|acct| acct.organization_id).collect();
			for account in accounts {
				let ctx = ExportContext {
					db,
					config,
					catalogue,
					period: &carry_period,
					now,
					granted: &granted,
					held_orgs: &held_orgs,
				};
				exported += export_account_for_period(&ctx, &account).await?;
			}
			for org_id in chunk {
				if !seen.contains(org_id) {
					clear_pending_export_period(db, *org_id, &carry_period).await?;
				}
			}
		}
	}

	let mut cursor: Option<Id<BillingAccount>> = None;

	loop {
		let accounts = BillingAccount::query()
			.filter(|row| {
				let with_customer = row.customer.is_not_null();
				match cursor {
					Some(after) => with_customer & row.id.gt(after),
					None => with_customer,
				}
			})
			.order_by(|row| row.id.asc())
			.limit(EXPORT_CHUNK as u64)
			.all(db)
			.await?;
		let page_len = accounts.len();
		if accounts.is_empty() {
			break;
		}
		cursor = accounts.last().map(|row| row.id);

		let org_ids: Vec<Id<Organization>> = accounts.iter().map(|a| a.organization_id).collect();
		// No overage is charged for a month in which the organisation held
		// a grant at any moment, even once it has ended: asked about the
		// month this export bills, which can be over by the time it is
		// asked.
		let granted = plans::held_grant(db, &org_ids, month).await?;

		for account in accounts {
			let ctx = ExportContext {
				db,
				config,
				catalogue,
				period: month,
				now,
				granted: &granted,
				held_orgs: &held_orgs,
			};
			exported += export_account_for_period(&ctx, &account).await?;
		}

		if page_len < EXPORT_CHUNK {
			break;
		}
	}

	Ok(exported)
}

struct ExportContext<'a> {
	db: &'a leptoskit_db::Db,
	config: &'a PaymentsConfig,
	catalogue: &'a crate::pricing::Catalogue,
	period: &'a str,
	now: leptoskit_db::Timestamp,
	granted: &'a HashSet<Id<Organization>>,
	held_orgs: &'a HashSet<Id<Organization>>,
}

async fn load_carryover_orgs_by_period(
	db: &leptoskit_db::Db,
	current_month: &str,
) -> leptoskit_db::Result<BTreeMap<String, BTreeSet<Id<Organization>>>> {
	let mut periods: BTreeMap<String, BTreeSet<Id<Organization>>> = BTreeMap::new();

	let mut pending_cursor: Option<Id<PendingMeterExport>> = None;
	loop {
		let rows = PendingMeterExport::query()
			.filter(|row| match pending_cursor {
				Some(after) => row.period.ne(current_month) & row.id.gt(after),
				None => row.period.ne(current_month),
			})
			.order_by(|row| row.id.asc())
			.limit(EXPORT_CHUNK as u64)
			.all(db)
			.await?;
		let page_len = rows.len();
		if rows.is_empty() {
			break;
		}
		pending_cursor = rows.last().map(|row| row.id);
		for row in rows {
			periods
				.entry(row.period)
				.or_default()
				.insert(row.organization_id);
		}
		if page_len < EXPORT_CHUNK {
			break;
		}
	}

	let mut period_cursor: Option<Id<PendingExportPeriod>> = None;
	loop {
		let rows = PendingExportPeriod::query()
			.filter(|row| match period_cursor {
				Some(after) => row.period.ne(current_month) & row.id.gt(after),
				None => row.period.ne(current_month),
			})
			.order_by(|row| row.id.asc())
			.limit(EXPORT_CHUNK as u64)
			.all(db)
			.await?;
		let page_len = rows.len();
		if rows.is_empty() {
			break;
		}
		period_cursor = rows.last().map(|row| row.id);
		for row in rows {
			periods
				.entry(row.period)
				.or_default()
				.insert(row.organization_id);
		}
		if page_len < EXPORT_CHUNK {
			break;
		}
	}

	Ok(periods)
}

async fn drain_pending_meter_exports(
	ctx: &ExportContext<'_>,
	org_id: Id<Organization>,
	customer: &str,
	pending_rows: Vec<PendingMeterExport>,
) -> rpc::Result<(u32, bool, HashSet<String>)> {
	let mut exported = 0_u32;
	let mut any_failed = false;
	let mut still_pending: HashSet<String> = HashSet::new();

	for pending in pending_rows {
		let Some(event_name) = ctx.config.meter_events.get(&pending.meter) else {
			still_pending.insert(pending.meter);
			continue;
		};
		let delta = u64::try_from(pending.delta.max(0)).unwrap_or(0);
		if delta == 0 {
			confirm_pending_meter_export(ctx.db, &pending).await?;
			continue;
		}
		match ctx
			.config
			.provider
			.report_meter_event(MeterEvent {
				event_name,
				customer,
				value: delta,
				identifier: &pending.identifier,
				timestamp: pending.event_timestamp,
			})
			.await
		{
			Ok(()) => {
				confirm_pending_meter_export(ctx.db, &pending).await?;
				exported += 1;
			}
			Err(error) => {
				any_failed = true;
				still_pending.insert(pending.meter.clone());
				record_pending_export_period(ctx.db, org_id, ctx.period).await?;
				eprintln!(
					"leptoskit-cloud: metered usage export retry failed for org {} period {} \
					 meter {}: {error}",
					org_id.uuid(),
					ctx.period,
					pending.meter
				);
			}
		}
	}

	Ok((exported, any_failed, still_pending))
}

async fn export_new_meter_deltas(
	ctx: &ExportContext<'_>,
	org_id: Id<Organization>,
	customer: &str,
	plan: &crate::pricing::Plan,
	still_pending: &HashSet<String>,
) -> rpc::Result<(u32, bool)> {
	let usage_rows = metering::rows(ctx.db, org_id, ctx.period).await?;
	if usage_rows.is_empty() {
		return Ok((0, false));
	}

	let usage = metering::total(&usage_rows);
	let previous_exports: HashMap<String, u64> = MeterExport::query()
		.filter(|row| row.organization_id.eq(org_id) & row.period.eq(ctx.period))
		.all(ctx.db)
		.await?
		.into_iter()
		.map(|row| {
			(
				row.meter,
				u64::try_from(row.exported_quantity.max(0)).unwrap_or(0),
			)
		})
		.collect();
	let event_timestamp = period_event_timestamp(ctx.period, ctx.now);
	let mut exported = 0_u32;
	let mut any_failed = false;

	for (meter_code, event_name) in &ctx.config.meter_events {
		if still_pending.contains(meter_code) {
			continue;
		}
		let Ok(meter) = meter_code.parse::<Meter>() else {
			continue;
		};
		let allowance = plan.allowances.get(&meter).copied().unwrap_or(0);
		let billable = usage.get(meter).saturating_sub(allowance);
		let already = previous_exports.get(meter_code).copied().unwrap_or(0);
		if billable <= already {
			continue;
		}
		let delta = billable - already;
		let identifier = format!(
			"lk:{}:{}:{meter_code}:{billable}",
			org_id.uuid(),
			ctx.period
		);
		let pending = stage_pending_meter_export(
			ctx.db,
			org_id,
			ctx.period,
			meter_code,
			&identifier,
			(delta, billable),
			event_timestamp,
		)
		.await?;
		let send_delta = u64::try_from(pending.delta.max(0)).unwrap_or(0);

		match ctx
			.config
			.provider
			.report_meter_event(MeterEvent {
				event_name,
				customer,
				value: send_delta,
				identifier: &pending.identifier,
				timestamp: pending.event_timestamp,
			})
			.await
		{
			Ok(()) => {
				confirm_pending_meter_export(ctx.db, &pending).await?;
				exported += 1;
			}
			Err(error) => {
				any_failed = true;
				record_pending_export_period(ctx.db, org_id, ctx.period).await?;
				eprintln!(
					"leptoskit-cloud: metered usage export failed for org {} period {} meter \
					 {meter_code}: {error}",
					org_id.uuid(),
					ctx.period
				);
			}
		}
	}

	Ok((exported, any_failed))
}

async fn export_account_for_period(
	ctx: &ExportContext<'_>,
	account: &BillingAccount,
) -> rpc::Result<u32> {
	let org_id = account.organization_id;
	if provider_of(account) == Some(BillingProvider::Solana) {
		clear_pending_export_period(ctx.db, org_id, ctx.period).await?;
		return Ok(0);
	}
	let Some(customer) = account.customer.as_deref() else {
		clear_pending_export_period(ctx.db, org_id, ctx.period).await?;
		return Ok(0);
	};

	let pending_rows = PendingMeterExport::query()
		.filter(|row| row.organization_id.eq(org_id) & row.period.eq(ctx.period))
		.all(ctx.db)
		.await?;

	// A subscription held by start-up reconciliation stays out of export until
	// the provider answers; persist its period so midnight rollover never drops
	// the month's usage.
	if ctx.held_orgs.contains(&org_id) {
		if (plans::pays(account) && !ctx.granted.contains(&org_id)) || !pending_rows.is_empty() {
			record_pending_export_period(ctx.db, org_id, ctx.period).await?;
		}
		return Ok(0);
	}

	// Phase 1: retry any previously persisted in-flight events with their exact
	// identifier, delta, and timestamp before computing any later delta.
	let (mut exported, mut any_failed, still_pending) =
		drain_pending_meter_exports(ctx, org_id, customer, pending_rows).await?;

	// Phase 2: stage and send newly accumulated billable deltas for meters with
	// no unconfirmed in-flight event.
	if plans::pays(account)
		&& !ctx.granted.contains(&org_id)
		&& let Some(plan) = account
			.subscribed_plan
			.as_deref()
			.and_then(|plan| ctx.catalogue.plan(plan))
			.filter(|plan| plan.monthly.is_some_and(|monthly| monthly > 0))
	{
		let (new_exported, failed) =
			export_new_meter_deltas(ctx, org_id, customer, plan, &still_pending).await?;
		exported += new_exported;
		any_failed |= failed;
	}

	if !any_failed && still_pending.is_empty() {
		clear_pending_export_period(ctx.db, org_id, ctx.period).await?;
	}

	Ok(exported)
}

async fn record_pending_export_period(
	db: &leptoskit_db::Db,
	organization_id: Id<Organization>,
	period: &str,
) -> rpc::Result<()> {
	let period = period.to_owned();
	jobs::serializable(db, move |tx| {
		let period = period.clone();
		Box::pin(async move {
			let exists = PendingExportPeriod::query()
				.filter(|row| {
					row.organization_id.eq(organization_id) & row.period.eq(period.as_str())
				})
				.first(tx)
				.await?
				.is_some();
			if !exists {
				NewPendingExportPeriod {
					organization_id,
					period,
				}
				.insert(tx)
				.await?;
			}
			Ok(())
		})
	})
	.await
}

async fn clear_pending_export_period(
	db: &leptoskit_db::Db,
	organization_id: Id<Organization>,
	period: &str,
) -> rpc::Result<()> {
	let period = period.to_owned();
	jobs::serializable(db, move |tx| {
		let period = period.clone();
		Box::pin(async move {
			PendingExportPeriod::query()
				.filter(|row| {
					row.organization_id.eq(organization_id) & row.period.eq(period.as_str())
				})
				.delete(tx)
				.await?;
			Ok(())
		})
	})
	.await
}

async fn stage_pending_meter_export(
	db: &leptoskit_db::Db,
	organization_id: Id<Organization>,
	period: &str,
	meter: &str,
	identifier: &str,
	(delta, target_quantity): (u64, u64),
	event_timestamp: leptoskit_db::Timestamp,
) -> rpc::Result<PendingMeterExport> {
	let period = period.to_owned();
	let meter = meter.to_owned();
	let identifier = identifier.to_owned();
	let delta = i64::try_from(delta).unwrap_or(i64::MAX);
	let target_quantity = i64::try_from(target_quantity).unwrap_or(i64::MAX);
	jobs::serializable(db, move |tx| {
		let period = period.clone();
		let meter = meter.clone();
		let identifier = identifier.clone();
		Box::pin(async move {
			if let Some(existing) = PendingMeterExport::query()
				.filter(|row| {
					row.organization_id.eq(organization_id)
						& row.period.eq(period.as_str())
						& row.meter.eq(meter.as_str())
				})
				.first(tx)
				.await?
			{
				return Ok(existing);
			}
			let inserted = NewPendingMeterExport {
				organization_id,
				period,
				meter,
				identifier,
				delta,
				target_quantity,
				event_timestamp,
			}
			.insert(tx)
			.await?;
			Ok(inserted)
		})
	})
	.await
}

async fn confirm_pending_meter_export(
	db: &leptoskit_db::Db,
	pending: &PendingMeterExport,
) -> rpc::Result<()> {
	let pending_id = pending.id;
	let organization_id = pending.organization_id;
	let period = pending.period.clone();
	let meter = pending.meter.clone();
	let quantity = pending.target_quantity;
	jobs::serializable(db, move |tx| {
		let period = period.clone();
		let meter = meter.clone();
		Box::pin(async move {
			if let Some(mut row) = MeterExport::query()
				.filter(|row| {
					row.organization_id.eq(organization_id)
						& row.period.eq(period.as_str())
						& row.meter.eq(meter.as_str())
				})
				.first(tx)
				.await?
			{
				if quantity > row.exported_quantity {
					row.exported_quantity = quantity;
					row.save(tx).await?;
				}
			} else {
				NewMeterExport {
					organization_id,
					period,
					meter,
					exported_quantity: quantity,
				}
				.insert(tx)
				.await?;
			}
			PendingMeterExport::query()
				.filter(|row| row.id.eq(pending_id))
				.delete(tx)
				.await?;
			Ok(())
		})
	})
	.await
}

/// Writes what an event came to, and that the event is dealt with, in one
/// transaction.
async fn settle(services: &Services, event: &Event, write: &Write) -> rpc::Result<()> {
	let owned = (services.clone(), event.clone(), write.clone());
	let woke = jobs::serializable(services.db(), move |tx| {
		let (services, event, write) = owned.clone();
		Box::pin(async move {
			let Some(config) = &services.shipping().payments else {
				return Ok(false);
			};
			let (organization, woke) = match &write {
				Write::Follow(subscription) => apply(tx, &services, config, subscription).await?,
				Write::Note { action, customer } => {
					let customer = customer.as_str();
					let account = BillingAccount::query()
						.filter(|row| row.customer.eq(customer))
						.first(tx)
						.await?;

					if let Some(account) = &account {
						audit::record_provider(
							tx,
							action,
							account.organization_id,
							Some(event.id.clone()),
						)
						.await?;
					}

					(account.map(|account| account.organization_id), false)
				}
				Write::Nothing => (None, false),
			};
			NewPaymentEvent {
				collection_period: None,
				collection_amount_atomic: None,
				collection_overage_minor: None,
				collection_terms: None,
				event: event.id.clone(),
				kind: event.kind.clone(),
				organization_id: organization,
			}
			.insert(tx)
			.await?;
			Ok(woke)
		})
	})
	.await?;
	if woke {
		jobs::wake(services);
	}
	Ok(())
}

async fn seen(services: &Services, event: &str) -> leptoskit_db::Result<bool> {
	PaymentEvent::query()
		.filter(|row| row.event.eq(event))
		.first(services.db())
		.await
		.map(|row| row.is_some())
}

/// Deals with one event: `Ok` once it is, and `Err` when the provider
/// should send it again.
async fn deal_with(services: &Services, config: &PaymentsConfig, event: &Event) -> Result<(), ()> {
	if seen(services, &event.id).await.map_err(|_| ())? {
		return Ok(());
	}

	let write = match reason(event) {
		Reason::Subscription(id) => {
			match config.provider.subscription(&id).await {
				Ok(subscription) => Write::Follow(subscription),
				// A subscription the provider doesn't have is nobody's.
				Err(PaymentError::NotFound) => Write::Nothing,
				Err(PaymentError::Unavailable) => return Err(()),
			}
		}
		Reason::Risk { action, charge } => {
			// Whose charge it was is the provider's to say, never the
			// event's. A note that can't be placed isn't asked for again:
			// it changes nothing, and the provider keeps its own record.
			let customer = match charge {
				Some(charge) => config
					.provider
					.charge_customer(&charge)
					.await
					.ok()
					.flatten(),
				None => None,
			};
			customer.map_or(Write::Nothing, |customer| Write::Note { action, customer })
		}
		Reason::Nothing => Write::Nothing,
	};

	match settle(services, event, &write).await {
		Ok(()) => {
			if let Write::Follow(subscription) = write {
				let id = subscription.id.clone();
				follow(services, config, &id, Some(subscription)).await;
			}

			Ok(())
		}
		// The same event, dealt with by another delivery meanwhile.
		Err(rpc::Error::Conflict(_)) if seen(services, &event.id).await.unwrap_or(false) => Ok(()),
		Err(_) => Err(()),
	}
}

/// The route the provider posts its events to. It answers 200 for an
/// event that is dealt with, whatever it was; 400 for a body that isn't a
/// signed event, or is one from the other of the provider's test and live
/// modes; and 503 when the event should be sent again.
pub(crate) async fn stripe_webhook(
	State(services): State<Services>,
	headers: HeaderMap,
	body: Body,
) -> StatusCode {
	let Some(config) = &services.shipping().payments else {
		return StatusCode::NOT_FOUND;
	};
	let Ok(body) = leptoskit_axum::axum::body::to_bytes(body, payments::MAX_EVENT_LEN).await else {
		return StatusCode::PAYLOAD_TOO_LARGE;
	};
	let signature = headers
		.get("stripe-signature")
		.and_then(|value| value.to_str().ok())
		.unwrap_or_default();
	let event = match payments::verify_event(
		&config.webhook_secret,
		signature,
		&body,
		leptoskit_db::now(),
	) {
		Ok(event) => event,
		Err(EventError::Signature | EventError::Malformed) => return StatusCode::BAD_REQUEST,
	};

	if event.livemode != config.livemode {
		return StatusCode::BAD_REQUEST;
	}

	match deal_with(&services, config, &event).await {
		Ok(()) => StatusCode::OK,
		Err(()) => StatusCode::SERVICE_UNAVAILABLE,
	}
}

// ---------------------------------------------------------------------------
// Solana Subscriptions RPC actions and batched on-chain sweeper sync
// ---------------------------------------------------------------------------

fn parse_solana_address(raw: &str, label: &str) -> rpc::Result<SolanaAddress> {
	SolanaAddress::parse(raw.trim()).map_err(|_| {
		rpc::Error::invalid(format!(
			"invalid_solana_address: `{label}` must be a valid base58 Solana public key"
		))
	})
}

pub(crate) fn validate_tx_signature(raw: Option<String>) -> rpc::Result<Option<String>> {
	let Some(raw) = raw else {
		return Ok(None);
	};
	let trimmed = raw.trim();
	if trimmed.is_empty()
		|| trimmed.len() > 88
		|| leptoskit_db::base58::decode_exact::<64>(trimmed).is_none()
	{
		return Err(rpc::Error::invalid(
			"invalid_tx_signature: transaction signature must be a valid base58 64-byte signature",
		));
	}
	Ok(Some(trimmed.to_owned()))
}

pub(crate) fn map_solana_error(error: SolanaBillingError) -> rpc::Error {
	match error {
		SolanaBillingError::Rpc(SolanaRpcError::Unavailable | SolanaRpcError::InvalidResponse) => {
			rpc::Error::conflict(
				"payments_unavailable: the Solana RPC endpoint couldn't be reached just now; try \
				 again",
			)
		}
		SolanaBillingError::Rpc(SolanaRpcError::RpcError { code, message }) => {
			rpc::Error::conflict(format!("solana_rpc_error: Solana RPC ({code}): {message}"))
		}
		SolanaBillingError::PlanNotConfigured(plan) => rpc::Error::conflict(format!(
			"plan_not_sold: the `{plan}` plan isn't available for Solana subscriptions"
		)),
		SolanaBillingError::SubscriptionAlreadyExists(_) => rpc::Error::conflict(
			"already_subscribed: that wallet already has an on-chain subscription to this \
				 plan; verify it instead",
		),
		SolanaBillingError::SubscriptionAlreadyCancelled => rpc::Error::conflict(
			"already_cancelled: this Solana subscription is already scheduled to end at \
				 period end",
		),
		SolanaBillingError::SubscriptionNotCancelled => {
			rpc::Error::conflict("not_cancelled: this Solana subscription is not cancelled")
		}
		SolanaBillingError::SubscriptionNotFoundOnChain(_)
		| SolanaBillingError::AuthorityNotFoundOnChain(_) => rpc::Error::conflict(
			"solana_subscription_not_found: no on-chain subscription delegation was found for \
				 that wallet and plan",
		),
		SolanaBillingError::SubscriptionExpired => rpc::Error::conflict(
			"solana_subscription_expired: that on-chain subscription has expired",
		),
		SolanaBillingError::SubscriptionStaleAuthority => rpc::Error::conflict(
			"solana_authority_stale: the wallet's subscription authority was closed or \
				 re-initialized",
		),
		SolanaBillingError::TokenAccountNotFound(_)
		| SolanaBillingError::TokenAccountInvalidOwner
		| SolanaBillingError::TokenAccountNotInitialized
		| SolanaBillingError::TokenAccountMismatch
		| SolanaBillingError::TokenDelegateMismatch
		| SolanaBillingError::InsufficientDelegatedAllowance { .. } => {
			rpc::Error::conflict(format!("solana_token_not_approved: {error}"))
		}
		other => rpc::Error::conflict(format!("solana_subscription_invalid: {other}")),
	}
}

fn solana_plan_spec<'a>(
	services: &'a Services,
	config: &'a SolanaPaymentsConfig,
	plan: &str,
) -> rpc::Result<(String, &'a solana_payments::SolanaPlanSpec)> {
	let entry = services
		.shipping()
		.catalogue
		.as_ref()
		.and_then(|catalogue| catalogue.plan(plan))
		.ok_or_else(|| {
			rpc::Error::not_found(format!(
				"plan_not_found: this cloud has no `{}` plan",
				super::shown(plan)
			))
		})?;
	let spec = config
		.plan_spec(entry.id.as_str())
		.filter(|_| !entry.is_free())
		.ok_or_else(|| {
			rpc::Error::conflict(format!(
				"plan_not_sold: the `{}` plan can't be subscribed to with Solana",
				entry.id
			))
		})?;
	Ok((entry.id.as_str().to_owned(), spec))
}

async fn delegation_claimed_by_other(
	tx: &leptoskit_db::Tx,
	organization_id: Id<Organization>,
	delegation_pda: &str,
) -> leptoskit_db::Result<bool> {
	let rows = BillingAccount::query()
		.filter(|row| {
			row.solana_delegation_pda.eq(delegation_pda) & row.organization_id.ne(organization_id)
		})
		.all(tx)
		.await?;
	Ok(rows
		.iter()
		.any(|row| status(row).is_some_and(SubscriptionStatus::keeps_plan)))
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct StartSolanaPrepare {
	organization: String,
	plan: String,
	subscriber: String,
	payer: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct SolanaPrepareChecked {
	plan: String,
	subscriber: SolanaAddress,
	payer: Option<SolanaAddress>,
}

impl rpc::Operation for StartSolanaPrepare {
	type Context = rpc::MutationCx;
	type Output = SolanaPrepareChecked;

	const KIND: rpc::Kind = rpc::Kind::Mutation;
	const NAME: &'static str = "solana_subscription_prepare";

	fn run(
		self,
		cx: &rpc::MutationCx,
	) -> impl Future<Output = rpc::Result<SolanaPrepareChecked>> + Send {
		start_solana_prepare(cx, self)
	}
}

async fn start_solana_prepare(
	cx: &rpc::MutationCx,
	args: StartSolanaPrepare,
) -> rpc::Result<SolanaPrepareChecked> {
	let access = authorize::organization(
		cx.tx(),
		cx.context(),
		&args.organization,
		Permission::ManageCryptoBilling,
	)
	.await?;
	let services = services(cx.context())?;
	let Some(config) = &services.shipping().solana_payments else {
		return Err(unavailable());
	};
	let subscriber = parse_solana_address(&args.subscriber, "subscriber")?;
	let payer = args
		.payer
		.as_deref()
		.map(|value| parse_solana_address(value, "payer"))
		.transpose()?;
	let (plan, spec) = solana_plan_spec(services, config, &args.plan)?;
	let organization_id = access.organization.id;

	if let Some(existing) = account(cx.tx(), organization_id).await?
		&& status(&existing).is_some_and(SubscriptionStatus::keeps_plan)
	{
		let message = match provider_of(&existing) {
			Some(BillingProvider::Stripe) => {
				format!(
					"already_subscribed: `{}` already has an active Stripe subscription; cancel \
					 it in `portal` before starting a Solana subscription",
					access.organization.slug
				)
			}
			_ => {
				format!(
					"already_subscribed: `{}` already has an active Solana subscription",
					access.organization.slug
				)
			}
		};
		return Err(rpc::Error::conflict(message));
	}

	let delegation = find_subscription_delegation(&config.program_id, &spec.plan_pda, &subscriber)
		.ok_or_else(|| rpc::Error::server("could not derive Solana subscription PDA"))?
		.address
		.to_string();
	if delegation_claimed_by_other(cx.tx(), organization_id, &delegation).await? {
		return Err(rpc::Error::conflict(
			"solana_subscription_already_bound: that wallet's subscription to this plan is \
			 already attached to another organisation",
		));
	}

	pace(cx.tx(), services, organization_id).await?;
	audit::record(
		cx.tx(),
		&Actor::from(&access.caller),
		"billing.solana_prepare",
		Some(organization_id),
		None,
		Some(plan.clone()),
		&client(cx.context()),
	)
	.await?;

	Ok(SolanaPrepareChecked {
		plan,
		subscriber,
		payer,
	})
}

pub(crate) async fn solana_subscription_prepare(
	cx: &rpc::ActionCx,
	organization: String,
	plan: String,
	subscriber: String,
	payer: Option<String>,
) -> rpc::Result<PreparedSolanaSubscription> {
	let services = services(cx.context())?;
	let checked = cx
		.mutate(StartSolanaPrepare {
			organization,
			plan,
			subscriber,
			payer,
		})
		.await?;
	let Some(config) = &services.shipping().solana_payments else {
		return Err(unavailable());
	};
	solana_payments::prepare_subscription(
		config,
		&checked.plan,
		&checked.subscriber,
		checked.payer,
		leptoskit_db::now(),
	)
	.await
	.map_err(map_solana_error)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct StartSolanaVerify {
	organization: String,
	plan: String,
	subscriber: String,
	tx_signature: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct SolanaVerifyChecked {
	plan: String,
	subscriber: SolanaAddress,
	tx_signature: Option<String>,
}

impl rpc::Operation for StartSolanaVerify {
	type Context = rpc::MutationCx;
	type Output = SolanaVerifyChecked;

	const KIND: rpc::Kind = rpc::Kind::Mutation;
	const NAME: &'static str = "solana_subscription_verify";

	fn run(
		self,
		cx: &rpc::MutationCx,
	) -> impl Future<Output = rpc::Result<SolanaVerifyChecked>> + Send {
		start_solana_verify(cx, self)
	}
}

async fn start_solana_verify(
	cx: &rpc::MutationCx,
	args: StartSolanaVerify,
) -> rpc::Result<SolanaVerifyChecked> {
	let access = authorize::organization(
		cx.tx(),
		cx.context(),
		&args.organization,
		Permission::ManageCryptoBilling,
	)
	.await?;
	let services = services(cx.context())?;
	let Some(config) = &services.shipping().solana_payments else {
		return Err(unavailable());
	};
	let subscriber = parse_solana_address(&args.subscriber, "subscriber")?;
	let tx_signature = validate_tx_signature(args.tx_signature)?;
	let (plan, spec) = solana_plan_spec(services, config, &args.plan)?;
	let organization_id = access.organization.id;

	if let Some(existing) = account(cx.tx(), organization_id).await?
		&& status(&existing).is_some_and(SubscriptionStatus::keeps_plan)
		&& provider_of(&existing) != Some(BillingProvider::Solana)
	{
		return Err(rpc::Error::conflict(format!(
			"already_subscribed: `{}` has an active Stripe subscription; cancel it in `portal` \
			 before switching to Solana",
			access.organization.slug
		)));
	}

	let delegation = find_subscription_delegation(&config.program_id, &spec.plan_pda, &subscriber)
		.ok_or_else(|| rpc::Error::server("could not derive Solana subscription PDA"))?
		.address
		.to_string();
	if delegation_claimed_by_other(cx.tx(), organization_id, &delegation).await? {
		return Err(rpc::Error::conflict(
			"solana_subscription_already_bound: that on-chain subscription is already attached to \
			 another organisation",
		));
	}

	pace(cx.tx(), services, organization_id).await?;
	Ok(SolanaVerifyChecked {
		plan,
		subscriber,
		tx_signature,
	})
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct CommitSolanaSubscription {
	organization: String,
	plan_slug: String,
	plan_pda: String,
	subscription_pda: String,
	authority_pda: String,
	subscriber: String,
	mint: String,
	status: SubscriptionStatus,
	period_end: leptoskit_db::Timestamp,
	cancel_at_period_end: bool,
	tx_signature: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct CommittedSolanaSubscription {
	summary: SubscriptionSummary,
	woke: bool,
}

impl rpc::Operation for CommitSolanaSubscription {
	type Context = rpc::MutationCx;
	type Output = CommittedSolanaSubscription;

	const KIND: rpc::Kind = rpc::Kind::Mutation;
	const NAME: &'static str = "solana_subscription_verify";

	fn run(
		self,
		cx: &rpc::MutationCx,
	) -> impl Future<Output = rpc::Result<CommittedSolanaSubscription>> + Send {
		commit_solana_subscription(cx, self)
	}
}

async fn commit_solana_subscription(
	cx: &rpc::MutationCx,
	args: CommitSolanaSubscription,
) -> rpc::Result<CommittedSolanaSubscription> {
	let access = authorize::organization(
		cx.tx(),
		cx.context(),
		&args.organization,
		Permission::ManageCryptoBilling,
	)
	.await?;
	let services = services(cx.context())?;
	if services.shipping().solana_payments.is_none() {
		return Err(unavailable());
	}
	let organization_id = access.organization.id;
	let existing = account(cx.tx(), organization_id).await?;

	if let Some(existing) = &existing
		&& status(existing).is_some_and(SubscriptionStatus::keeps_plan)
		&& provider_of(existing) != Some(BillingProvider::Solana)
	{
		return Err(rpc::Error::conflict(format!(
			"already_subscribed: `{}` has an active Stripe subscription; cancel it in `portal` \
			 before switching to Solana",
			access.organization.slug
		)));
	}

	if delegation_claimed_by_other(cx.tx(), organization_id, &args.subscription_pda).await? {
		return Err(rpc::Error::conflict(
			"solana_subscription_already_bound: that on-chain subscription is already attached to \
			 another organisation",
		));
	}

	let billed_before = existing
		.as_ref()
		.map(|existing| billed_by(services, existing));
	let subscription_ref = format!("solana:{}", args.subscription_pda);
	let subscribed_plan = (!args.status.is_over()).then(|| args.plan_slug.clone());
	let mut billing_account = match existing {
		Some(mut row) => {
			row.provider = Some(BillingProvider::Solana.code().to_owned());
			row.subscription = Some(subscription_ref);
			row.status = Some(args.status.code().to_owned());
			row.period_end = Some(args.period_end);
			row.cancel_at_period_end = Some(args.cancel_at_period_end);
			row.solana_subscriber = Some(args.subscriber);
			row.solana_plan_pda = Some(args.plan_pda);
			row.solana_delegation_pda = Some(args.subscription_pda.clone());
			row.solana_authority_pda = Some(args.authority_pda);
			row.solana_mint = Some(args.mint);
			if args.tx_signature.is_some() {
				row.solana_tx_signature = args.tx_signature;
			}
			row.subscribed_plan.clone_from(&subscribed_plan);
			row.save(cx.tx()).await?;
			row
		}
		None => {
			NewBillingAccount {
				organization_id,
				spend_cap: None,
				customer: None,
				subscription: Some(subscription_ref),
				status: Some(args.status.code().to_owned()),
				period_end: Some(args.period_end),
				cancel_at_period_end: Some(args.cancel_at_period_end),
				provider: Some(BillingProvider::Solana.code().to_owned()),
				solana_subscriber: Some(args.subscriber),
				solana_plan_pda: Some(args.plan_pda),
				solana_delegation_pda: Some(args.subscription_pda.clone()),
				solana_authority_pda: Some(args.authority_pda),
				solana_mint: Some(args.mint),
				solana_tx_signature: args.tx_signature,
				subscribed_plan,
			}
			.insert(cx.tx())
			.await?
		}
	};

	let mut organization = Org::one(cx.tx(), organization_id).await?;
	let mut woke = false;
	let moved = plans::settle(cx.tx(), &mut organization).await?;

	// A cap raised past the plan's own while Stripe metered usage doesn't
	// carry over to a subscription that doesn't, even on the same plan.
	if moved.is_some()
		|| billed_before.is_some_and(|before| before != billed_by(services, &billing_account))
	{
		let allow_overages = services
			.shipping()
			.solana_payments
			.as_ref()
			.is_some_and(|config| config.allow_overages);
		clamp_cap_to_plan(
			cx.tx(),
			services,
			allow_overages,
			&mut billing_account,
			&organization.plan,
		)
		.await?;
	}

	if let Some(from) = moved {
		let change = format!("{from} to {}", organization.plan);
		audit::record(
			cx.tx(),
			&Actor::from(&access.caller),
			"billing.solana_plan_changed",
			Some(organization_id),
			None,
			Some(change),
			&client(cx.context()),
		)
		.await?;
		let suspended =
			super::billing::suspend_for_plan_downgrade(cx.tx(), services, &organization).await?;
		let resumed =
			super::billing::resume_eligible_for_organization(cx.tx(), services, &organization)
				.await?;
		woke = suspended > 0 || resumed > 0;
	}

	audit::record(
		cx.tx(),
		&Actor::from(&access.caller),
		"billing.solana_subscribe",
		Some(organization_id),
		None,
		Some(format!("{} ({})", args.plan_slug, args.subscription_pda)),
		&client(cx.context()),
	)
	.await?;

	let grant = plans::granted(cx.tx(), services, organization_id, Some(&billing_account)).await?;
	let summary =
		build_subscription_summary(services, organization.plan, Some(&billing_account), grant);
	Ok(CommittedSolanaSubscription { summary, woke })
}

pub(crate) async fn solana_subscription_verify(
	cx: &rpc::ActionCx,
	organization: String,
	plan: String,
	subscriber: String,
	tx_signature: Option<String>,
) -> rpc::Result<SubscriptionSummary> {
	let services = services(cx.context())?;
	let checked = cx
		.mutate(StartSolanaVerify {
			organization: organization.clone(),
			plan,
			subscriber,
			tx_signature,
		})
		.await?;
	let Some(config) = &services.shipping().solana_payments else {
		return Err(unavailable());
	};
	let verified: VerifiedSolanaSubscription = solana_payments::verify_subscription(
		config,
		&checked.plan,
		&checked.subscriber,
		leptoskit_db::now(),
	)
	.await
	.map_err(map_solana_error)?;
	let committed = Box::pin(cx.mutate(CommitSolanaSubscription {
		organization,
		plan_slug: verified.plan_slug,
		plan_pda: verified.plan_pda.to_string(),
		subscription_pda: verified.subscription_pda.to_string(),
		authority_pda: verified.subscription_authority_pda.to_string(),
		subscriber: verified.subscriber.to_string(),
		mint: config.mint.to_string(),
		status: verified.status,
		period_end: verified.period_end,
		cancel_at_period_end: verified.cancel_at_period_end,
		tx_signature: checked.tx_signature,
	}))
	.await?;
	if committed.woke {
		jobs::wake(services);
	}
	Ok(committed.summary)
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
enum SolanaLifecycleKind {
	Cancel,
	Resume,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct StartSolanaLifecycle {
	organization: String,
	kind: SolanaLifecycleKind,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct SolanaLifecycleTarget {
	subscriber: SolanaAddress,
	plan_pda: SolanaAddress,
}

impl rpc::Operation for StartSolanaLifecycle {
	type Context = rpc::MutationCx;
	type Output = SolanaLifecycleTarget;

	const KIND: rpc::Kind = rpc::Kind::Mutation;
	const NAME: &'static str = "solana_subscription_lifecycle";

	fn run(
		self,
		cx: &rpc::MutationCx,
	) -> impl Future<Output = rpc::Result<SolanaLifecycleTarget>> + Send {
		start_solana_lifecycle(cx, self)
	}
}

async fn start_solana_lifecycle(
	cx: &rpc::MutationCx,
	args: StartSolanaLifecycle,
) -> rpc::Result<SolanaLifecycleTarget> {
	let access = authorize::organization(
		cx.tx(),
		cx.context(),
		&args.organization,
		Permission::ManageCryptoBilling,
	)
	.await?;
	let services = services(cx.context())?;
	if services.shipping().solana_payments.is_none() {
		return Err(unavailable());
	}
	let organization_id = access.organization.id;
	let billing_account = account(cx.tx(), organization_id)
		.await?
		.filter(|row| provider_of(row) == Some(BillingProvider::Solana))
		.ok_or_else(|| {
			rpc::Error::conflict(format!(
				"no_solana_subscription: `{}` has no Solana subscription",
				access.organization.slug
			))
		})?;
	let subscriber_text = billing_account
		.solana_subscriber
		.as_deref()
		.ok_or_else(|| {
			rpc::Error::conflict(format!(
				"no_solana_subscription: `{}` has no Solana subscriber attached",
				access.organization.slug
			))
		})?;
	let plan_pda_text = billing_account.solana_plan_pda.as_deref().ok_or_else(|| {
		rpc::Error::conflict(format!(
			"no_solana_subscription: `{}` has no Solana plan PDA attached",
			access.organization.slug
		))
	})?;
	let subscriber = SolanaAddress::parse(subscriber_text)
		.map_err(|_| rpc::Error::server("stored Solana subscriber address is malformed"))?;
	let plan_pda = SolanaAddress::parse(plan_pda_text)
		.map_err(|_| rpc::Error::server("stored Solana plan PDA is malformed"))?;

	pace(cx.tx(), services, organization_id).await?;
	let action = match args.kind {
		SolanaLifecycleKind::Cancel => "billing.solana_cancel_prepare",
		SolanaLifecycleKind::Resume => "billing.solana_resume_prepare",
	};
	audit::record(
		cx.tx(),
		&Actor::from(&access.caller),
		action,
		Some(organization_id),
		None,
		billing_account.solana_delegation_pda.clone(),
		&client(cx.context()),
	)
	.await?;

	Ok(SolanaLifecycleTarget {
		subscriber,
		plan_pda,
	})
}

pub(crate) async fn solana_subscription_cancel_prepare(
	cx: &rpc::ActionCx,
	organization: String,
) -> rpc::Result<PreparedSolanaAction> {
	let services = services(cx.context())?;
	let target = cx
		.mutate(StartSolanaLifecycle {
			organization,
			kind: SolanaLifecycleKind::Cancel,
		})
		.await?;
	let Some(config) = &services.shipping().solana_payments else {
		return Err(unavailable());
	};
	solana_payments::prepare_cancel(config, &target.subscriber, &target.plan_pda)
		.await
		.map_err(map_solana_error)
}

pub(crate) async fn solana_subscription_resume_prepare(
	cx: &rpc::ActionCx,
	organization: String,
) -> rpc::Result<PreparedSolanaAction> {
	let services = services(cx.context())?;
	let target = cx
		.mutate(StartSolanaLifecycle {
			organization,
			kind: SolanaLifecycleKind::Resume,
		})
		.await?;
	let Some(config) = &services.shipping().solana_payments else {
		return Err(unavailable());
	};
	solana_payments::prepare_resume(
		config,
		&target.subscriber,
		&target.plan_pda,
		leptoskit_db::now(),
	)
	.await
	.map_err(map_solana_error)
}

async fn sweep_solana(services: &Services, config: &SolanaPaymentsConfig) -> rpc::Result<u32> {
	// A different mint derives a different authority account for the same
	// subscriber.
	let mint = config.mint.to_string();
	let accounts = BillingAccount::query()
		.filter(|row| {
			row.provider.eq(BillingProvider::Solana.code())
				& row.solana_mint.eq(mint.as_str())
				& row.solana_subscriber.is_not_null()
				& row.solana_plan_pda.is_not_null()
				& (row.status.eq(SubscriptionStatus::Trialing.code())
					| row.status.eq(SubscriptionStatus::Active.code())
					| row.status.eq(SubscriptionStatus::PastDue.code()))
		})
		.order_by(|row| row.updated_at.asc())
		.limit(SOLANA_SYNC_BATCH)
		.all(services.db())
		.await?;
	if accounts.is_empty() {
		return Ok(0);
	}

	let mut delegations = Vec::with_capacity(accounts.len());
	for row in &accounts {
		let (Some(subscriber_text), Some(plan_text)) = (
			row.solana_subscriber.as_deref(),
			row.solana_plan_pda.as_deref(),
		) else {
			continue;
		};
		let (Ok(subscriber), Ok(plan_pda)) = (
			SolanaAddress::parse(subscriber_text),
			SolanaAddress::parse(plan_text),
		) else {
			continue;
		};
		delegations.push((row.organization_id.uuid(), subscriber, plan_pda));
	}
	if delegations.is_empty() {
		return Ok(0);
	}

	let synced =
		match solana_payments::sync_subscriptions_batch(config, &delegations, leptoskit_db::now())
			.await
		{
			Ok(items) => items,
			Err(error) => {
				eprintln!("leptoskit-cloud: Solana subscription batch sync skipped: {error}");
				return Ok(0);
			}
		};

	let mut checked = 0_u32;
	let mut woke = false;
	for item in synced {
		if apply_synced_solana(services, config, item).await? {
			woke = true;
		}
		checked += 1;
	}
	if woke {
		jobs::wake(services);
	}
	Ok(checked)
}

pub(crate) async fn apply_synced_solana(
	services: &Services,
	config: &SolanaPaymentsConfig,
	synced: SyncedSolanaSubscription,
) -> rpc::Result<bool> {
	let organization_id = Id::<Organization>::from_uuid(synced.organization_id);
	let expected_pda = synced.subscription_pda.to_string();
	let owned = (services.clone(), config.clone(), expected_pda);

	jobs::serializable(services.db(), move |tx| {
		let (services, config, expected_pda) = owned.clone();
		Box::pin(async move {
			let Some(mut billing_account) = account(tx, organization_id).await? else {
				return Ok(false);
			};
			if provider_of(&billing_account) != Some(BillingProvider::Solana)
				|| billing_account.solana_mint.as_deref() != Some(config.mint.to_string().as_str())
				|| billing_account.solana_delegation_pda.as_deref() != Some(expected_pda.as_str())
			{
				return Ok(false);
			}

			billing_account.status = Some(synced.status.code().to_owned());
			if synced.period_end.is_some() {
				billing_account.period_end = synced.period_end;
			}
			billing_account.cancel_at_period_end = Some(synced.cancel_at_period_end);

			if !synced.status.is_over() {
				// The plan the delegation pays for is the one the
				// subscription is on: one written by an earlier release, or
				// one that disagrees for any reason, is put right here.
				let paid_for = config
					.plan_slug_for_pda(&synced.plan_pda)
					.map(str::to_owned);
				if paid_for.is_none() || paid_for == billing_account.subscribed_plan {
					billing_account.save(tx).await?;
					return Ok(false);
				}

				billing_account.subscribed_plan = paid_for;
				billing_account.save(tx).await?;
				let mut organization = Org::one(tx, organization_id).await?;
				let Some(from) = plans::settle(tx, &mut organization).await? else {
					return Ok(false);
				};
				audit::record_provider(
					tx,
					"billing.solana_plan_changed",
					organization_id,
					Some(format!("{from} to {}", organization.plan)),
				)
				.await?;
				return plans::moved(tx, &services, &organization).await;
			}

			billing_account.subscribed_plan = None;
			billing_account.save(tx).await?;
			let mut organization = Org::one(tx, organization_id).await?;
			// A grant that hasn't ended keeps the organisation on its plan.
			let Some(from) = plans::settle(tx, &mut organization).await? else {
				return Ok(false);
			};

			let change = format!("{from} to {}", organization.plan);
			clamp_cap_to_plan(
				tx,
				&services,
				false,
				&mut billing_account,
				&organization.plan,
			)
			.await?;
			audit::record_provider(
				tx,
				"billing.solana_plan_changed",
				organization_id,
				Some(change),
			)
			.await?;
			let suspended =
				super::billing::suspend_for_plan_downgrade(tx, &services, &organization).await?;
			Ok(suspended > 0)
		})
	})
	.await
}

#[cfg(test)]
mod tests {
	use serde_json::json;

	use super::*;

	fn event(kind: &str, object: serde_json::Value) -> Event {
		Event {
			id: "evt_1".to_owned(),
			kind: kind.to_owned(),
			livemode: false,
			object,
		}
	}

	#[test]
	fn an_event_is_only_a_reason_to_ask() {
		let follow = |id: &str| Reason::Subscription(id.to_owned());
		assert_eq!(
			reason(&event(
				"customer.subscription.deleted",
				json!({ "id": "sub_1", "status": "active" })
			)),
			follow("sub_1")
		);
		assert_eq!(
			reason(&event(
				"checkout.session.completed",
				json!({ "id": "cs_1", "subscription": "sub_2" })
			)),
			follow("sub_2")
		);
		// A checkout that wasn't for a subscription is nothing here.
		assert_eq!(
			reason(&event(
				"checkout.session.completed",
				json!({ "id": "cs_1", "subscription": null })
			)),
			Reason::Nothing
		);
		assert_eq!(
			reason(&event(
				"invoice.payment_failed",
				json!({ "parent": { "subscription_details": { "subscription": "sub_3" } } })
			)),
			follow("sub_3")
		);
		assert_eq!(
			reason(&event("invoice.paid", json!({ "subscription": "sub_4" }))),
			follow("sub_4")
		);
		assert_eq!(
			reason(&event(
				"charge.dispute.created",
				json!({ "id": "dp_1", "charge": "ch_1" })
			)),
			Reason::Risk {
				action: "billing.dispute",
				charge: Some("ch_1".to_owned()),
			}
		);
		// Whose a refunded charge was is asked, not read from the event.
		assert_eq!(
			reason(&event(
				"charge.refunded",
				json!({ "id": "ch_1", "customer": "cus_someone_elses" })
			)),
			Reason::Risk {
				action: "billing.refund",
				charge: Some("ch_1".to_owned()),
			}
		);
		assert_eq!(
			reason(&event("customer.created", json!({ "id": "cus_1" }))),
			Reason::Nothing
		);
		// An ID that isn't one is never asked about.
		assert_eq!(
			reason(&event(
				"customer.subscription.updated",
				json!({ "id": "../v1/customers" })
			)),
			Reason::Nothing
		);
	}

	fn utc(
		year: i32,
		month: u32,
		day: u32,
		hour: u32,
		min: u32,
		sec: u32,
	) -> leptoskit_db::Timestamp {
		use chrono::TimeZone as _;
		chrono::Utc
			.with_ymd_and_hms(year, month, day, hour, min, sec)
			.single()
			.expect("valid timestamp")
	}

	#[test]
	fn period_event_timestamp_clamps_closed_months_including_leap_years() {
		let in_nov = utc(2026, 11, 15, 12, 30, 0);
		assert_eq!(period_event_timestamp("2026-11", in_nov), in_nov);

		let in_dec = utc(2026, 12, 1, 0, 5, 0);
		assert_eq!(
			period_event_timestamp("2026-11", in_dec),
			utc(2026, 11, 30, 23, 59, 59)
		);

		let in_jan = utc(2027, 1, 1, 0, 1, 0);
		assert_eq!(
			period_event_timestamp("2026-12", in_jan),
			utc(2026, 12, 31, 23, 59, 59)
		);

		assert_eq!(
			period_event_timestamp("2027-02", utc(2027, 3, 1, 0, 0, 1)),
			utc(2027, 2, 28, 23, 59, 59)
		);
		assert_eq!(
			period_event_timestamp("2028-02", utc(2028, 3, 1, 0, 0, 1)),
			utc(2028, 2, 29, 23, 59, 59)
		);
	}

	#[derive(Clone, Debug, PartialEq, Eq)]
	struct CapturedEvent {
		identifier: String,
		value: u64,
		timestamp: leptoskit_db::Timestamp,
	}

	#[derive(Debug, Default)]
	struct FlakyState {
		down: bool,
		drop_next_ack: bool,
		subscriptions: HashMap<String, Subscription>,
		received: Vec<CapturedEvent>,
		/// Unique events accepted by Stripe (deduplicated by `identifier`).
		accepted: BTreeMap<String, u64>,
	}

	#[derive(Debug, Default)]
	struct FlakyProvider {
		state: std::sync::Mutex<FlakyState>,
	}

	impl FlakyProvider {
		fn set_down(&self, down: bool) {
			self.state.lock().expect("state").down = down;
		}

		fn set_drop_next_ack(&self, drop: bool) {
			self.state.lock().expect("state").drop_next_ack = drop;
		}

		fn set_subscription(&self, sub: Subscription) {
			self.state
				.lock()
				.expect("state")
				.subscriptions
				.insert(sub.id.clone(), sub);
		}

		fn received(&self) -> Vec<CapturedEvent> {
			self.state.lock().expect("state").received.clone()
		}

		fn accepted_total(&self) -> u64 {
			self.state.lock().expect("state").accepted.values().sum()
		}
	}

	impl payments::Payments for FlakyProvider {
		fn customer(&self, _: NewCustomer) -> payments::Call<'_, String> {
			Box::pin(async { Err(PaymentError::Unavailable) })
		}

		fn checkout<'a>(&'a self, _: Checkout<'a>) -> payments::Call<'a, String> {
			Box::pin(async { Err(PaymentError::Unavailable) })
		}

		fn portal<'a>(&'a self, _: &'a str, _: &'a str) -> payments::Call<'a, String> {
			Box::pin(async { Err(PaymentError::Unavailable) })
		}

		fn subscription<'a>(&'a self, id: &'a str) -> payments::Call<'a, Subscription> {
			let state = self.state.lock().expect("state");
			let res = if state.down {
				Err(PaymentError::Unavailable)
			} else {
				state
					.subscriptions
					.get(id)
					.cloned()
					.ok_or(PaymentError::NotFound)
			};
			Box::pin(async move { res })
		}

		fn charge_customer<'a>(&'a self, _: &'a str) -> payments::Call<'a, Option<String>> {
			Box::pin(async { Err(PaymentError::Unavailable) })
		}

		fn report_meter_event<'a>(&'a self, event: MeterEvent<'a>) -> payments::Call<'a, ()> {
			let mut state = self.state.lock().expect("state");
			if state.down {
				return Box::pin(async { Err(PaymentError::Unavailable) });
			}
			state.received.push(CapturedEvent {
				identifier: event.identifier.to_owned(),
				value: event.value,
				timestamp: event.timestamp,
			});
			state
				.accepted
				.entry(event.identifier.to_owned())
				.or_insert(event.value);
			if state.drop_next_ack {
				state.drop_next_ack = false;
				return Box::pin(async { Err(PaymentError::Unavailable) });
			}
			Box::pin(async { Ok(()) })
		}
	}

	fn test_services(
		db: &leptoskit_db::Db,
		store_dir: &std::path::Path,
		provider: std::sync::Arc<FlakyProvider>,
	) -> Services {
		let catalogue = crate::server::catalogue_from_json(
			r#"{
				"currency": "usd",
				"plans": [
					{ "id": "hobby", "name": "Hobby", "monthly": 0 },
					{
						"id": "pro", "name": "Pro", "monthly": 2000,
						"allowances": { "build_minutes_linux": 2 },
						"spend_cap": 5000
					},
					{
						"id": "team", "name": "Team", "monthly": 5000,
						"allowances": { "build_minutes_linux": 10 },
						"spend_cap": 20000
					}
				],
				"meters": { "build_minutes_linux": { "minor": 10 } }
			}"#,
		)
		.expect("catalogue");
		let shipping = super::super::Shipping {
			store: super::super::storage::ObjectStore::new(
				&super::super::storage::StorageConfig::Local {
					directory: store_dir.to_path_buf(),
				},
				"http://127.0.0.1:0",
			)
			.expect("local store"),
			apps_domain: "apps.example.test".to_owned(),
			registry: "registry.example.test".to_owned(),
			catalogue: Some(catalogue),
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
			payments: Some(PaymentsConfig {
				provider,
				webhook_secret: "whsec_test_secret".to_owned(),
				livemode: false,
				prices: BTreeMap::from([
					("pro".to_owned(), "price_pro".to_owned()),
					("team".to_owned(), "price_team".to_owned()),
				]),
				meter_events: BTreeMap::from([(
					"build_minutes_linux".to_owned(),
					"lk_build_minutes_linux".to_owned(),
				)]),
				automatic_tax: false,
			}),
			solana_payments: None,
			rates: super::super::RateLimits::default(),
			throttle: std::sync::Arc::default(),
			distributed_throttle: false,
			client_ip_header: None,
		};
		Services::new(
			db,
			super::super::SharedMailer::new(leptoskit_auth::Mailbox::new()),
			"http://127.0.0.1",
			super::super::DEFAULT_REGION,
			false,
			shipping,
		)
	}

	/// Issue #1158 item 1: when Stripe accepts a meter event but the response
	/// times out before `meter_exports` is written, retrying after additional
	/// usage accrues resends the exact original persisted event first and then
	/// exports only the remaining delta — never double-billing.
	#[tokio::test]
	async fn lost_acknowledgement_retries_exact_event_before_new_delta() {
		let store = tempfile::tempdir().expect("tempdir");
		let db = leptoskit_db::testing::sqlite_migrated(crate::MIGRATIONS).await;
		let provider = std::sync::Arc::new(FlakyProvider::default());
		let services = test_services(&db, store.path(), provider.clone());

		let org = super::super::organizations::made(&db, "lost-ack", "pro").await;
		provider.set_subscription(Subscription {
			id: "sub_ack".to_owned(),
			customer: "cus_ack".to_owned(),
			status: SubscriptionStatus::Active,
			price: Some("price_pro".to_owned()),
			period_end: None,
			cancel_at_period_end: false,
		});
		NewBillingAccount {
			organization_id: org.id,
			spend_cap: None,
			customer: Some("cus_ack".to_owned()),
			subscription: Some("sub_ack".to_owned()),
			status: Some(SubscriptionStatus::Active.code().to_owned()),
			period_end: None,
			cancel_at_period_end: None,
			provider: Some("stripe".to_owned()),
			solana_subscriber: None,
			solana_plan_pda: None,
			solana_delegation_pda: None,
			solana_authority_pda: None,
			solana_mint: None,
			solana_tx_signature: None,
			subscribed_plan: Some("pro".to_owned()),
		}
		.insert(&db)
		.await
		.expect("account");
		let mut usage = crate::tables::NewUsageTotal {
			organization_id: org.id,
			project_id: Id::from_uuid(Uuid::nil()),
			period: "2026-11".to_owned(),
			meter: Meter::LinuxBuildMinutes.code().to_owned(),
			quantity: 102, // 2 included -> 100 billable
		}
		.insert(&db)
		.await
		.expect("usage");

		let t1 = utc(2026, 11, 15, 12, 0, 0);
		provider.set_drop_next_ack(true);
		let exported = export_month(&services, "2026-11", t1)
			.await
			.expect("first export");
		assert_eq!(exported, 0);
		assert_eq!(provider.accepted_total(), 100);
		assert!(
			MeterExport::query()
				.filter(|row| row.organization_id.eq(org.id))
				.first(&db)
				.await
				.expect("query")
				.is_none(),
			"unconfirmed export must not advance MeterExport"
		);
		let pending = PendingMeterExport::query()
			.filter(|row| row.organization_id.eq(org.id))
			.all(&db)
			.await
			.expect("pending");
		assert_eq!(pending.len(), 1);
		assert_eq!(pending[0].delta, 100);
		assert_eq!(pending[0].target_quantity, 100);

		// 10 more billable units arrive before the retry sweep.
		usage.quantity = 112;
		usage.save(&db).await.expect("update usage");

		let t2 = utc(2026, 11, 16, 12, 0, 0);
		let exported = export_month(&services, "2026-11", t2)
			.await
			.expect("retry export");
		assert_eq!(exported, 2);

		let received = provider.received();
		assert_eq!(received.len(), 3, "{received:?}");
		// Attempt 1 and retry attempt 2 carry the EXACT same identifier, value,
		// and timestamp so Stripe deduplicates them.
		assert_eq!(received[0], received[1]);
		assert_eq!(received[1].value, 100);
		assert_eq!(received[1].timestamp, t1);
		// Attempt 3 sends only the remaining delta (10 units) under `:110`.
		assert_eq!(received[2].value, 10);
		assert_eq!(
			received[2].identifier,
			format!("lk:{}:2026-11:build_minutes_linux:110", org.id.uuid())
		);
		assert_eq!(received[2].timestamp, t2);
		assert_eq!(
			provider.accepted_total(),
			110,
			"deduplicated Stripe total must equal 110, never 210"
		);

		let ledger = MeterExport::query()
			.filter(|row| row.organization_id.eq(org.id))
			.one(&db)
			.await
			.expect("ledger");
		assert_eq!(ledger.exported_quantity, 110);
		assert!(
			PendingMeterExport::query()
				.filter(|row| row.organization_id.eq(org.id))
				.all(&db)
				.await
				.expect("pending")
				.is_empty()
		);
		assert!(
			PendingExportPeriod::query()
				.filter(|row| row.organization_id.eq(org.id))
				.all(&db)
				.await
				.expect("periods")
				.is_empty()
		);
	}

	/// Issue #1158 items 2 & 3: a failed start-up reconcile persists a DB hold
	/// that a standby leader honours across process boundaries and across UTC
	/// midnight at month's end; once the provider recovers, the prior month is
	/// exported on the reconciled plan with its timestamp clamped inside that
	/// closed month.
	#[tokio::test]
	async fn reconcile_hold_survives_leader_handoff_and_month_rollover() {
		let store = tempfile::tempdir().expect("tempdir");
		let db = leptoskit_db::testing::sqlite_migrated(crate::MIGRATIONS).await;
		let provider = std::sync::Arc::new(FlakyProvider::default());
		let leader_a = test_services(&db, store.path(), provider.clone());

		// Org has stale `subscribed_plan = "pro"` (allowance 2), while Stripe
		// actually upgraded it to `team` (allowance 10). With 15 minutes used,
		// billable is 5 on `team` (not 13 on `pro`).
		let org = super::super::organizations::made(&db, "held-rollover", "pro").await;
		provider.set_subscription(Subscription {
			id: "sub_hold".to_owned(),
			customer: "cus_hold".to_owned(),
			status: SubscriptionStatus::Active,
			price: Some("price_team".to_owned()),
			period_end: None,
			cancel_at_period_end: false,
		});
		NewBillingAccount {
			organization_id: org.id,
			spend_cap: None,
			customer: Some("cus_hold".to_owned()),
			subscription: Some("sub_hold".to_owned()),
			status: Some(SubscriptionStatus::Active.code().to_owned()),
			period_end: None,
			cancel_at_period_end: None,
			provider: Some("stripe".to_owned()),
			solana_subscriber: None,
			solana_plan_pda: None,
			solana_delegation_pda: None,
			solana_authority_pda: None,
			solana_mint: None,
			solana_tx_signature: None,
			subscribed_plan: Some("pro".to_owned()),
		}
		.insert(&db)
		.await
		.expect("account");
		crate::tables::NewUsageTotal {
			organization_id: org.id,
			project_id: Id::from_uuid(Uuid::nil()),
			period: "2026-11".to_owned(),
			meter: Meter::LinuxBuildMinutes.code().to_owned(),
			quantity: 15,
		}
		.insert(&db)
		.await
		.expect("usage");

		// Provider is unreachable when Leader A starts at 23:59 on Nov 30.
		provider.set_down(true);
		let nov_30 = utc(2026, 11, 30, 23, 59, 0);
		assert_eq!(
			export_month(&leader_a, "2026-11", nov_30)
				.await
				.expect("leader A export"),
			0
		);
		assert!(provider.received().is_empty());
		assert_eq!(
			SubscriptionReconcileHold::query()
				.filter(|row| row.subscription.eq("sub_hold"))
				.all(&db)
				.await
				.expect("holds")
				.len(),
			1
		);
		assert_eq!(
			PendingExportPeriod::query()
				.filter(|row| row.organization_id.eq(org.id) & row.period.eq("2026-11"))
				.all(&db)
				.await
				.expect("pending periods")
				.len(),
			1
		);

		// Leader handoff to a brand-new Services instance (standby) after UTC
		// midnight into December while the provider is still down.
		let leader_b = test_services(&db, store.path(), provider.clone());
		let dec_1 = utc(2026, 12, 1, 0, 5, 0);
		assert_eq!(
			export_month(&leader_b, "2026-12", dec_1)
				.await
				.expect("leader B while down"),
			0
		);
		assert!(
			provider.received().is_empty(),
			"standby leader must honour DB reconcile hold"
		);

		// Provider recovers in December: standby reconciles `sub_hold` ->
		// `team`, clears the hold, and exports November's 5 billable units with
		// a timestamp clamped inside November.
		provider.set_down(false);
		let dec_1_later = utc(2026, 12, 1, 0, 10, 0);
		assert_eq!(
			export_month(&leader_b, "2026-12", dec_1_later)
				.await
				.expect("leader B after recovery"),
			1
		);
		let received = provider.received();
		assert_eq!(received.len(), 1, "{received:?}");
		assert_eq!(
			received[0].value, 5,
			"priced on reconciled team plan, not stale pro"
		);
		assert_eq!(
			received[0].identifier,
			format!("lk:{}:2026-11:build_minutes_linux:5", org.id.uuid())
		);
		assert_eq!(
			received[0].timestamp,
			utc(2026, 11, 30, 23, 59, 59),
			"closed-month export must carry a timestamp inside 2026-11"
		);
		assert!(
			SubscriptionReconcileHold::query()
				.all(&db)
				.await
				.expect("holds cleared")
				.is_empty()
		);
		assert!(
			PendingExportPeriod::query()
				.all(&db)
				.await
				.expect("periods cleared")
				.is_empty()
		);
	}
}

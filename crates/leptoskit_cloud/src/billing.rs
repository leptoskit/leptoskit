//! What an organisation used, what it costs, and how much it may spend.
//!
//! The control plane counts usage itself, per project and calendar month
//! (UTC): the minutes its build workers held a build, and the seconds an
//! environment's replicas were ready, from its cluster worker's reports.
//! [`usage`] prices a month's counts with the operator's catalogue and the
//! organisation's plan, the same way an estimate is priced
//! ([`crate::pricing`]).
//!
//! A *spend cap* is the most a month's usage may cost beyond what the plan
//! includes. Each plan has its own in the catalogue, and an organisation
//! may set another with [`set_spend_cap`]. On a plan that costs nothing the
//! cap is always zero: nothing pays for more. The same holds for a priced
//! plan an organisation is on by grant while no subscription runs
//! ([`GrantedPlan::unbilled`]); a plan priced by agreement keeps its own
//! cap. Once the month's usage is past the cap, `deploy` answers
//! `spend_cap_reached`. Nothing is stopped or deleted.
//!
//! A plan's limits are counted when something is made: `create_project` and
//! `attach_domain` answer `quota_exceeded` at the plan's limit.
//!
//! Nothing here charges anyone: payment arrives in a later slice.

use leptoskit_db::Timestamp;
use leptoskit_rpc as rpc;
use schemars::JsonSchema;
use serde::Deserialize;
use serde::Serialize;
use uuid::Uuid;

use crate::deployments::CostLine;

/// A quantity of one meter.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MeterQuantity {
	/// The meter's code, such as `build_minutes_linux`.
	pub meter: String,
	pub quantity: u64,
}

/// How an environment the cloud stopped at its organisation's cap starts
/// again before next month: the one way the server's refusals, `lk cloud`
/// and the console all name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PastTheCap {
	/// A plan a subscription pays for: once its cap is raised.
	CapRaised,
	/// A free plan, where this cloud sells plans: once it moves to a paid
	/// one.
	PaidPlan,
	/// A paid plan given without payment (a trial, a grant), where this
	/// cloud sells plans: once a subscription pays for more.
	Subscription,
	/// Where this cloud takes no payment: once its operators grant another
	/// plan.
	OperatorsGrant,
}

impl PastTheCap {
	/// The way past the cap for a plan that's `free` or that nothing pays
	/// for (`unpaid`: free, or a paid plan given without payment), on a
	/// cloud that `sells` plans or not.
	#[must_use]
	pub const fn of(sells: bool, free: bool, unpaid: bool) -> Self {
		if !free && !unpaid {
			Self::CapRaised
		} else if !sells {
			Self::OperatorsGrant
		} else if free {
			Self::PaidPlan
		} else {
			Self::Subscription
		}
	}
}

/// An organisation at its plan's project limit, as the console and a
/// refused `create_project` both say it: "Acme Inc has 3 of the 3 projects
/// the Hobby plan allows".
#[must_use]
pub fn projects_at_limit(organization: &str, count: u64, limit: u64, plan: &str) -> String {
	let projects = if limit == 1 { "project" } else { "projects" };
	format!("{organization} has {count} of the {limit} {projects} the {plan} plan allows")
}

/// Where a sentence about making room is read: the console names its own
/// pages; the command line, and the server's refusals it prints, name
/// commands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Said {
	/// In the console.
	Console,
	/// In a terminal.
	CommandLine,
}

/// What makes room in an organisation at its plan's project limit, for
/// someone whose role there is `role`, as the console's New project and a
/// refused `create_project` both say it: deleting one, which only some
/// roles may do, or another plan, which the cloud sells (`sells`) or its
/// operators grant (an `operator` grants it). `name` and `slug` are the
/// organisation's, named in each step so no "it" reads as the project.
/// "delete a project Acme no longer needs (…), or move Acme to a plan that
/// allows more in Billing".
#[must_use]
pub fn project_room(
	name: &str,
	slug: &str,
	role: crate::access::Role,
	sells: bool,
	operator: bool,
	said: Said,
) -> String {
	use crate::access::Permission;
	use crate::access::who_may;

	let either = |permission| who_may(permission).replace(" and ", " or ");

	let delete = match (role.allows(Permission::DeleteProject), said) {
		(true, Said::Console) => {
			format!(
				"delete a project {name} no longer needs (each project's page shows the command)"
			)
		}
		(true, Said::CommandLine) => format!(
			"delete a project {name} no longer needs (`lk cloud project list --org {slug}` lists \
			 them, `lk cloud project delete <project> --confirm <project> --org {slug}` deletes one)"
		),
		(false, _) => format!(
			"ask one of its {} to delete a project {name} no longer needs",
			either(Permission::DeleteProject)
		),
	};
	let move_it = match (
		sells,
		operator,
		role.allows(Permission::ManageBilling),
		said,
	) {
		(false, true, _, Said::Console) => {
			format!("grant {name} a plan that allows more in Operator")
		}
		(false, true, _, Said::CommandLine) => format!(
			"grant {name} a plan that allows more (`lk cloud operator plan grant {slug} --plan \
			 <plan>`)"
		),
		(false, false, _, _) => {
			format!("ask this cloud's operators to grant {name} a plan that allows more")
		}
		(true, _, true, Said::Console) => {
			format!("move {name} to a plan that allows more in Billing")
		}
		(true, _, true, Said::CommandLine) => {
			format!("move {name} to a plan that allows more in the console's Billing")
		}
		(true, _, false, _) => format!(
			"ask one of its {} to move {name} to a plan that allows more",
			either(Permission::ManageBilling)
		),
	};
	format!("{delete}, or {move_it}")
}

/// An amount in minor units, as people write it, in the console, the
/// command line and the server's sentences alike: `$20.00`, `€9.12`,
/// `1,200 JPY`.
#[must_use]
pub fn money(currency: &str, minor: u64) -> String {
	let places = minor_places(currency);
	let scale = 10_u64.pow(places);
	let whole = grouped(minor / scale);
	let amount = if scale == 1 {
		whole
	} else {
		let places = places as usize;
		format!("{whole}.{:0places$}", minor % scale)
	};

	match currency.to_ascii_lowercase().as_str() {
		"usd" => format!("${amount}"),
		"eur" => format!("€{amount}"),
		"gbp" => format!("£{amount}"),
		other => format!("{amount} {}", other.to_uppercase()),
	}
}

/// How many decimal places `currency`'s minor unit has, as the payment
/// provider counts them.
#[must_use]
pub fn minor_places(currency: &str) -> u32 {
	match currency.to_ascii_lowercase().as_str() {
		"bif" | "clp" | "djf" | "gnf" | "isk" | "jpy" | "kmf" | "krw" | "mga" | "pyg" | "rwf"
		| "ugx" | "vnd" | "vuv" | "xaf" | "xof" | "xpf" => 0,
		"bhd" | "iqd" | "jod" | "kwd" | "lyd" | "omr" | "tnd" => 3,
		_ => 2,
	}
}

/// `value` with its thousands grouped: `1,140`.
#[must_use]
pub fn grouped(value: u64) -> String {
	let digits = value.to_string();
	let mut out = String::new();

	for (index, digit) in digits.chars().enumerate() {
		if index > 0 && (digits.len() - index).is_multiple_of(3) {
			out.push(',');
		}

		out.push(digit);
	}

	out
}

/// What an organisation on a plan may have at once. `None` is no limit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PlanLimits {
	/// Organisations on this plan one person may make, their own included.
	pub organizations: Option<u64>,
	pub projects: Option<u64>,
	pub custom_domains: Option<u64>,
	/// Largest process size allowed on this plan.
	#[serde(default)]
	pub max_size: Option<crate::size::Size>,
	/// Maximum replica count (`scale.max`) allowed per process on this plan.
	#[serde(default)]
	pub max_replicas: Option<u32>,
	/// Whether processes on this plan must sleep when idle.
	#[serde(default)]
	pub require_sleep: bool,
}

impl From<crate::pricing::Limits> for PlanLimits {
	fn from(limits: crate::pricing::Limits) -> Self {
		PlanLimits {
			organizations: limits.organizations,
			projects: limits.projects,
			custom_domains: limits.custom_domains,
			max_size: limits.max_size,
			max_replicas: limits.max_replicas,
			require_sleep: limits.require_sleep,
		}
	}
}

/// A plan the cloud offers.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PlanSummary {
	/// Its slug, such as `hobby`.
	pub id: String,
	pub name: String,
	/// Its monthly price in minor units, or `None` when it is priced by
	/// agreement.
	pub monthly: Option<u64>,
	/// Usage, in minor units, the monthly price already pays for.
	pub included_usage: u64,
	/// Quantities each month that cost nothing.
	pub allowances: Vec<MeterQuantity>,
	pub limits: PlanLimits,
	/// The spend cap an organisation on it has until it sets its own.
	pub spend_cap: Option<u64>,
}

/// One meter's price: `minor` minor units for every `per` units.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MeterPrice {
	pub meter: String,
	pub minor: u64,
	pub per: u64,
}

/// The plans and prices this cloud offers. Without a price catalogue there
/// are none, and nothing is priced or limited.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PlanList {
	/// The currency every amount is in, such as `usd`.
	pub currency: Option<String>,
	pub plans: Vec<PlanSummary>,
	pub prices: Vec<MeterPrice>,
	/// Whether this cloud takes payment for a plan, by card or on chain,
	/// so a paid plan is one an organisation can choose; without it, only
	/// the cloud's operators grant one.
	#[serde(default, skip_serializing_if = "std::ops::Not::not")]
	pub sells: bool,
}

/// What one project used in a month.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectUsage {
	pub project: Uuid,
	/// The project's slug, while it exists.
	pub slug: Option<String>,
	pub quantities: Vec<MeterQuantity>,
}

/// A month's usage, priced.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct UsageBill {
	pub currency: String,
	/// The plan charge in force for this period: from recorded payment
	/// collections when present for a closed period, else the monthly price of
	/// the plan a running subscription pays for (which can differ from the
	/// report's `plan` while a grant lasts), zero while a grant lasts and
	/// nothing pays, or `None` when the plan is priced by agreement.
	pub plan_price: Option<u64>,
	pub lines: Vec<CostLine>,
	/// The lines' amounts added up.
	pub usage: u64,
	/// The part of `usage` the plan's price already pays for.
	pub included: u64,
	/// Billed total for the period: `plan_price` plus billed overage.
	///
	/// When payment rails are configured, this includes `recorded_overage`
	/// (including overage exported or collected earlier in the month before a
	/// grant arrived) and does not bill unbillable usage such as `hobby` past
	/// its zero cap, grant-waived months, or subscriptions with overages
	/// disabled. When [`Self::estimated`] is true, part or all of the total is
	/// recomputed from current plan pricing rather than read solely from
	/// recorded receipts.
	pub total: u64,
	/// Usage beyond what the plan includes: what the spend cap limits.
	pub over: u64,
	/// Overage already recorded for this period by the payment rails (Stripe
	/// metered exports priced with the catalogue, plus recorded Solana
	/// collections), in minor units.
	#[serde(default)]
	pub recorded_overage: u64,
	/// Whether `plan_price` or `total` includes a recomputed estimate rather
	/// than coming solely from recorded charges (for example: a past period
	/// priced with today's plan, unexported current-month metered overage, or a
	/// control plane with no payment rail configured).
	#[serde(default)]
	pub estimated: bool,
	/// The spend cap in force, or `None` when there is none.
	pub spend_cap: Option<u64>,
	/// Whether the organisation set that cap itself.
	pub own_spend_cap: bool,
	/// Whether `over` has reached the cap, so `deploy` is refused. On a plan
	/// that costs nothing, any usage in `unpriced` reaches it too.
	pub cap_reached: bool,
	/// The meters with usage beyond the plan's allowance that the catalogue
	/// has no price for: they are in `lines` at no cost.
	pub unpriced: Vec<String>,
}

/// What a month's usage costs, or why nothing can say.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum UsageCost {
	Bill(UsageBill),
	/// The control plane has no price catalogue, or the catalogue doesn't
	/// have the organisation's plan.
	Unpriced {
		reason: String,
	},
}

/// What an organisation used in one calendar month (UTC).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct UsageReport {
	/// The month, as `2026-11`.
	pub period: String,
	/// The plan the organisation is on now.
	pub plan: String,
	/// Every project's usage added up, per meter.
	pub quantities: Vec<MeterQuantity>,
	pub cost: UsageCost,
	/// By project, largest first is not promised: by the project's ID.
	pub projects: Vec<ProjectUsage>,
}

/// An organisation's spend cap, after a change.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SpendCap {
	/// The cap in force, in minor units, or `None` when there is none.
	pub cap: Option<u64>,
	/// Whether the organisation set it, rather than its plan.
	pub own: bool,
}

/// Where a subscription stands, in the payment provider's words.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SubscriptionStatus {
	/// Its first payment hasn't gone through yet.
	Incomplete,
	/// Its first payment never went through, and it is over.
	IncompleteExpired,
	Trialing,
	Active,
	/// A payment failed, and the provider is trying again.
	PastDue,
	Canceled,
	/// Payments failed until the provider stopped trying.
	Unpaid,
	Paused,
	/// A status this build doesn't know.
	Unknown,
}

impl SubscriptionStatus {
	/// The status the provider writes as `text`.
	#[must_use]
	pub fn parse(text: &str) -> Self {
		match text {
			"incomplete" => Self::Incomplete,
			"incomplete_expired" => Self::IncompleteExpired,
			"trialing" => Self::Trialing,
			"active" => Self::Active,
			"past_due" => Self::PastDue,
			"canceled" => Self::Canceled,
			"unpaid" => Self::Unpaid,
			"paused" => Self::Paused,
			_ => Self::Unknown,
		}
	}

	/// How the provider writes it.
	#[must_use]
	pub const fn code(self) -> &'static str {
		match self {
			Self::Incomplete => "incomplete",
			Self::IncompleteExpired => "incomplete_expired",
			Self::Trialing => "trialing",
			Self::Active => "active",
			Self::PastDue => "past_due",
			Self::Canceled => "canceled",
			Self::Unpaid => "unpaid",
			Self::Paused => "paused",
			Self::Unknown => "unknown",
		}
	}

	/// Whether the organisation has the plan it subscribed to: while the
	/// subscription runs, a failed payment being retried included.
	#[must_use]
	pub const fn keeps_plan(self) -> bool {
		matches!(self, Self::Trialing | Self::Active | Self::PastDue)
	}

	/// Whether the subscription is over, so the organisation is back on
	/// the plan everyone starts on.
	#[must_use]
	pub const fn is_over(self) -> bool {
		matches!(
			self,
			Self::IncompleteExpired | Self::Canceled | Self::Unpaid | Self::Paused
		)
	}
}

/// Which payment rail backs an organisation's subscription.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BillingProvider {
	/// Stripe recurring billing.
	Stripe,
	/// On-chain Solana Subscriptions (`pina-rs/solana_kit` SPL token
	/// delegation).
	Solana,
}

impl BillingProvider {
	/// Parses the wire or database spelling of a billing provider.
	#[must_use]
	pub fn parse(value: &str) -> Option<Self> {
		match value {
			"stripe" => Some(Self::Stripe),
			"solana" => Some(Self::Solana),
			_ => None,
		}
	}

	/// The canonical database and wire spelling.
	#[must_use]
	pub const fn code(self) -> &'static str {
		match self {
			Self::Stripe => "stripe",
			Self::Solana => "solana",
		}
	}
}

/// A paid cloud plan available through on-chain Solana Subscriptions.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SolanaPlanInfo {
	/// Cloud plan slug (for example `"pro"`).
	pub plan: String,
	/// Base58 on-chain `Plan` PDA.
	pub plan_pda: String,
	/// Numeric on-chain `plan_id`.
	pub plan_id: u64,
	/// Base58 SPL token mint (for example USDC).
	pub mint: String,
	/// Recurring charge in mint base units.
	pub amount: u64,
	/// Billing cadence in hours.
	pub period_hours: u64,
}

/// On-chain Solana Subscriptions metadata attached to an organisation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SolanaSubscriptionInfo {
	/// Cluster label such as `"mainnet-beta"`, `"devnet"`, or `"localnet"`.
	pub cluster: String,
	/// Base58 Subscriptions program ID.
	pub program_id: String,
	/// Base58 subscriber wallet address.
	pub subscriber: String,
	/// Base58 on-chain `Plan` PDA.
	pub plan_pda: String,
	/// Base58 on-chain `SubscriptionDelegation` PDA.
	pub delegation_pda: String,
	/// Base58 on-chain `SubscriptionAuthority` PDA.
	pub authority_pda: String,
	/// Base58 SPL token mint.
	pub mint: String,
	/// Optional last verified transaction signature.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub tx_signature: Option<String>,
}

/// An organisation's plan and the subscription that pays for it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SubscriptionSummary {
	/// The plan the organisation is on now.
	pub plan: String,
	/// Whether this cloud takes payment at all (through Stripe).
	pub payments: bool,
	/// The plans `checkout` can start a Stripe subscription to.
	pub sold: Vec<String>,
	/// The subscription's status, or `None` when there has never been one.
	pub status: Option<SubscriptionStatus>,
	/// When what the subscription has paid for ends.
	pub period_end: Option<Timestamp>,
	/// Whether the subscription ends then instead of renewing.
	pub cancel_at_period_end: bool,
	/// Which payment provider backs the subscription, if any.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub provider: Option<BillingProvider>,
	/// Whether this cloud accepts on-chain Solana Subscriptions.
	#[serde(default, skip_serializing_if = "std::ops::Not::not")]
	pub solana_payments: bool,
	/// The paid plans configured for on-chain Solana Subscriptions.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub solana_sold: Vec<SolanaPlanInfo>,
	/// Attached Solana Subscriptions metadata, when backed by Solana.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub solana: Option<SolanaSubscriptionInfo>,
	/// The plan granted without payment, while a grant lasts. It decides
	/// `plan` above any subscription.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub grant: Option<GrantedPlan>,
}

/// A plan an organisation is on without payment: granted by an operator,
/// carried by the invite its owner redeemed, or the trial a new personal
/// organisation starts with. Not a provider's trial, which is
/// [`SubscriptionStatus::Trialing`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GrantedPlan {
	/// The plan, such as `pro`.
	pub plan: String,
	/// When the grant ends, or `None` when it runs until revoked.
	pub expires_at: Option<Timestamp>,
	/// Whether it is the trial every new personal organisation gets.
	pub trial: bool,
	/// Whether usage beyond what the plan includes stops at the plan's
	/// allowance: nothing pays for more while no subscription runs. A plan
	/// priced by agreement keeps the catalogue's own cap.
	pub unbilled: bool,
}

/// A page at the payment provider, to send the person to. It works once,
/// and for a short while.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BillingLink {
	pub url: String,
}

/// The plans and prices this cloud offers.
///
/// # Errors
///
/// `Unauthorized` when nobody is signed in.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "billing")]
#[rpc::query]
pub async fn plans(cx: &rpc::QueryCx) -> rpc::Result<PlanList> {
	crate::server::billing::plans(cx).await
}

/// What `organization` used in `period`, a month as `2026-11`, or in this
/// month without one. Cap usage stays in `over`, recorded charges come from
/// exported meter events and Solana collection receipts (`recorded_overage`),
/// and anything recomputed from current plan pricing is marked `estimated`.
///
/// # Errors
///
/// `Invalid` (`invalid_period`) for a period that isn't a month.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "billing")]
#[rpc::query]
pub async fn usage(
	cx: &rpc::QueryCx,
	organization: String,
	period: Option<String>,
) -> rpc::Result<UsageReport> {
	crate::server::billing::usage(cx, &organization, period.as_deref()).await
}

/// What a month of `config`'s `[cloud]` table is expected to cost, before
/// anything is deployed: every environment the table has, on `plan`, or on
/// the plan `organization` is on without one. It is an estimate from what
/// the table says and a few stated assumptions, never a bill.
///
/// # Errors
///
/// `Invalid` (`invalid_config`) for a table that doesn't resolve,
/// `NotFound` (`plan_not_found`) for a plan this cloud doesn't have, and
/// `Conflict` (`unpriced`) when this cloud has no prices.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "billing")]
#[rpc::query]
pub async fn estimate(
	cx: &rpc::QueryCx,
	organization: String,
	config: crate::deployments::DeployConfig,
	#[serde(default)] plan: Option<String>,
) -> rpc::Result<crate::deployments::CostEstimate> {
	crate::server::billing::estimate(cx, &organization, &config, plan.as_deref()).await
}

/// Sets the most a month's usage may cost `organization` beyond what its
/// plan includes, in minor units; `None` goes back to the plan's own cap.
/// Owners and billing members only, and never a token.
///
/// # Errors
///
/// `Conflict` (`unpriced`) when the control plane has no price for the
/// organisation's plan, so a cap would limit nothing; `Forbidden`
/// (`payment_required`) for a cap above zero on a plan that costs nothing.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "billing")]
#[rpc::mutation]
pub async fn set_spend_cap(
	cx: &rpc::MutationCx,
	organization: String,
	cap: Option<u64>,
) -> rpc::Result<SpendCap> {
	crate::server::billing::set_spend_cap(cx, &organization, cap).await
}

/// `organization`'s plan and the subscription that pays for it.
///
/// # Errors
///
/// `NotFound` (`organization_not_found`) for an organisation the caller
/// isn't in.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "billing")]
#[rpc::query]
pub async fn subscription(
	cx: &rpc::QueryCx,
	organization: String,
) -> rpc::Result<SubscriptionSummary> {
	crate::server::subscriptions::subscription(cx, &organization).await
}

/// A page at the payment provider where `organization` subscribes to
/// `plan`. The plan changes when the provider says the subscription has
/// started, not when the page is left. Owners and billing members only,
/// and never a token.
///
/// # Errors
///
/// `Conflict` (`payments_unavailable`) when this cloud takes no payment or
/// the provider can't be reached, (`plan_not_sold`) for a plan with no
/// price at the provider, and (`already_subscribed`) while a subscription
/// runs, which `portal` changes; `NotFound` (`plan_not_found`) for a plan
/// the catalogue doesn't have.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "billing")]
#[rpc::action]
pub async fn checkout(
	cx: &rpc::ActionCx,
	organization: String,
	plan: String,
) -> rpc::Result<BillingLink> {
	crate::server::subscriptions::checkout(cx, organization, plan).await
}

/// A page at the payment provider where `organization` changes or cancels
/// its subscription, changes how it pays, and reads its invoices. Owners
/// and billing members only, and never a token.
///
/// # Errors
///
/// `Conflict` (`payments_unavailable`) when this cloud takes no payment or
/// the provider can't be reached, and (`no_customer`) before the
/// organisation has ever started a checkout.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "billing")]
#[rpc::action]
pub async fn portal(cx: &rpc::ActionCx, organization: String) -> rpc::Result<BillingLink> {
	crate::server::subscriptions::portal(cx, organization).await
}

/// Prepares the ordered Solana transaction instructions for `subscriber` to
/// subscribe `organization` to `plan` on chain (idempotent ATA creation and
/// `InitSubscriptionAuthority` when needed, followed by `Subscribe`).
///
/// Owners, billing members, and API tokens with the `billing` scope minted by
/// an owner or billing member may call this, enabling autonomous agent
/// self-funding.
///
/// # Errors
///
/// `Conflict` (`payments_unavailable`, `plan_not_sold`, `already_subscribed`,
/// `solana_subscription_already_bound`), `Invalid` (`invalid_solana_address`),
/// or `NotFound` (`plan_not_found`).
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "billing")]
#[rpc::action]
pub async fn solana_subscription_prepare(
	cx: &rpc::ActionCx,
	organization: String,
	plan: String,
	subscriber: String,
	#[serde(default)] payer: Option<String>,
) -> rpc::Result<crate::solana::PreparedSolanaSubscription> {
	crate::server::subscriptions::solana_subscription_prepare(
		cx,
		organization,
		plan,
		subscriber,
		payer,
	)
	.await
}

/// Verifies an on-chain Solana Subscriptions delegation for `subscriber` on
/// `plan` directly over Solana JSON-RPC and upgrades `organization` to `plan`.
///
/// # Errors
///
/// `Conflict` (`payments_unavailable`, `plan_not_sold`, `already_subscribed`,
/// `solana_subscription_already_bound`, `solana_subscription_not_found`,
/// `solana_subscription_expired`, `solana_token_not_approved`,
/// `solana_subscription_invalid`), `Invalid` (`invalid_solana_address`,
/// `invalid_tx_signature`), or `NotFound` (`plan_not_found`).
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "billing")]
#[rpc::action]
pub async fn solana_subscription_verify(
	cx: &rpc::ActionCx,
	organization: String,
	plan: String,
	subscriber: String,
	#[serde(default)] tx_signature: Option<String>,
) -> rpc::Result<SubscriptionSummary> {
	Box::pin(crate::server::subscriptions::solana_subscription_verify(
		cx,
		organization,
		plan,
		subscriber,
		tx_signature,
	))
	.await
}

/// Prepares a Solana `CancelSubscription` instruction for `organization`'s
/// attached Solana subscription so it stops renewing at the end of the
/// current period.
///
/// # Errors
///
/// `Conflict` (`payments_unavailable`, `no_solana_subscription`,
/// `already_cancelled`, `solana_subscription_not_found`).
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "billing")]
#[rpc::action]
pub async fn solana_subscription_cancel_prepare(
	cx: &rpc::ActionCx,
	organization: String,
) -> rpc::Result<crate::solana::PreparedSolanaAction> {
	crate::server::subscriptions::solana_subscription_cancel_prepare(cx, organization).await
}

/// Prepares a Solana `ResumeSubscription` instruction for `organization`'s
/// cancelled-at-period-end Solana subscription using its live on-chain
/// `expires_at_ts`.
///
/// # Errors
///
/// `Conflict` (`payments_unavailable`, `no_solana_subscription`,
/// `not_cancelled`, `solana_subscription_expired`,
/// `solana_subscription_not_found`).
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "billing")]
#[rpc::action]
pub async fn solana_subscription_resume_prepare(
	cx: &rpc::ActionCx,
	organization: String,
) -> rpc::Result<crate::solana::PreparedSolanaAction> {
	crate::server::subscriptions::solana_subscription_resume_prepare(cx, organization).await
}

//! Default price catalogue and unit-economics cost model for `LeptosKit` Cloud.
//!
//! This module stays strictly decoupled from `leptoskit_cloud` (matching the
//! one-way crate boundary): it emits JSON matching `leptoskit_cloud`'s
//! `Catalogue` schema so operators can generate a ready-to-run catalogue with
//! `leptoskit-cloud-platform catalogue` and inspect unit economics across scale
//! tiers with `leptoskit-cloud-platform cost-model`.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use serde::Deserialize;
use serde::Serialize;

/// Every meter code recognised by `leptoskit_cloud::pricing::Meter`.
pub const ALL_METERS: [&str; 15] = [
	"compute_seconds_xs",
	"compute_seconds_s",
	"compute_seconds_m",
	"compute_seconds_l",
	"compute_seconds_xl",
	"database_hours_s",
	"database_hours_m",
	"database_hours_l",
	"database_storage_mb_months",
	"object_storage_mb_months",
	"egress_mb",
	"build_minutes_linux",
	"build_minutes_macos",
	"custom_hostname_months",
	"notification_pushes",
];

/// Rational price in currency minor units (`minor` per `per` units of a meter).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DefaultUnitPrice {
	/// Currency minor units (cents for `usd`).
	pub minor: u64,
	/// Meter units paid for by `minor`.
	pub per: u64,
}

/// Resource and scale ceilings for a plan.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DefaultLimits {
	#[serde(skip_serializing_if = "Option::is_none")]
	pub organizations: Option<u64>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub projects: Option<u64>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub custom_domains: Option<u64>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub max_size: Option<String>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub max_replicas: Option<u32>,
	pub require_sleep: bool,
}

/// One plan entry matching `leptoskit_cloud::pricing::Plan`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DefaultPlan {
	pub id: String,
	pub name: String,
	pub monthly: Option<u64>,
	pub included_usage: u64,
	pub allowances: BTreeMap<String, u64>,
	pub limits: DefaultLimits,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub spend_cap: Option<u64>,
}

/// Complete default price catalogue matching
/// `leptoskit_cloud::pricing::Catalogue`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DefaultCatalogue {
	pub currency: String,
	pub starting_plan: String,
	pub plans: Vec<DefaultPlan>,
	pub meters: BTreeMap<String, DefaultUnitPrice>,
}

/// The deployment defaults, shared by the CLI, manifests and cost model.
#[must_use]
pub fn default_catalogue() -> DefaultCatalogue {
	serde_json::from_str(include_str!("catalogue.json")).expect("valid bundled catalogue")
}

/// Serialises [`default_catalogue`] to pretty-printed JSON suitable for
/// `LEPTOSKIT_CLOUD_PRICE_CATALOGUE`.
#[must_use]
pub fn default_catalogue_json() -> String {
	serde_json::to_string_pretty(&default_catalogue())
		.expect("default catalogue always serializes to JSON")
}

/// Reference operational scale tiers for the unit-economics cost model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScaleTier {
	/// 10 apps on a single Hetzner bare-metal node.
	Launch,
	/// 1,000 concurrent users (~250 active deployments) on an HA topology.
	Growth,
	/// 100,000 concurrent users (~25,000 deployments) across multiple regions.
	Scale,
	/// 1,000,000 deployments (~2.5M concurrent users) on a global sharded
	/// fleet.
	Hyperscale,
}

impl ScaleTier {
	/// Every modeled scale tier, smallest to largest.
	pub const ALL: [Self; 4] = [Self::Launch, Self::Growth, Self::Scale, Self::Hyperscale];

	/// Human-readable label for tables and reports.
	#[must_use]
	pub const fn label(self) -> &'static str {
		match self {
			Self::Launch => "Launch (10 apps)",
			Self::Growth => "Growth (1,000 concurrent users)",
			Self::Scale => "Scale (100,000 concurrent users)",
			Self::Hyperscale => "Hyperscale (1,000,000 deployments)",
		}
	}
}

/// One infrastructure bill-of-materials line item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BomItem {
	pub item: String,
	pub quantity: u32,
	/// Monthly cost per unit, in USD cents.
	pub unit_monthly_cents: u64,
	/// `quantity * unit_monthly_cents`, in USD cents.
	pub total_monthly_cents: u64,
}

impl BomItem {
	fn new(item: &str, quantity: u32, unit_monthly_cents: u64) -> Self {
		Self {
			item: item.to_owned(),
			quantity,
			unit_monthly_cents,
			total_monthly_cents: u64::from(quantity).saturating_mul(unit_monthly_cents),
		}
	}
}

/// Monthly infrastructure BOM and unit-economics projection for one scale tier.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CostModel {
	pub tier: ScaleTier,
	pub label: String,
	pub active_deployments: u64,
	pub concurrent_users: u64,
	pub paid_pro_orgs: u64,
	pub paid_team_orgs: u64,
	pub bom: Vec<BomItem>,
	/// Total monthly infrastructure spend in USD cents.
	pub monthly_infra_cents: u64,
	/// Estimated monthly gross revenue (subscriptions + metered overage) in USD
	/// cents.
	pub monthly_revenue_cents: u64,
	/// `monthly_revenue_cents - monthly_infra_cents` in USD cents.
	pub monthly_gross_profit_cents: i64,
	/// Gross margin percentage (`0.0..=100.0`, rounded to 1 decimal place).
	pub gross_margin_percent: f64,
}

/// Computes the monthly infrastructure BOM, estimated revenue, gross profit,
/// and gross margin for `scale`.
#[must_use]
pub fn cost_model(scale: ScaleTier) -> CostModel {
	let (
		active_deployments,
		concurrent_users,
		paid_pro_orgs,
		paid_team_orgs,
		overage_cents,
		bom,
	): (u64, u64, u64, u64, u64, Vec<BomItem>) = match scale {
		ScaleTier::Launch => {
			(
				10,
				50,
				5,
				1,
				2_000, // $20/mo metered overage
				vec![
					BomItem::new("Hetzner AX41-NVMe (control + edge + shared PG)", 1, 6_500),
					BomItem::new("Cloudflare R2 + B2 storage & backups (100 GB)", 1, 200),
					BomItem::new("Cloudflare DNS / SaaS custom hostnames", 1, 200),
					BomItem::new("Transactional SMTP & domain renewal reserve", 1, 300),
				],
			)
		}
		ScaleTier::Growth => {
			(
				250,
				1_000,
				90,
				14,
				45_000, // $450/mo metered overage
				vec![
					BomItem::new("Hetzner CPX31 control-plane servers (HA k3s)", 3, 1_800),
					BomItem::new("Hetzner AX52 app workload nodes (gVisor)", 2, 7_200),
					BomItem::new("Hetzner AX52 shared Postgres primary + replica", 2, 7_200),
					BomItem::new("Hetzner AX41 Linux build workers", 2, 6_500),
					BomItem::new("Cloudflare R2 + WAL backups (2 TB) & SaaS hostnames", 1, 5_000),
					BomItem::new("Observability, SMTP & off-site backup archive", 1, 4_000),
				],
			)
		}
		ScaleTier::Scale => {
			(
				25_000,
				100_000,
				2_400,
				420,
				1_800_000, // $18,000/mo metered overage
				vec![
					BomItem::new("Hetzner CCX33 HA control-plane & API fleet", 6, 6_200),
					BomItem::new("Hetzner AX102 control-plane Postgres primary + replicas", 3, 14_500),
					BomItem::new("Hetzner AX102 multi-region app workload fleet", 45, 14_500),
					BomItem::new("Hetzner AX102 tenant Postgres fleet (shared + CNPG)", 24, 14_500),
					BomItem::new("Hetzner AX102 Linux build workers", 16, 14_500),
					BomItem::new("Colocated Mac mini fleet (macOS/iOS builds)", 6, 15_000),
					BomItem::new("Cloudflare Enterprise / SaaS + R2 + egress (250 TB)", 1, 180_000),
					BomItem::new("Observability, KMS, SMTP & compliance tooling", 1, 60_000),
				],
			)
		}
		ScaleTier::Hyperscale => {
			(
				1_000_000,
				2_500_000,
				50_000,
				8_500,
				38_000_000, // $380,000/mo metered overage
				vec![
					BomItem::new("Multi-region control-plane API & sweeper fleet (CCX43)", 24, 12_500),
					BomItem::new("Sharded control-plane Postgres clusters (AX162)", 12, 23_000),
					BomItem::new("Global bare-metal app workload fleet (AX102/AX162)", 900, 14_500),
					BomItem::new("Global tenant Postgres fleet (shared + dedicated CNPG)", 450, 14_500),
					BomItem::new("Bare-metal Linux build fleet (AX102)", 180, 14_500),
					BomItem::new("Mac mini / Mac Studio build fleet", 40, 15_000),
					BomItem::new("Cloudflare global edge, SaaS hostnames & R2/B2", 1, 2_800_000),
					BomItem::new("Multi-region telemetry, KMS, SRE & support tooling", 1, 800_000),
				],
			)
		}
	};

	let catalogue = default_catalogue();
	let pro_monthly = catalogue
		.plans
		.iter()
		.find(|plan| plan.id == "pro")
		.and_then(|plan| plan.monthly)
		.expect("the modelled plan has a monthly price");
	let team_monthly = catalogue
		.plans
		.iter()
		.find(|plan| plan.id == "team")
		.and_then(|plan| plan.monthly)
		.expect("the modelled plan has a monthly price");

	let monthly_infra_cents: u64 = bom.iter().fold(0_u64, |sum, item| {
		sum.saturating_add(item.total_monthly_cents)
	});
	let monthly_revenue_cents = paid_pro_orgs
		.saturating_mul(pro_monthly)
		.saturating_add(paid_team_orgs.saturating_mul(team_monthly))
		.saturating_add(overage_cents);
	let monthly_gross_profit_cents = i64::try_from(monthly_revenue_cents)
		.unwrap_or(i64::MAX)
		.saturating_sub(i64::try_from(monthly_infra_cents).unwrap_or(i64::MAX));
	#[expect(
		clippy::cast_precision_loss,
		reason = "gross margin percentage is a 1-decimal display metric"
	)]
	let gross_margin_percent = if monthly_revenue_cents == 0 {
		0.0
	} else {
		let raw = (monthly_gross_profit_cents as f64 / monthly_revenue_cents as f64) * 100.0;

		(raw * 10.0).round() / 10.0
	};

	CostModel {
		tier: scale,
		label: scale.label().to_owned(),
		active_deployments,
		concurrent_users,
		paid_pro_orgs,
		paid_team_orgs,
		bom,
		monthly_infra_cents,
		monthly_revenue_cents,
		monthly_gross_profit_cents,
		gross_margin_percent,
	}
}

/// Computes the unit-economics cost model for every [`ScaleTier`].
#[must_use]
pub fn all_cost_models() -> Vec<CostModel> {
	ScaleTier::ALL.into_iter().map(cost_model).collect()
}

fn format_usd(cents: i64) -> String {
	let sign = if cents < 0 { "-" } else { "" };
	let abs = cents.unsigned_abs();
	let dollars = abs / 100;
	let rem = abs % 100;
	let digits = dollars.to_string();
	let mut grouped = String::with_capacity(digits.len() + digits.len() / 3);

	for (idx, ch) in digits.chars().enumerate() {
		if idx > 0 && (digits.len() - idx).is_multiple_of(3) {
			grouped.push(',');
		}

		grouped.push(ch);
	}

	format!("{sign}${grouped}.{rem:02}")
}

/// Renders the unit-economics cost models across all scale tiers as a readable
/// CLI table.
#[must_use]
pub fn render_cost_model_table() -> String {
	let models = all_cost_models();
	let mut out = String::new();
	let _ = writeln!(
		out,
		"{:<36} {:>12} {:>14} {:>14} {:>14} {:>8}",
		"TIER", "DEPLOYMENTS", "INFRA / MO", "REVENUE / MO", "PROFIT / MO", "MARGIN"
	);
	let _ = writeln!(out, "{}", "-".repeat(104));

	for model in &models {
		let infra = i64::try_from(model.monthly_infra_cents).unwrap_or(i64::MAX);
		let revenue = i64::try_from(model.monthly_revenue_cents).unwrap_or(i64::MAX);
		let _ = writeln!(
			out,
			"{:<36} {:>12} {:>14} {:>14} {:>14} {:>7.1}%",
			model.label,
			model.active_deployments,
			format_usd(infra),
			format_usd(revenue),
			format_usd(model.monthly_gross_profit_cents),
			model.gross_margin_percent,
		);
	}

	let _ = writeln!(out);

	for model in &models {
		let _ = writeln!(out, "=== {} ===", model.label);

		for item in &model.bom {
			let unit = i64::try_from(item.unit_monthly_cents).unwrap_or(i64::MAX);
			let total = i64::try_from(item.total_monthly_cents).unwrap_or(i64::MAX);
			let _ = writeln!(
				out,
				"  {:>4}x {:<58} {:>10}/ea  {:>14}/mo",
				item.quantity,
				item.item,
				format_usd(unit),
				format_usd(total),
			);
		}
	}

	out
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn default_catalogue_covers_all_fifteen_meters_and_round_trips() {
		let cat = default_catalogue();
		assert_eq!(cat.currency, "usd");
		assert_eq!(cat.plans.len(), 4);
		assert_eq!(cat.meters.len(), ALL_METERS.len());

		for meter in ALL_METERS {
			let price = cat
				.meters
				.get(meter)
				.unwrap_or_else(|| panic!("missing unit price for meter `{meter}`"));
			assert!(price.minor > 0, "meter `{meter}` has zero price");
			assert!(price.per > 0, "meter `{meter}` has zero per");
		}

		for plan in &cat.plans {
			for meter in plan.allowances.keys() {
				assert!(
					cat.meters.contains_key(meter),
					"plan `{}` allowance `{meter}` missing from meters",
					plan.id
				);
			}
		}

		// Round-trips cleanly as valid JSON.
		let json = default_catalogue_json();
		let reparsed: DefaultCatalogue = serde_json::from_str(&json).expect("valid JSON");
		assert_eq!(reparsed, cat);
	}

	#[test]
	fn default_catalogue_plans_enforce_tier_limits() {
		let cat = default_catalogue();

		let hobby = cat.plans.iter().find(|p| p.id == "hobby").expect("hobby");
		assert_eq!((hobby.monthly, hobby.spend_cap), (Some(0), Some(0)));
		assert_eq!(
			(
				hobby.limits.organizations,
				hobby.limits.projects,
				hobby.limits.custom_domains,
				hobby.limits.max_size.as_deref(),
				hobby.limits.max_replicas,
				hobby.limits.require_sleep,
			),
			(Some(1), Some(2), Some(0), Some("xs"), Some(1), true)
		);
		assert!(hobby.allowances.contains_key("build_minutes_linux"));
		assert!(hobby.allowances.contains_key("compute_seconds_xs"));

		let pro = cat.plans.iter().find(|p| p.id == "pro").expect("pro");
		assert_eq!(
			(pro.monthly, pro.included_usage, pro.spend_cap),
			(Some(2_900), 1_000, Some(5_000))
		);
		assert_eq!(
			(
				pro.limits.organizations,
				pro.limits.projects,
				pro.limits.custom_domains,
				pro.limits.max_size.as_deref(),
				pro.limits.max_replicas,
				pro.limits.require_sleep,
			),
			(Some(5), Some(20), Some(20), Some("l"), Some(10), false)
		);

		let team = cat.plans.iter().find(|p| p.id == "team").expect("team");
		assert_eq!(
			(team.monthly, team.included_usage, team.spend_cap),
			(Some(9_900), 3_500, Some(25_000))
		);
		assert_eq!(
			(
				team.limits.organizations,
				team.limits.projects,
				team.limits.custom_domains,
				team.limits.max_size.as_deref(),
				team.limits.max_replicas,
				team.limits.require_sleep,
			),
			(Some(20), None, None, None, None, false)
		);

		// Granted by an operator, never sold: nothing caps it.
		let staff = cat.plans.iter().find(|p| p.id == "staff").expect("staff");
		assert_eq!(
			(staff.monthly, staff.included_usage, staff.spend_cap),
			(None, 0, None)
		);
		assert!(staff.allowances.is_empty());
		assert_eq!(
			(
				staff.limits.organizations,
				staff.limits.projects,
				staff.limits.custom_domains,
				staff.limits.max_size.as_deref(),
				staff.limits.max_replicas,
				staff.limits.require_sleep,
			),
			(None, None, None, None, None, false)
		);
	}

	#[test]
	fn cost_models_maintain_healthy_unit_economics_across_all_tiers() {
		let models = all_cost_models();
		assert_eq!(models.len(), 4);

		for model in &models {
			let bom_sum: u64 = model.bom.iter().map(|line| line.total_monthly_cents).sum();
			assert_eq!(bom_sum, model.monthly_infra_cents, "{}", model.label);
			assert!(
				model.monthly_revenue_cents > model.monthly_infra_cents,
				"{} should be profitable",
				model.label
			);
			assert!(
				model.monthly_gross_profit_cents > 0,
				"{} gross profit must be positive",
				model.label
			);
			assert!(
				(60.0..=95.0).contains(&model.gross_margin_percent),
				"{} margin {:.1}% outside target 60-95%",
				model.label,
				model.gross_margin_percent
			);
		}

		// Scale increases monotonically from Launch through Hyperscale.
		for pair in models.windows(2) {
			assert!(pair[0].active_deployments < pair[1].active_deployments);
			assert!(pair[0].monthly_infra_cents < pair[1].monthly_infra_cents);
			assert!(pair[0].monthly_revenue_cents < pair[1].monthly_revenue_cents);
		}

		let table = render_cost_model_table();
		assert!(table.contains("Launch (10 apps)"));
		assert!(table.contains("Growth (1,000 concurrent users)"));
		assert!(table.contains("Scale (100,000 concurrent users)"));
		assert!(table.contains("Hyperscale (1,000,000 deployments)"));
	}
}

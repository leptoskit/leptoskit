//! Placeholder state enums for console widgets whose backing endpoints
//! (`deployments::in_flight` and org-level header summary) are not yet wired.
//!
//! Each screen renders its explicit `NotAvailable` state directly instead of
//! allocating trait objects around a stub implementation.

/// A release on its way out, as the shipping chip shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShippingRelease {
	/// The project's slug.
	pub project: String,
	/// The release's number.
	pub number: u64,
	/// Where it is, in words: "Building 1:12".
	pub stage: String,
	/// Its sheet.
	pub href: String,
}

/// What's shipping in an organisation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InFlight {
	/// The console can't know yet.
	NotAvailable,
	/// These releases, newest first. Empty when nothing is shipping.
	Releases(Vec<ShippingRelease>),
}

/// What an organisation has spent, in the currency's minor unit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Spend {
	/// The console can't know yet.
	NotAvailable,
	/// Spend so far this month, the month's forecast, and the cap.
	Known {
		/// Spent so far this month.
		spent_cents: u64,
		/// The cap.
		cap_cents: u64,
		/// Where the month is heading.
		forecast_cents: u64,
	},
}

/// An organisation's plan, in the words Welcome, an organisation with no
/// projects and Billing share ([`crate::components::plan_terms`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlanTerms {
	/// The plan as Billing's card heads it: "Hobby, free", "Pro, $20.00 a
	/// month", or its name alone when the price isn't known.
	pub headline: String,
	/// How it came to be on it, for a plan the cloud's operators gave: a
	/// trial and what follows it, or a grant and its end.
	pub lead: Option<String>,
	/// What it allows, as Billing says it (`screens::plan_allows`).
	pub allows: Option<String>,
	/// What a free plan includes each month, as money: "$5.00".
	pub included: Option<String>,
	/// Whether nothing charges for it, so the page says so.
	pub unpaid: bool,
	/// Whether this cloud takes payment for a plan, when the console
	/// knows: the way past [`USED_UP`] is then a paid plan, and otherwise
	/// one the cloud's operators grant.
	pub sells: Option<bool>,
	/// The organisation's name, once the page knows it, so the way to
	/// another plan names it as Billing does.
	pub organization: Option<String>,
	/// Whether the person reading is one of this cloud's operators, who
	/// grant its other plans themselves where it takes no payment.
	pub operator: bool,
}

impl PlanTerms {
	/// These terms for `organization` (its name), read by one of this
	/// cloud's operators when `operator`.
	#[must_use]
	pub fn for_operator(self, operator: bool, organization: &str) -> Self {
		Self {
			organization: Some(organization.to_owned()),
			operator,
			..self
		}
	}
}

/// What a free plan does once its usage is used up, as the server refuses
/// it, so no one ships into it unaware.
pub const USED_UP: &str = "When it's used up, nothing new ships and running environments stop \
                           until next month. Their data, domains and secrets are kept.";

/// What an unpaid plan costs, and the way past [`USED_UP`], on a cloud
/// that takes payment.
pub const NO_CHARGE: &str = "Nothing charges you until you choose a paid plan.";

/// [`NO_CHARGE`] on a cloud that takes no payment: its operators grant
/// the other plans. Billing says it in the same words.
pub const NO_CHARGE_GRANTED: &str =
	"This cloud doesn't take payment. Its operators can grant another plan.";

/// [`NO_CHARGE_GRANTED`] about `organization` (its name), as Billing says
/// it.
#[must_use]
pub fn no_charge_granted(organization: &str) -> String {
	format!("This cloud doesn't take payment. Its operators can grant {organization} another plan.")
}

/// [`NO_CHARGE_GRANTED`], said to one of those operators about
/// `organization` (its name), as Billing says it.
#[must_use]
pub fn no_charge_granted_by_you(organization: &str) -> String {
	format!(
		"This cloud doesn't take payment. As one of this cloud's operators, you can grant \
		 {organization} another plan."
	)
}

/// [`NO_CHARGE`] before the console knows whether this cloud takes payment.
pub const NO_CHARGE_PLAIN: &str = "Nothing charges you for it.";

/// The first of the month after `period` (`2026-12`), the day and the
/// month held together: "1 January". When a month's usage starts again.
#[must_use]
pub fn next_month(period: &str) -> String {
	const MONTHS: [&str; 12] = [
		"January",
		"February",
		"March",
		"April",
		"May",
		"June",
		"July",
		"August",
		"September",
		"October",
		"November",
		"December",
	];
	period
		.split_once('-')
		.and_then(|(_, month)| month.parse::<usize>().ok())
		.and_then(|month| MONTHS.get(month % 12))
		.map_or_else(|| "next month".to_owned(), |name| format!("1\u{a0}{name}"))
}

/// The terms of the plan `slug`, from the catalogue's `plans` when the
/// console has them, and the organisation's `grant` when it knows it: a
/// trial says when it ends and what comes after.
#[must_use]
pub fn plan_terms(
	plans: Option<&leptoskit_cloud::billing::PlanList>,
	slug: &str,
	grant: Option<&leptoskit_cloud::billing::GrantedPlan>,
) -> PlanTerms {
	let sells = plans.map(|plans| plans.sells);
	let plan = plans.and_then(|plans| plans.plans.iter().find(|plan| plan.id == slug));
	let name = plan.map_or_else(|| plan_name(slug), |plan| plan.name.clone());
	let allows = plan.and_then(|plan| crate::screens::plan_allows(&plan.limits));
	let until = |grant: &leptoskit_cloud::billing::GrantedPlan| {
		grant.expires_at.as_ref().map_or_else(String::new, |ends| {
			format!(" until {}", crate::screens::account::date(ends))
		})
	};

	if let Some(grant) = grant.filter(|grant| grant.plan == slug) {
		let free = plans.and_then(|plans| plans.plans.iter().find(|plan| plan.monthly == Some(0)));
		let lead = if grant.trial {
			let then = free.map_or_else(String::new, |free| format!(", then {}", free.name));
			format!("A trial{}{then}.", until(grant))
		} else {
			format!("Given by this cloud's operators{}.", until(grant))
		};

		return PlanTerms {
			headline: name,
			lead: Some(lead),
			allows,
			included: None,
			unpaid: grant.unbilled,
			sells,
			organization: None,
			operator: false,
		};
	}

	let currency = plans.and_then(|plans| plans.currency.as_deref());

	let headline = match (plan.and_then(|plan| plan.monthly), currency) {
		(Some(0), Some(_)) => format!("{name}, free"),
		(Some(monthly), Some(currency)) => format!(
			"{name}, {} a month",
			crate::screens::billing::money(currency, monthly)
		),
		_ => name,
	};

	match plan {
		Some(plan) if plan.monthly == Some(0) => PlanTerms {
			headline,
			lead: None,
			allows,
			included: currency
				.filter(|_| plan.included_usage > 0)
				.map(|currency| crate::screens::billing::money(currency, plan.included_usage)),
			unpaid: true,
			sells,
			organization: None,
			operator: false,
		},

		// A paid plan: its price is in the headline, its usage on Billing.
		Some(_) => PlanTerms {
			headline,
			lead: None,
			allows,
			included: None,
			unpaid: false,
			sells,
			organization: None,
			operator: false,
		},
		// The console can't tell yet; a new organisation's plan is free.
		None => PlanTerms {
			headline,
			lead: None,
			allows,
			included: None,
			unpaid: true,
			sells,
			organization: None,
			operator: false,
		},
	}
}

/// The free plan everyone falls back to, by name, from the catalogue's
/// `plans`: "Hobby", or "the free plan" when the console can't say.
#[must_use]
pub fn free_plan(plans: Option<&leptoskit_cloud::billing::PlanList>) -> String {
	plans
		.and_then(|plans| plans.plans.iter().find(|plan| plan.monthly == Some(0)))
		.map_or_else(|| "the free plan".to_owned(), |plan| plan.name.clone())
}

/// A plan's slug as a name: `hobby` is "Hobby".
#[must_use]
pub fn plan_name(slug: &str) -> String {
	let mut chars = slug.chars();
	chars.next().map_or_else(String::new, |first| {
		first.to_uppercase().chain(chars).collect()
	})
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn plan_slugs_read_as_names() {
		assert_eq!(plan_name("hobby"), "Hobby");
		assert_eq!(plan_name("pro"), "Pro");
		assert_eq!(plan_name(""), "");
	}
}

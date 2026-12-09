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
	/// What it's on: "You're on Hobby.", or a trial and its end.
	pub lead: String,
	/// What a free plan includes each month, as money: "$5.00".
	pub included: Option<String>,
	/// Whether nothing charges for it, so the page says so.
	pub unpaid: bool,
}

/// What a free plan does once its usage is used up, as the server refuses
/// it, so no one ships into it unaware.
pub const USED_UP: &str = "When it's used up, nothing new ships and running environments sleep \
                           until next month. Your data and domains stay.";

/// What an unpaid plan costs, and the way past [`USED_UP`].
pub const NO_CHARGE: &str = "Nothing charges you until you choose a paid plan.";

/// The terms of the plan `slug`, from the catalogue's `plans` when the
/// console has them, and the organisation's `grant` when it knows it: a
/// trial says when it ends and what comes after. `holder` is a team
/// organisation's name, which holds the plan; a personal one's is "you".
#[must_use]
pub fn plan_terms(
	plans: Option<&leptoskit_cloud::billing::PlanList>,
	slug: &str,
	grant: Option<&leptoskit_cloud::billing::GrantedPlan>,
	holder: Option<&str>,
) -> PlanTerms {
	let on = holder.map_or_else(|| "You're on".to_owned(), |name| format!("{name} is on"));
	let plan = plans.and_then(|plans| plans.plans.iter().find(|plan| plan.id == slug));
	let name = plan.map_or_else(|| plan_name(slug), |plan| plan.name.clone());
	let until = |grant: &leptoskit_cloud::billing::GrantedPlan| {
		grant.expires_at.as_ref().map_or_else(String::new, |ends| {
			format!(" until {}", crate::screens::account::date(ends))
		})
	};

	if let Some(grant) = grant.filter(|grant| grant.plan == slug) {
		let free = plans.and_then(|plans| plans.plans.iter().find(|plan| plan.monthly == Some(0)));
		let lead = if grant.trial {
			let then = free.map_or_else(String::new, |free| format!(", then {}", free.name));
			format!("{on} a {name} trial{}{then}.", until(grant))
		} else {
			format!("{on} {name}{}, given by this cloud's operators.", until(grant))
		};
		return PlanTerms {
			lead,
			included: None,
			unpaid: grant.unbilled,
		};
	}

	let lead = format!("{on} {name}.");
	match plan {
		Some(plan) if plan.monthly == Some(0) => PlanTerms {
			lead,
			included: plans
				.and_then(|plans| plans.currency.as_deref())
				.filter(|_| plan.included_usage > 0)
				.map(|currency| crate::screens::billing::money(currency, plan.included_usage)),
			unpaid: true,
		},
		// A paid plan: its price is on Billing.
		Some(_) => PlanTerms {
			lead,
			included: None,
			unpaid: false,
		},
		// The console can't tell yet; a new organisation's plan is free.
		None => PlanTerms {
			lead,
			included: None,
			unpaid: true,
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

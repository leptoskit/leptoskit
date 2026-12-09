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

/// What a plan includes, in a sentence, as `billing::plans` will say.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlanTerms {
	/// The console can't know yet.
	NotAvailable,
	/// The plan's name and what it includes.
	Known {
		/// Its name: "Hobby".
		name: String,
		/// What it includes.
		includes: String,
	},
}

/// What the plan `slug` includes, from the catalogue's `plans`, when the
/// console has them: a free plan's allowance and what happens once it's
/// used up, in the words Billing uses.
#[must_use]
pub fn plan_terms(plans: Option<&leptoskit_cloud::billing::PlanList>, slug: &str) -> PlanTerms {
	let Some(plans) = plans else {
		return PlanTerms::NotAvailable;
	};
	let Some(plan) = plans.plans.iter().find(|plan| plan.id == slug) else {
		return PlanTerms::NotAvailable;
	};

	match (plan.monthly, plans.currency.as_deref()) {
		(Some(0), Some(currency)) if plan.included_usage > 0 => PlanTerms::Known {
			name: plan.name.clone(),
			includes: format!(
				"free, with {} of usage each month. Once it's used up, nothing new deploys and \
				 running environments sleep until next month",
				crate::screens::billing::money(currency, plan.included_usage)
			),
		},
		(Some(0), _) => PlanTerms::Known {
			name: plan.name.clone(),
			includes: "free".to_owned(),
		},
		_ => PlanTerms::NotAvailable,
	}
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

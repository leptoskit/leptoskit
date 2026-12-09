//! `/welcome`: the first thirty seconds (`docs/agents/cloud-design.md` §7.3).
//!
//! It shows once, to an account that has only its personal organisation and
//! no projects, and asks one question. Anyone else goes on to their
//! organisation.

use leptoskit::prelude::*;

use super::masthead;
use super::redirect;
use crate::components::GetStarted;
use crate::components::Kind;
use crate::components::focus_ring;
use crate::components::link_button;
use crate::components::sheet;
use crate::components::sheet_rule;
use crate::console::Console;
use crate::console::Load;
use crate::console::Who;
use crate::console::first_organization;
use crate::console::looks_new;
use crate::data::PlanTerms;
use crate::routes::Navigation;
use crate::style;

/// Everything the welcome sheet shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WelcomeSheet {
	/// Who to greet: the personal organisation's name.
	pub name: String,
	/// The organisation's slug.
	pub organization: String,
	/// Where the console is, such as `cloud.leptoskit.dev`.
	pub host: String,
	/// The plan's terms.
	pub plan: PlanTerms,
}

/// "Hello, ana. Your projects live at `…/ana`." An address that isn't
/// from the person's name, because the name was too short for one, says
/// so, so it doesn't read as a placeholder.
fn greeting(state: &WelcomeSheet) -> String {
	let org = &state.organization;
	let given = org == "personal" || org.starts_with("personal-");
	let short = leptoskit_cloud::slug::Slug::suggest(&state.name).map_or(true, |slug| {
		slug.as_str().len() < leptoskit_cloud::slug::SLUG_MIN_LEN
	});
	if given && short {
		format!(
			"Hello, {name}. Your projects live at `{host}/{org}` for now, since `{name}` is too \
			 short to be an address.",
			name = state.name,
			host = state.host,
		)
	} else {
		format!("Hello, {}. Your projects live at `{}/{org}`.", state.name, state.host)
	}
}

/// `/welcome`.
pub fn page(navigation: &Navigation) -> Element {
	let console = Console::get();

	match console.who() {
		Who::SignedOut => {
			redirect(navigation, &super::sign_in_href("/welcome"));
			return super::signed_out("/welcome");
		}
		Who::Checking => return super::loading("Loading your account", &["h-80 w-full max-w-md"]),
		Who::Unknown(error) => return super::session_failed(console, &error),
		Who::SignedIn(_) => {}
	}

	let me = match console.me() {
		Load::Loading => return super::loading("Loading your account", &["h-80 w-full max-w-md"]),
		Load::Failed(error) => {
			let whoami = console.whoami;
			return sheet([super::load_failed("your account", &error, move || {
				drop(whoami.refetch());
			})]);
		}
		Load::Ready(me) => me,
	};

	if !me.admitted {
		redirect(navigation, "/invitations");
		return super::invite::view(
			&console,
			navigation,
			&super::invite::InviteSheet::read(&console, None, me.email, me.waitlisted),
		);
	}

	let Some(organization) = first_organization(&me).cloned() else {
		redirect(navigation, "/organizations");
		return super::loading("Loading your account", &["h-80 w-full max-w-md"]);
	};
	let not_new = match Load::of(&console.projects, crate::console::rpc_problem) {
		Load::Ready(projects) => !looks_new(&me, Some(projects.as_slice())),
		// The projects come only once the page is live (`Console::new`):
		// until then the sheet shows, unless `whoami` already says the
		// account isn't new.
		Load::Loading => !looks_new(&me, Some(&[])),
		// Without them the console can't tell; the organisation's page says
		// what went wrong.
		Load::Failed(_) => true,
	};

	if not_new {
		redirect(navigation, &format!("/{}", organization.slug));
	}

	view(
		&console,
		&WelcomeSheet {
			name: organization.name.clone(),
			host: console.host(),
			plan: crate::data::plan_terms(
				console.billing.plans.data().as_ref(),
				&organization.plan,
				console
					.billing
					.subscription
					.data()
					.and_then(|subscription| subscription.grant)
					.as_ref(),
				None,
			),
			organization: organization.slug,
		},
	)
}

/// The welcome sheet.
pub fn view(console: &Console, state: &WelcomeSheet) -> Element {
	let org = &state.organization;

	sheet([
		masthead(),
		View()
			.class("flex-col gap-2")
			// The heading says what the page is for; the greeting is the line
			// under it.
			.child(Heading(1, "Ship your first app").class(style::DISPLAY))
			.child(crate::components::prose(&greeting(state), style::BODY))
			// The address is the username the account was given; it can be
			// changed before anything depends on it. Its 44px target reaches
			// into the space around it, so the link sits with the greeting
			// it acts on.
			.child(focus_ring(
				console.focus,
				"welcome-username",
				link_button(Kind::Quiet, "Change your username →", "/account").class("-my-2"),
			)),
		// The plan in its own well, so the greeting and what the plan
		// includes read as two things.
		crate::components::plan_terms(&state.plan),
		// On a phone the steps are long: the main action comes before them,
		// on the first screen, rather than after.
		to_projects(console, org, "welcome-projects-first").class("w-full sm:hidden"),
		sheet_rule(),
		// The way to the first release is here, as the commands to run:
		// nothing to open first.
		GetStarted {
			host: state.host.clone(),
			organization: None,
			level: 2,
			explain_launch: true,
		}
		.build(console.copied),
		// Launched projects appear there; so does the way to make one
		// without the terminal. On a phone the main action came first, so
		// the foot has a quiet way on for someone who ran the steps.
		to_projects(console, org, "welcome-projects").class("w-full hidden sm:flex"),
		View()
			.class("flex-row sm:hidden")
			.child(crate::components::link("Go to your projects →", format!("/{org}"))),
	])
	.test_id("welcome")
}

/// "Go to your projects", the sheet's main action.
fn to_projects(console: &Console, org: &str, id: &str) -> Element {
	focus_ring(
		console.focus,
		id,
		// Secondary: the page's real first step is in the terminal, and the
		// projects page is empty until then.
		Pressable("Go to your projects")
			.href(format!("/{org}"))
			.class(Kind::Secondary.class_name())
			.class("w-full")
			.child(Text("Go to your projects")),
	)
}

#[cfg(test)]
mod tests {
	use leptoskit_cloud::billing::GrantedPlan;
	use leptoskit_cloud::billing::PlanList;

	use crate::data::plan_terms;

	#[test]
	fn the_plan_is_named_without_terms_the_cloud_has_not_given() {
		let terms = plan_terms(None, "hobby", None, None);
		assert_eq!(terms.lead, "You're on Hobby.");
		assert_eq!(terms.included, None);
		assert!(terms.unpaid);
	}

	#[test]
	fn a_trial_says_when_it_ends_and_what_comes_after() {
		let plans: PlanList = serde_json::from_value(serde_json::json!({
			"currency": "usd",
			"plans": [
				{"id": "hobby", "name": "Hobby", "monthly": 0, "included_usage": 500,
				 "allowances": [], "spend_cap": null,
				 "limits": {"organizations": null, "projects": null, "custom_domains": null}},
				{"id": "pro", "name": "Pro", "monthly": 2000, "included_usage": 2000,
				 "allowances": [], "spend_cap": null,
				 "limits": {"organizations": null, "projects": null, "custom_domains": null}}
			],
			"prices": []
		}))
		.unwrap_or_else(|error| panic!("plans: {error}"));
		let hobby = plan_terms(Some(&plans), "hobby", None, None);
		assert_eq!(hobby.included.as_deref(), Some("$5.00"));
		let grant = GrantedPlan {
			plan: "pro".to_owned(),
			expires_at: None,
			trial: true,
			unbilled: true,
		};
		let trial = plan_terms(Some(&plans), "pro", Some(&grant), None);
		assert_eq!(trial.lead, "You're on a Pro trial, then Hobby.");
		assert!(trial.unpaid);
		let pro = plan_terms(Some(&plans), "pro", None, Some("Acme"));
		assert_eq!(pro.lead, "Acme is on Pro.");
		assert!(!pro.unpaid);
	}
}

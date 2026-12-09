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
use crate::components::raised_block;
use crate::components::sheet;
use crate::components::sheet_rule;
use crate::console::Console;
use crate::console::Load;
use crate::console::Who;
use crate::console::first_organization;
use crate::console::looks_new;
use crate::data::PlanTerms;
use crate::data::plan_name;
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
	/// The plan's name and, once `billing::plans` exists, what it includes.
	pub plan: PlanTerms,
	/// The plan's slug, for its name until then.
	pub plan_slug: String,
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
			plan: crate::data::plan_terms(console.billing.plans.data().as_ref(), &organization.plan),
			plan_slug: organization.plan.clone(),
			organization: organization.slug,
		},
	)
}

/// The plan's sentence: what it includes when the console knows, and always
/// that nothing charges until a paid plan is chosen.
#[must_use]
pub fn plan_sentence(plan: &PlanTerms, slug: &str) -> String {
	match plan {
		PlanTerms::Known { name, includes } => {
			format!(
				"You're on {name}: {includes}. Nothing here charges you until you choose a paid \
				 plan."
			)
		}
		PlanTerms::NotAvailable => {
			format!(
				"You're on {}. Nothing here charges you until you choose a paid plan.",
				plan_name(slug)
			)
		}
	}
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
			.child(Text(format!("Hello, {}.", state.name)).class(style::BODY))
			.child(
				View()
					.class("flex-row flex-wrap items-center gap-x-1.5")
					.child(Text("Your projects live at").class(style::SECONDARY).class("min-w-0 shrink"))
					.child(Text(format!("{}/{org}", state.host)).class(style::CODE))
					// The address is the username the account was given;
					// it can be changed before anything depends on it.
					.child(focus_ring(
						console.focus,
						"welcome-username",
						link_button(Kind::Quiet, "Change your username →", "/account"),
					)),
			)
			.child(Text(plan_sentence(&state.plan, &state.plan_slug)).class(style::SECONDARY)),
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
			explain_launch: false,
		}
		.build(console.copied),
		// Launched projects appear there; so does the way to make one
		// without the terminal.
		to_projects(console, org, "welcome-projects").class("w-full hidden sm:flex"),
	])
	.test_id("welcome")
}

/// "Go to your projects", the sheet's main action.
fn to_projects(console: &Console, org: &str, id: &str) -> Element {
	focus_ring(
		console.focus,
		id,
		raised_block(
			Pressable("Go to your projects")
				.href(format!("/{org}"))
				.class(Kind::Primary.class_name())
				.class("w-full")
				.child(Text("Go to your projects")),
		),
	)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_plan_is_named_without_terms_the_cloud_has_not_given() {
		assert_eq!(
			plan_sentence(&PlanTerms::NotAvailable, "hobby"),
			"You're on Hobby. Nothing here charges you until you choose a paid plan."
		);
		assert_eq!(
			plan_sentence(
				&PlanTerms::Known {
					name: "Hobby".to_owned(),
					includes: "free, one project".to_owned(),
				},
				"hobby"
			),
			"You're on Hobby: free, one project. Nothing here charges you until you choose a \
			 paid plan."
		);
	}
}

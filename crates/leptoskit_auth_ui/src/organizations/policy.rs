//! The organization page's sign-in policy, on its General page, for those
//! who may set up single sign-on (`sso:manage`, owners unless the app says
//! otherwise): whether a session must have signed in through the
//! organization's single sign-on, with a second step, or within some
//! hours, to work in it. Each choice saves as it's made.

use leptoskit_auth::ActiveOrganization;
use leptoskit_auth::ErrorResponse;
use leptoskit_auth::MANAGE_SSO;
use leptoskit_auth::Organization;
use leptoskit_auth::OrganizationPolicy;
use leptoskit_auth::OrganizationSso;
use leptoskit_auth::client::PolicyChange;
use leptoskit_auth::client::organization_policy;
use leptoskit_auth::client::organization_sso;
use leptoskit_auth::client::set_organization_policy;
use leptoskit_db::Id;
use leptoskit_native::Element;
use leptoskit_native::components::Status;
use leptoskit_native::components::Text;
use leptoskit_native::components::View;
use leptoskit_query::MutateCallbacks;
use leptoskit_query::MutationHandle;
use leptoskit_query::QueryHandle;
use leptoskit_query::QueryObserverOptions;
use leptoskit_query::use_mutation;
use leptoskit_query::use_query_with;
use leptoskit_reactive::Get;
use leptoskit_reactive::RwSignal;
use leptoskit_reactive::Set;
use leptoskit_reactive::Signal;

use super::menus::Choice;
use super::menus::OpenMenu;
use super::menus::choice_menu;
use crate::Element as Part;
use crate::parts::field;
use crate::parts::problem;
use crate::parts::section;
use crate::parts::unloaded;
use crate::proof::Proof;
use crate::use_appearance;
use crate::use_messages;

/// How often the menu offers to ask members to sign in again, in hours.
const HOURS: [u32; 5] = [1, 8, 24, 168, 720];

/// The sign-in policy section's state.
#[derive(Clone, Copy)]
pub(super) struct PolicyState {
	proof: Proof,
	policy: QueryHandle<OrganizationPolicy, ErrorResponse>,
	/// The organization's single sign-on, which requiring it needs on.
	sso: QueryHandle<OrganizationSso, ErrorResponse>,
	save: MutationHandle<PolicyChange, OrganizationPolicy, ErrorResponse>,
	/// Which menu is open.
	open: OpenMenu,
	/// Whether a choice was just saved, to say so.
	saved: RwSignal<bool>,
	/// Why saving one failed.
	problem: RwSignal<Option<ErrorResponse>>,
}

impl PolicyState {
	/// It loads while `shown` and the session works in an organization
	/// whose single sign-on the person may set up.
	pub(super) fn new(
		proof: Proof,
		active: Signal<Option<ActiveOrganization>>,
		shown: impl Fn() -> bool + Clone + Send + Sync + 'static,
	) -> Self {
		let organization = move || active.get().map(|organization| organization.id);
		let managing = move || {
			shown()
				&& active
					.get()
					.is_some_and(|organization| organization.can(MANAGE_SSO))
		};

		Self {
			proof,
			policy: use_query_with(
				organization_policy(),
				organization,
				QueryObserverOptions::default().with_enabled(managing.clone()),
			),
			sso: use_query_with(
				organization_sso(),
				organization,
				QueryObserverOptions::default().with_enabled(managing),
			),
			save: use_mutation(set_organization_policy()),
			open: RwSignal::new(None),
			saved: RwSignal::new(false),
			problem: RwSignal::new(None),
		}
	}

	/// Forgets what was said, for another organization.
	pub(super) fn reset(&self) {
		self.open.set(None);
		self.saved.set(false);
		self.problem.set(None);
		self.save.reset();
	}

	/// The section, for those who may set it up.
	pub(super) fn view(&self, organization: &ActiveOrganization) -> Option<Element> {
		if !organization.can(MANAGE_SSO) {
			return None;
		}

		let messages = use_messages();
		let appearance = use_appearance();
		let mut body = Vec::new();

		match (self.policy.data(), self.policy.error()) {
			(None, Some(error)) if error.error == "not_found" => return None,
			(Some(policy), _) => {
				body.extend(self.sso_field(organization.id, &policy));
				body.push(self.second_step_field(organization.id, &policy));
				body.push(self.hours_field(organization.id, &policy));
			}
			(None, error) => {
				let policy = self.policy;
				body.push(unloaded(error, move || drop(policy.refetch())));
			}
		}

		if self.saved.get() {
			body.push(Status(messages.policy_saved()).class(appearance.class(Part::Notice)));
		}

		body.extend(problem(self.problem.get()));

		Some(section(
			messages.policy_title(),
			messages.policy_description(),
			body,
		))
	}

	/// Whether a session must have come through the organization's single
	/// sign-on: offered while it's on, or while the policy asks for it, so
	/// it can be undone.
	fn sso_field(
		&self,
		organization: Id<Organization>,
		policy: &OrganizationPolicy,
	) -> Option<Element> {
		let appearance = use_appearance();
		let messages = use_messages();
		let connection = self.sso.data().and_then(|sso| sso.connection);
		let on = connection
			.as_ref()
			.is_some_and(|connection| connection.enabled);

		if !on && !policy.require_sso {
			return None;
		}

		let provider =
			connection.map_or_else(|| messages.sso_title(), |connection| connection.name);
		let choices = [false, true]
			.into_iter()
			.map(|required| Choice {
				label: messages.policy_sso(required, &provider),
				value: required,
				current: required == policy.require_sso,
			})
			.collect();
		let this = *self;
		let now = policy.clone();
		let [chooser, menu] = choice_menu(
			"lk-policy-sso",
			messages.policy_sso_label(),
			messages.policy_sso(policy.require_sso, &provider),
			choices,
			self.open,
			true,
			self.save.is_pending(),
			move |required| {
				this.send(
					organization,
					OrganizationPolicy {
						require_sso: required,
						..now.clone()
					},
				);
			},
		);
		let hint = if on {
			messages.policy_sso_hint()
		} else {
			messages.policy_sso_off()
		};

		Some(field(
			messages.policy_sso_label(),
			View()
				.class(appearance.class(Part::Field))
				.child(chooser.aria_described_by(["lk-policy-sso-hint".to_owned()]))
				.child(menu)
				.child(
					Text(hint)
						.id("lk-policy-sso-hint")
						.class(appearance.class(Part::Hint)),
				),
		))
	}

	/// Whether a session must have used a second step.
	fn second_step_field(
		&self,
		organization: Id<Organization>,
		policy: &OrganizationPolicy,
	) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let choices = [false, true]
			.into_iter()
			.map(|required| Choice {
				label: messages.policy_second_step(required),
				value: required,
				current: required == policy.require_second_step,
			})
			.collect();
		let this = *self;
		let now = policy.clone();
		let [chooser, menu] = choice_menu(
			"lk-policy-second-step",
			messages.policy_second_step_label(),
			messages.policy_second_step(policy.require_second_step),
			choices,
			self.open,
			true,
			self.save.is_pending(),
			move |required| {
				this.send(
					organization,
					OrganizationPolicy {
						require_second_step: required,
						..now.clone()
					},
				);
			},
		);

		field(
			messages.policy_second_step_label(),
			View()
				.class(appearance.class(Part::Field))
				.child(chooser.aria_described_by(["lk-policy-second-step-hint".to_owned()]))
				.child(menu)
				.child(
					Text(messages.policy_second_step_hint())
						.id("lk-policy-second-step-hint")
						.class(appearance.class(Part::Hint)),
				),
		)
	}

	/// How long a sign-in lasts in the organization, offering the hours
	/// set now even when the menu wouldn't.
	fn hours_field(&self, organization: Id<Organization>, policy: &OrganizationPolicy) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let mut offered: Vec<Option<u32>> = std::iter::once(None)
			.chain(HOURS.into_iter().map(Some))
			.collect();

		if !offered.contains(&policy.session_hours) {
			offered.push(policy.session_hours);
			offered.sort_unstable();
		}

		let choices = offered
			.into_iter()
			.map(|hours| Choice {
				label: messages.policy_hours(hours),
				value: hours,
				current: hours == policy.session_hours,
			})
			.collect();
		let this = *self;
		let now = policy.clone();
		let [chooser, menu] = choice_menu(
			"lk-policy-hours",
			messages.policy_hours_label(),
			messages.policy_hours(policy.session_hours),
			choices,
			self.open,
			true,
			self.save.is_pending(),
			move |hours| {
				this.send(
					organization,
					OrganizationPolicy {
						session_hours: hours,
						..now.clone()
					},
				);
			},
		);

		field(
			messages.policy_hours_label(),
			View()
				.class(appearance.class(Part::Field))
				.child(chooser.aria_described_by(["lk-policy-hours-hint".to_owned()]))
				.child(menu)
				.child(
					Text(messages.policy_hours_hint())
						.id("lk-policy-hours-hint")
						.class(appearance.class(Part::Hint)),
				),
		)
	}

	/// Saves `policy`, once the person proves it's them if the server asks.
	fn send(&self, organization: Id<Organization>, policy: OrganizationPolicy) {
		if self.save.is_pending() {
			return;
		}

		let this = *self;
		let again = policy.clone();
		self.saved.set(false);
		self.problem.set(None);
		self.save.mutate_with(
			PolicyChange {
				organization,
				policy,
			},
			MutateCallbacks::new()
				.on_success(move |_| this.saved.set(true))
				.on_error(move |args| {
					let again = again.clone();

					if this.proof.refused(&args.error, move || {
						this.send(organization, again.clone());
					}) {
						this.save.reset();
					} else {
						this.problem.set(Some(args.error));
					}
				}),
		);
	}
}

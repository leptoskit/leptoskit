//! The organization switcher: the organization the session works in, which
//! opens a menu to switch to another, join one the person was invited to
//! or one their address's domain lets them join, or make a new one.

use std::sync::Arc;

use leptoskit_auth::ActiveOrganization;
use leptoskit_auth::CreateOrganization;
use leptoskit_auth::DomainEnrollment;
use leptoskit_auth::ErrorResponse;
use leptoskit_auth::Invitation;
use leptoskit_auth::JoinOutcome;
use leptoskit_auth::MfaStatus;
use leptoskit_auth::Organization;
use leptoskit_auth::OrganizationInfo;
use leptoskit_auth::OrganizationNeed;
use leptoskit_auth::OrganizationSuggestion;
use leptoskit_auth::PendingInvitation;
use leptoskit_auth::PublicSession;
use leptoskit_auth::client::accept_my_invitation;
use leptoskit_auth::client::active_organization;
use leptoskit_auth::client::choose_organization;
use leptoskit_auth::client::create_organization;
use leptoskit_auth::client::join_organization;
use leptoskit_auth::client::mfa;
use leptoskit_auth::client::my_invitations;
use leptoskit_auth::client::organization_suggestions;
use leptoskit_auth::client::organizations;
use leptoskit_auth::client::sign_in_through_organization;
use leptoskit_auth::client::use_auth;
use leptoskit_db::Id;
use leptoskit_native::Element;
use leptoskit_native::IntoView;
use leptoskit_native::Placement;
use leptoskit_native::SubmitLabel;
use leptoskit_native::components::Alert;
use leptoskit_native::components::Button;
use leptoskit_native::components::Heading;
use leptoskit_native::components::Modal;
use leptoskit_native::components::Popover;
use leptoskit_native::components::Pressable;
use leptoskit_native::components::ScrollView;
use leptoskit_native::components::Status;
use leptoskit_native::components::Text;
use leptoskit_native::components::TextInput;
use leptoskit_native::components::View;
use leptoskit_query::MutateCallbacks;
use leptoskit_query::MutationHandle;
use leptoskit_query::QueryHandle;
use leptoskit_query::QueryObserverOptions;
use leptoskit_query::use_mutation;
use leptoskit_query::use_query_with;
use leptoskit_reactive::Effect;
use leptoskit_reactive::Get;
use leptoskit_reactive::GetUntracked;
use leptoskit_reactive::RwSignal;
use leptoskit_reactive::Set;
use leptoskit_reactive::With;

use super::OrganizationProfile;
use super::logo;
use crate::Element as Part;
use crate::parts::badge;
use crate::parts::field;
use crate::parts::on_enter;
use crate::parts::problem;
use crate::proof::Proof;
use crate::screens;
use crate::use_appearance;
use crate::use_messages;

/// The button's `id`, which the menu hangs from.
const BUTTON: &str = "lk-organization-button";
/// The menu's `id`, which the button says it opens.
const MENU: &str = "lk-organization-menu";

/// Runs when something is pressed.
type Press = Arc<dyn Fn() + Send + Sync>;

/// Runs once the session works in another organization, or in none.
type Switched = Arc<dyn Fn(Option<ActiveOrganization>) + Send + Sync>;

/// The organization switcher, like Clerk's `<OrganizationSwitcher />`: the
/// organization the session works in, with its logo or initials, which
/// opens a menu of the person's other organizations, their personal
/// account, the invitations waiting for them, the organizations whose
/// verified domains let them join ("Join") or ask to ("Request to join"),
/// and "Create organization".
/// Choosing one has the session work in it, which the server keeps for
/// their next sign-in too. An organization whose sign-in policy asks more
/// of the session says so under its name, and choosing it asks for that:
/// signing in through its single sign-on, confirming it's them with a
/// second step, or signing in again. "Manage organization" opens the
/// [`OrganizationProfile`] in a dialog, or runs the app's own
/// [`manage_organization`](Self::manage_organization), such as going to an
/// organization settings route, which reads better on a phone.
///
/// It shows nothing while no one is signed in, and needs the server's
/// organizations (`[auth.organizations]`). Show one on a screen: the menu
/// hangs from the button by its `id`.
///
/// ```ignore
/// use leptoskit::auth_ui::OrganizationSwitcher;
///
/// fn header() -> Element {
/// 	OrganizationSwitcher::new()
/// 		.manage_organization(|| navigate("/organization"))
/// 		.on_switch(|organization| navigate(&home_of(organization)))
/// 		.into_view()
/// }
/// ```
#[derive(Clone)]
pub struct OrganizationSwitcher {
	personal: bool,
	create: bool,
	manage: Option<Press>,
	profile: OrganizationProfile,
	switched: Option<Switched>,
}

impl Default for OrganizationSwitcher {
	fn default() -> Self {
		Self {
			personal: true,
			create: true,
			manage: None,
			profile: OrganizationProfile::new(),
			switched: None,
		}
	}
}

impl OrganizationSwitcher {
	/// The switcher, for whoever is signed in.
	#[must_use]
	pub fn new() -> Self {
		Self::default()
	}

	/// Whether the menu offers the person's own account, working in no
	/// organization. On by default; turn it off when everything in the app
	/// belongs to an organization.
	#[must_use]
	pub const fn personal_account(mut self, on: bool) -> Self {
		self.personal = on;
		self
	}

	/// Whether the menu offers "Create organization". On by default; turn
	/// it off when the server's `self_serve` is off.
	#[must_use]
	pub const fn create_organization(mut self, on: bool) -> Self {
		self.create = on;
		self
	}

	/// Has "Manage organization" run `press`, such as going to the
	/// organization's settings route, instead of opening the
	/// [`OrganizationProfile`] in a dialog.
	#[must_use]
	pub fn manage_organization(mut self, press: impl Fn() + Send + Sync + 'static) -> Self {
		self.manage = Some(Arc::new(press));
		self
	}

	/// The [`OrganizationProfile`] "Manage organization" opens, such as one
	/// with the app's own pages.
	#[must_use]
	pub fn organization_profile(mut self, profile: OrganizationProfile) -> Self {
		self.profile = profile;
		self
	}

	/// Runs once the session works in another organization, or in none:
	/// after choosing, joining, or making one. Everything that reads the
	/// active organization updates by itself; use it to go to the
	/// organization's home, say.
	#[must_use]
	pub fn on_switch(
		mut self,
		switched: impl Fn(Option<ActiveOrganization>) + Send + Sync + 'static,
	) -> Self {
		self.switched = Some(Arc::new(switched));
		self
	}

	fn render(&self) -> Element {
		let state = screens::organization_switcher();
		let root = View();

		if !matches!(state.session.data(), Some(Some(_))) {
			return root;
		}

		root.child(self.button(state))
			.child(self.menu(state))
			.children(self.create.then(|| self.dialog(state)))
			.children(self.manage.is_none().then(|| self.profile_dialog(state)))
			.child(state.proof.view())
	}

	/// The active organization, or the personal account, that opens the
	/// menu.
	fn button(&self, state: SwitcherState) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let open = state.open.get();
		let active = state.active.data().flatten();

		let label = match &active {
			Some(organization) => organization.name.clone(),

			None if self.personal => messages.personal_account(),
			None => messages.choose_organization(),
		};

		Pressable(messages.organization_menu())
			.id(BUTTON)
			.aria_expanded(open)
			.aria_controls([MENU])
			.aria_description(label.clone())
			.on_press(move || {
				state.requested.set(None);
				state.asked.set(None);
				state.open.set(!state.open.get_untracked());
			})
			.class(appearance.class(Part::OrganizationButton))
			.children(active.as_ref().map(|organization| {
				logo(organization.image_url.as_deref(), &organization.name).aria_hidden(true)
			}))
			.child(Text(label).aria_hidden(true))
	}

	/// The menu: where the session works, the person's other
	/// organizations, their personal account, their invitations, and the
	/// app's entries.
	fn menu(&self, state: SwitcherState) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let open = state.open.get();
		let menu = Popover(BUTTON, open)
			.id(MENU)
			.placement(Placement::BelowStart)
			.aria_label(messages.organization_menu())
			.on_dismiss(move || state.open.set(false))
			.class(appearance.class(Part::Menu));

		if !open {
			return menu;
		}

		let active = state.active.data().flatten();
		let busy = state.is_busy();
		let switched = self.switched.clone();
		let header = View()
			.class(appearance.class(Part::MenuHeader))
			.children(active.as_ref().map(|organization| {
				logo(organization.image_url.as_deref(), &organization.name).aria_hidden(true)
			}))
			.child(
				View()
					.class(appearance.class(Part::RowText))
					.child(
						Text(active.as_ref().map_or_else(
							|| messages.personal_account(),
							|organization| organization.name.clone(),
						))
						.class(appearance.class(Part::MenuTitle)),
					)
					.children(active.as_ref().map(|organization| {
						Text(messages.organization_role(&organization.role))
							.class(appearance.class(Part::MenuDetail))
					})),
			);
		let others: Vec<OrganizationInfo> = state
			.organizations
			.data()
			.unwrap_or_default()
			.into_iter()
			.filter(|organization| Some(organization.id) != active.as_ref().map(|active| active.id))
			.collect();
		let manage = self.manage.clone();

		menu.child(header)
			.children(active.is_some().then(|| {
				item(messages.manage_organization(), !busy, move || {
					state.open.set(false);
					match &manage {
						Some(manage) => manage(),
						None => state.managing.set(true),
					}
				})
			}))
			.children(others.into_iter().map(|organization| {
				let switched = switched.clone();
				let id = organization.id;
				let detail = organization
					.needs
					.as_ref()
					.map(|need| messages.organization_need(need));
				let asks = organization.needs.clone().map(|need| Asks {
					why: messages.organization_asks(&organization.name, &need),
					organization: organization.name.clone(),
					need,
				});
				let button = Button(organization.name.clone())
					.enabled(!busy)
					.on_press(move || state.enter(id, asks.clone(), switched.clone()))
					.class(appearance.class(Part::MenuItem))
					.child(
						logo(organization.image_url.as_deref(), &organization.name)
							.aria_hidden(true),
					);

				match detail {
					Some(detail) => button.aria_description(detail.clone()).child(
						View()
							.class(appearance.class(Part::RowText))
							.aria_hidden(true)
							.child(Text(organization.name))
							.child(Text(detail).class(appearance.class(Part::MenuDetail))),
					),
					None => button.child(Text(organization.name).aria_hidden(true)),
				}
			}))
			.children((self.personal && active.is_some()).then(|| {
				let switched = switched.clone();
				item(messages.personal_account(), !busy, move || {
					state.choose(None, switched.clone());
				})
			}))
			.children(self.invitations(state, busy))
			.children(self.suggestions(state, busy))
			.children(self.create.then(|| {
				item(messages.create_organization(), !busy, move || {
					state.open.set(false);
					state.creating.set(true);
				})
			}))
			.children(state.asked.get().map(|asked| {
				Alert(match asked {
					Asked::Needs(organization, need) => {
						messages.organization_asks(&organization, &need)
					}
					Asked::Joined(organization, need) => messages.joined_but(&organization, &need),
				})
				.class(appearance.class(Part::Alert))
			}))
			.children(problem(state.problem.get()))
	}

	/// The invitations waiting for the person, each with "Join".
	fn invitations(&self, state: SwitcherState, busy: bool) -> Vec<Element> {
		let appearance = use_appearance();
		let messages = use_messages();
		let invitations: Vec<PendingInvitation> = state.invitations.data().unwrap_or_default();

		if invitations.is_empty() {
			return Vec::new();
		}

		let title = Text(messages.my_invitations_title()).class(appearance.class(Part::MenuDetail));
		let rows = invitations.into_iter().map(|invitation| {
			let switched = self.switched.clone();
			let id = invitation.id;
			View()
				.class(appearance.class(Part::MenuHeader))
				.child(
					logo(invitation.image_url.as_deref(), &invitation.organization)
						.aria_hidden(true),
				)
				.child(
					View()
						.class(appearance.class(Part::RowText))
						.child(
							Text(invitation.organization.clone())
								.class(appearance.class(Part::MenuTitle)),
						)
						.child(
							Text(messages.invited_as(&invitation.role))
								.class(appearance.class(Part::MenuDetail)),
						),
				)
				.child(
					Button(messages.join())
						.enabled(!busy)
						.aria_description(invitation.organization)
						.on_press(move || state.join(id, switched.clone()))
						.class(appearance.class(Part::SecondaryButton)),
				)
		});

		std::iter::once(title).chain(rows).collect()
	}

	/// The organizations the person's address lets them join, each with
	/// "Join" or "Request to join", or "Requested" once they asked.
	fn suggestions(&self, state: SwitcherState, busy: bool) -> Vec<Element> {
		let appearance = use_appearance();
		let messages = use_messages();
		let suggestions: Vec<OrganizationSuggestion> = state.suggestions.data().unwrap_or_default();

		if suggestions.is_empty() {
			return Vec::new();
		}

		let title = Text(messages.suggestions_title()).class(appearance.class(Part::MenuDetail));
		let rows = suggestions.into_iter().map(|suggestion| {
			let switched = self.switched.clone();
			let id = suggestion.organization_id;
			let action = if suggestion.requested {
				badge(messages.requested_badge())
			} else {
				let name = suggestion.organization.clone();
				Button(match suggestion.enrollment {
					DomainEnrollment::AutomaticInvitation => messages.join(),
					_ => messages.request_to_join(),
				})
				.enabled(!busy)
				.aria_description(suggestion.organization.clone())
				.on_press(move || state.join_suggested(id, &name, switched.clone()))
				.class(appearance.class(Part::SecondaryButton))
			};

			View()
				.class(appearance.class(Part::MenuHeader))
				.child(
					logo(suggestion.image_url.as_deref(), &suggestion.organization)
						.aria_hidden(true),
				)
				.child(
					View()
						.class(appearance.class(Part::RowText))
						.child(
							Text(suggestion.organization).class(appearance.class(Part::MenuTitle)),
						)
						.child(
							Text(messages.suggested_for(&suggestion.domain))
								.class(appearance.class(Part::MenuDetail)),
						),
				)
				.child(action)
		});
		let requested = state.requested.get().map(|organization| {
			Status(messages.join_requested(&organization)).class(appearance.class(Part::Notice))
		});

		std::iter::once(title)
			.chain(rows)
			.chain(requested)
			.collect()
	}

	/// The organization page, in a dialog over the screen. Leaving the
	/// organization or deleting it there closes it.
	fn profile_dialog(&self, state: SwitcherState) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let managing = state.managing.get();
		let dialog = Modal(managing)
			.class(appearance.class(Part::Overlay))
			.aria_label(messages.organization_title())
			.on_dismiss(move || state.managing.set(false));

		if !managing {
			return dialog;
		}

		let mut profile = self.profile.clone();
		let theirs = profile.left.take();
		profile.left = Some(Arc::new(move || {
			state.managing.set(false);
			if let Some(theirs) = &theirs {
				theirs();
			}
		}));

		dialog.child(
			View()
				.class(appearance.class(Part::Dialog))
				.child(
					Button(messages.close())
						.on_press(move || state.managing.set(false))
						.class(appearance.class(Part::DialogClose)),
				)
				.child(
					ScrollView()
						.class("w-full shrink")
						.child(profile.into_view()),
				),
		)
	}

	/// Making an organization, in a dialog over the screen.
	fn dialog(&self, state: SwitcherState) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let creating = state.creating.get();
		let dialog = Modal(creating)
			.class(appearance.class(Part::Overlay))
			.aria_label(messages.create_organization())
			.on_dismiss(move || state.cancel());

		if !creating {
			return dialog;
		}

		let switched = self.switched.clone();
		let send = {
			let switched = switched.clone();
			move || state.create(switched.clone())
		};
		let name_label = messages.organization_name_label();
		let slug_label = messages.organization_slug_label();
		let sending = state.create.is_pending();
		let ready = !sending && state.name.with(|name| !name.trim().is_empty());

		dialog.child(
			View()
				.class(appearance.class(Part::Card))
				.child(
					View()
						.class(appearance.class(Part::Header))
						.child(
							Heading(2, messages.create_organization())
								.class(appearance.class(Part::Title)),
						)
						.child(
							Text(messages.create_organization_description())
								.class(appearance.class(Part::Subtitle)),
						),
				)
				.child(
					View()
						.class(appearance.class(Part::Form))
						.child(field(
							name_label.clone(),
							TextInput()
								.aria_label(name_label)
								.aria_required(true)
								.autocomplete("organization")
								.value(state.name.get_untracked())
								.on_change(move |text| state.name.set(text.to_owned()))
								.submit_label(SubmitLabel::Go)
								.on_key(on_enter(send.clone()))
								.class(appearance.class(Part::Input)),
						))
						.child(field(
							slug_label.clone(),
							View()
								.class(appearance.class(Part::Field))
								.child(
									TextInput()
										.aria_label(slug_label)
										.autocomplete("off")
										.value(state.slug.get_untracked())
										.on_change(move |text| state.slug.set(text.to_owned()))
										.submit_label(SubmitLabel::Go)
										.on_key(on_enter(send.clone()))
										.class(appearance.class(Part::Input)),
								)
								.child(
									Text(messages.organization_slug_hint())
										.class(appearance.class(Part::Hint)),
								),
						))
						.children(problem(state.create.error()))
						.child(
							Button(if sending {
								messages.working()
							} else {
								messages.create()
							})
							.enabled(ready)
							.aria_busy(sending)
							.on_press(send)
							.class(appearance.class(Part::PrimaryButton)),
						)
						.child(
							Button(messages.cancel())
								.enabled(!sending)
								.on_press(move || state.cancel())
								.class(appearance.class(Part::SecondaryButton)),
						),
				),
		)
	}
}

impl From<OrganizationSwitcher> for Element {
	fn from(switcher: OrganizationSwitcher) -> Self {
		switcher.render()
	}
}

impl IntoView for OrganizationSwitcher {
	fn into_view(self) -> Element {
		self.render()
	}
}

/// What an organization's sign-in policy asks of the session before it
/// works there, with the words that say so.
#[derive(Clone)]
struct Asks {
	organization: String,
	need: OrganizationNeed,
	/// The organization and what it asks, for the dialog that asks for it.
	why: String,
}

/// What an organization asks that the menu says, since it can't be done
/// from there.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Asked {
	/// Choosing it: a second step the account hasn't set up.
	Needs(String, OrganizationNeed),
	/// Joining it went through, but the session doesn't work there yet.
	Joined(String, OrganizationNeed),
}

/// An entry in the menu.
fn item(label: String, enabled: bool, press: impl Fn() + Send + Sync + 'static) -> Element {
	Button(label)
		.enabled(enabled)
		.on_press(press)
		.class(use_appearance().class(Part::MenuItem))
}

/// The switcher's state, made once under the app's root owner (see
/// [`screens`]) so its queries outlive any one render.
#[derive(Clone, Copy)]
pub(crate) struct SwitcherState {
	session: QueryHandle<Option<PublicSession>, ErrorResponse>,
	active: QueryHandle<Option<ActiveOrganization>, ErrorResponse>,
	organizations: QueryHandle<Vec<OrganizationInfo>, ErrorResponse>,
	invitations: QueryHandle<Vec<PendingInvitation>, ErrorResponse>,
	suggestions: QueryHandle<Vec<OrganizationSuggestion>, ErrorResponse>,
	choose: MutationHandle<Option<Id<Organization>>, Option<ActiveOrganization>, ErrorResponse>,
	create: MutationHandle<CreateOrganization, OrganizationInfo, ErrorResponse>,
	join: MutationHandle<Id<Invitation>, OrganizationInfo, ErrorResponse>,
	join_suggested: MutationHandle<Id<Organization>, JoinOutcome, ErrorResponse>,
	/// Signs in through an organization's single sign-on, which its policy
	/// asks for, by the provider's ID.
	sso: MutationHandle<String, (), ErrorResponse>,
	/// Asks for a second step, or a fresh sign-in, an organization's
	/// policy wants.
	proof: Proof,
	/// Whether the menu is open.
	open: RwSignal<bool>,
	/// Whether the dialog that makes an organization is open.
	creating: RwSignal<bool>,
	/// Whether the organization page is open in a dialog.
	managing: RwSignal<bool>,
	name: RwSignal<String>,
	slug: RwSignal<String>,
	/// Why choosing or joining failed.
	problem: RwSignal<Option<ErrorResponse>>,
	/// The organization the person just asked to join.
	requested: RwSignal<Option<String>>,
	/// What an organization asks that the person must do elsewhere.
	asked: RwSignal<Option<Asked>>,
}

impl SwitcherState {
	/// Made in the owner that holds the `QueryClient`. The active
	/// organization loads while someone is signed in, and the menu's lists
	/// while it's open.
	pub(crate) fn new() -> Self {
		let session = use_auth();
		let signed_in = move || matches!(session.data(), Some(Some(_)));
		let open = RwSignal::new(false);
		let creating = RwSignal::new(false);
		let managing = RwSignal::new(false);
		let listing = move || signed_in() && open.get();
		let factors: QueryHandle<MfaStatus, ErrorResponse> = use_query_with(
			mfa(),
			|| (),
			QueryObserverOptions::default().with_enabled(listing),
		);
		// Signed out some other way: the menu and the dialog close, so the
		// next person doesn't find them open.
		Effect::new_isomorphic(move |_| {
			if matches!(session.data(), Some(None)) {
				open.set(false);
				creating.set(false);
				managing.set(false);
			}
		});

		Self {
			session,
			active: use_query_with(
				active_organization(),
				|| (),
				QueryObserverOptions::default().with_enabled(signed_in),
			),
			organizations: use_query_with(
				organizations(),
				|| (),
				QueryObserverOptions::default().with_enabled(listing),
			),
			invitations: use_query_with(
				my_invitations(),
				|| (),
				QueryObserverOptions::default().with_enabled(listing),
			),
			suggestions: use_query_with(
				organization_suggestions(),
				|| (),
				QueryObserverOptions::default().with_enabled(listing),
			),
			choose: use_mutation(choose_organization()),
			create: use_mutation(create_organization()),
			join: use_mutation(accept_my_invitation()),
			join_suggested: use_mutation(join_organization()),
			sso: use_mutation(sign_in_through_organization()),
			proof: Proof::new(factors),
			open,
			creating,
			managing,
			name: RwSignal::new(String::new()),
			slug: RwSignal::new(String::new()),
			problem: RwSignal::new(None),
			requested: RwSignal::new(None),
			asked: RwSignal::new(None),
		}
	}

	fn is_busy(&self) -> bool {
		self.choose.is_pending()
			|| self.create.is_pending()
			|| self.join.is_pending()
			|| self.join_suggested.is_pending()
			|| self.sso.is_pending()
	}

	/// Has the session work in `organization`, after what its sign-in
	/// policy `asks`, if anything: its single sign-on, which leaves the
	/// page; a second step, then choosing it; or signing in again.
	fn enter(
		&self,
		organization: Id<Organization>,
		asks: Option<Asks>,
		switched: Option<Switched>,
	) {
		let Some(asks) = asks else {
			self.choose(Some(organization), switched);

			return;
		};

		if self.is_busy() {
			return;
		}

		let this = *self;
		self.problem.set(None);
		self.asked.set(None);

		match asks.need {
			OrganizationNeed::SingleSignOn { provider, .. } => self.sso.mutate_with(
				provider,
				MutateCallbacks::new().on_error(move |args| this.problem.set(Some(args.error))),
			),
			OrganizationNeed::SecondStep { enrolled: true } => {
				self.open.set(false);
				self.proof.step_up_for(asks.why, move || {
					this.choose(Some(organization), switched.clone());
				});
			}
			OrganizationNeed::SignInAgain { .. } => {
				self.open.set(false);
				self.proof.sign_in_again_for(asks.why);
			}
			need => self.asked.set(Some(Asked::Needs(asks.organization, need))),
		}
	}

	/// Has the session work in `organization`, or in none, then closes the
	/// menu.
	fn choose(&self, organization: Option<Id<Organization>>, switched: Option<Switched>) {
		if self.is_busy() {
			return;
		}

		let this = *self;
		self.problem.set(None);
		self.choose.mutate_with(
			organization,
			MutateCallbacks::new()
				.on_success(move |args| {
					this.open.set(false);
					if let Some(switched) = switched {
						switched(args.data);
					}
				})
				.on_error(move |args| this.problem.set(Some(args.error))),
		);
	}

	/// Joins the organization of one of the person's invitations, which
	/// the session then works in.
	fn join(&self, invitation: Id<Invitation>, switched: Option<Switched>) {
		if self.is_busy() {
			return;
		}

		let this = *self;
		self.problem.set(None);
		self.asked.set(None);
		self.join.mutate_with(
			invitation,
			MutateCallbacks::new()
				.on_success(move |args| this.joined(args.data, switched.as_ref()))
				.on_error(move |args| this.problem.set(Some(args.error))),
		);
	}

	/// Joins an organization the person's address lets them join, which the
	/// session then works in; or asks to, and says so.
	fn join_suggested(
		&self,
		organization: Id<Organization>,
		name: &str,
		switched: Option<Switched>,
	) {
		if self.is_busy() {
			return;
		}

		let this = *self;
		let name = name.to_owned();
		self.problem.set(None);
		self.requested.set(None);
		self.asked.set(None);
		self.join_suggested.mutate_with(
			organization,
			MutateCallbacks::new()
				.on_success(move |args| match args.data {
					JoinOutcome::Joined { organization } => {
						this.joined(organization, switched.as_ref());
					}
					JoinOutcome::Requested => this.requested.set(Some(name.clone())),
				})
				.on_error(move |args| this.problem.set(Some(args.error))),
		);
	}

	/// After joining `organization`: the session works in it, and the menu
	/// closes, unless its sign-in policy asks more first, which the menu
	/// then says.
	fn joined(&self, organization: OrganizationInfo, switched: Option<&Switched>) {
		if let Some(need) = organization.needs.clone() {
			self.asked.set(Some(Asked::Joined(organization.name, need)));

			return;
		}

		self.open.set(false);

		if let Some(switched) = switched {
			switched(Some(ActiveOrganization::from(organization)));
		}
	}

	/// Makes the organization the dialog describes, which the session then
	/// works in.
	fn create(&self, switched: Option<Switched>) {
		let name = self.name.get_untracked();

		if self.create.is_pending() || name.trim().is_empty() {
			return;
		}

		let slug =
			Some(self.slug.get_untracked().trim().to_owned()).filter(|slug| !slug.is_empty());
		let this = *self;
		self.create.mutate_with(
			CreateOrganization { name, slug },
			MutateCallbacks::new().on_success(move |args| {
				this.creating.set(false);
				this.name.set(String::new());
				this.slug.set(String::new());
				if let Some(switched) = switched {
					switched(Some(ActiveOrganization::from(args.data)));
				}
			}),
		);
	}

	/// Closes the dialog, keeping nothing typed.
	fn cancel(&self) {
		if self.create.is_pending() {
			return;
		}

		self.creating.set(false);
		self.name.set(String::new());
		self.slug.set(String::new());
		self.create.reset();
	}
}

//! The organization page: the organization the session works in, on a
//! General page and a Members page, beside any pages the app adds.

use std::sync::Arc;

use leptoskit_auth::ActiveOrganization;
use leptoskit_auth::ErrorResponse;
use leptoskit_auth::MemberInfo;
use leptoskit_auth::PublicSession;
use leptoskit_auth::READ_MEMBERS;
use leptoskit_auth::SetupParts;
use leptoskit_auth::client::active_organization;
use leptoskit_auth::client::mfa;
use leptoskit_auth::client::use_auth;
use leptoskit_native::Element;
use leptoskit_native::IntoView;
use leptoskit_native::Role;
use leptoskit_native::components::Heading;
use leptoskit_native::components::Status;
use leptoskit_native::components::Text;
use leptoskit_native::components::View;
use leptoskit_query::QueryHandle;
use leptoskit_query::QueryObserverOptions;
use leptoskit_query::use_query_with;
use leptoskit_reactive::Effect;
use leptoskit_reactive::Get;
use leptoskit_reactive::RwSignal;
use leptoskit_reactive::Set;
use leptoskit_reactive::Signal;

use super::Then;
use super::directory::DirectoryState;
use super::domains::DomainsState;
use super::general::GeneralState;
use super::logo;
use super::members::MembersState;
use super::policy::PolicyState;
use super::setup_link::SetupLinkState;
use super::sso::SsoState;
use crate::Element as Part;
use crate::parts::unloaded;
use crate::proof::Proof;
use crate::screens;
use crate::use_appearance;
use crate::use_messages;

/// Draws one of the app's pages.
type Render = Arc<dyn Fn(&ActiveOrganization) -> Element + Send + Sync>;

/// Draws something before a member, such as their picture.
pub(super) type MemberMark = Arc<dyn Fn(&MemberInfo) -> Option<Element> + Send + Sync>;

/// Draws what takes the place of the logo's address on General.
pub(super) type LogoField = Arc<dyn Fn(&ActiveOrganization) -> Option<Element> + Send + Sync>;

/// The app's own logo for the organization, and its own way to change it.
#[derive(Clone)]
pub(super) struct AppLogo {
	/// The logo, wherever the page shows one.
	pub(super) mark: Render,
	/// What takes the place of the logo's address on General, for those
	/// who may change the organization.
	pub(super) field: LogoField,
}

/// The organization page, like Clerk's `<OrganizationProfile />`: the
/// organization the session works in, on a General page with its name,
/// short name and logo, its verified domains, its single sign-on and
/// directory sync, and a setup link that lets its IT admin set them up
/// (for those who may set them up), leaving it, and (for owners) deleting
/// it, and a Members page with who's in it and their roles, the requests
/// to join from people at its domains, inviting more people by email, and
/// the invitations no one has answered yet. Each person sees and changes
/// what their role lets them, and one whose role doesn't show them who's
/// in it (`members:read`) has no Members page; deleting, setting up single
/// sign-on, making a directory token, and making a setup link ask them to
/// prove it's them ("Confirm it's you") first.
///
/// It shows the organization chosen with
/// [`OrganizationSwitcher`](crate::OrganizationSwitcher), and asks for one
/// while the session works in none. It reads the app's
/// [`Appearance`](crate::Appearance) and [`Messages`](crate::Messages), and
/// needs [`provide`](crate::provide) when the app starts.
///
/// ```ignore
/// use leptoskit::auth_ui::OrganizationProfile;
///
/// fn organization() -> Element {
/// 	OrganizationProfile::new()
/// 		.page("Billing", |organization| billing(organization.id))
/// 		.on_left(|| navigate("/"))
/// 		.into_view()
/// }
/// ```
#[derive(Clone, Default)]
pub struct OrganizationProfile {
	pages: Vec<AppPage>,
	pub(super) left: Option<Then>,
	kept: Option<String>,
	stays: Option<String>,
	logo: Option<AppLogo>,
	member_mark: Option<MemberMark>,
}

/// A page the app adds after General and Members.
#[derive(Clone)]
struct AppPage {
	label: String,
	render: Render,
}

impl OrganizationProfile {
	/// The page, for the organization the session works in.
	#[must_use]
	pub fn new() -> Self {
		Self::default()
	}

	/// Adds a page of the app's own, such as "Billing", after Members.
	/// `render` draws it for the organization when it's chosen.
	#[must_use]
	pub fn page(
		mut self,
		label: impl Into<String>,
		render: impl Fn(&ActiveOrganization) -> Element + Send + Sync + 'static,
	) -> Self {
		self.pages.push(AppPage {
			label: label.into(),
			render: Arc::new(render),
		});
		self
	}

	/// What happens once the person has left the organization or deleted
	/// it, such as going home. Without it, the page asks them to choose
	/// another.
	#[must_use]
	pub fn on_left(mut self, then: impl Fn() + Send + Sync + 'static) -> Self {
		self.left = Some(Arc::new(then));
		self
	}

	/// Keeps the organization from being deleted on this page: its owner
	/// reads `why` where the button would be, such as "It goes when you
	/// delete your account." for an organization that belongs to its
	/// owner's account.
	#[must_use]
	pub fn undeletable(mut self, why: impl Into<String>) -> Self {
		self.kept = Some(why.into());
		self
	}

	/// Draws the organization's logo with the app's `mark` wherever the
	/// page shows it, and puts the app's `field` in place of the logo's
	/// address on General: for an app that keeps logos itself, such as
	/// pictures people upload. `field` is drawn for those who may change
	/// the organization, and draws nothing where it answers `None`.
	#[must_use]
	pub fn logo(
		mut self,
		mark: impl Fn(&ActiveOrganization) -> Element + Send + Sync + 'static,
		field: impl Fn(&ActiveOrganization) -> Option<Element> + Send + Sync + 'static,
	) -> Self {
		self.logo = Some(AppLogo {
			mark: Arc::new(mark),
			field: Arc::new(field),
		});
		self
	}

	/// Draws `mark` before each member on the Members page, such as their
	/// picture; nothing where it answers `None`.
	#[must_use]
	pub fn member_mark(
		mut self,
		mark: impl Fn(&MemberInfo) -> Option<Element> + Send + Sync + 'static,
	) -> Self {
		self.member_mark = Some(Arc::new(mark));
		self
	}

	/// Keeps the person from leaving the organization on this page: they
	/// read `why` where the button would be, such as "You're its only
	/// owner: make someone else an owner first." when the server would
	/// refuse them.
	#[must_use]
	pub fn unleavable(mut self, why: impl Into<String>) -> Self {
		self.stays = Some(why.into());
		self
	}

	fn render(&self) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let state = screens::organization_profile();
		let root = View().class(appearance.class(Part::Root));

		match state.session.data() {
			Some(Some(_)) => {}
			Some(None) => {
				return root
					.child(Status(messages.signed_out()).class(appearance.class(Part::Empty)));
			}
			None => {
				let session = state.session;
				return root.child(unloaded(state.session.error(), move || {
					drop(session.refetch());
				}));
			}
		}

		let organization = match (state.active.data(), state.active.error()) {
			(Some(Some(organization)), _) => organization,
			(Some(None), _) => {
				return root.child(
					Status(messages.no_organization()).class(appearance.class(Part::Empty)),
				);
			}
			(None, error) => {
				let active = state.active;
				return root.child(unloaded(error, move || drop(active.refetch())));
			}
		};

		// Someone whose role doesn't show them who's in it has no Members
		// page, and the app's pages come after General.
		let sees_members = organization.can(READ_MEMBERS);
		let before = 1 + usize::from(sees_members);
		let labels: Vec<String> = [messages.general_page()]
			.into_iter()
			.chain(sees_members.then(|| messages.members_page()))
			.chain(self.pages.iter().map(|page| page.label.clone()))
			.collect();
		let showing = state.showing.get().min(labels.len() - 1);

		let page = match showing {
			GENERAL => state.general.view(
				&organization,
				state.setup(&organization),
				self.left.as_ref(),
				self.logo.as_ref(),
				self.kept.as_deref(),
				self.stays
					.clone()
					.or_else(|| {
						state
							.members
							.only_owner(&organization)
							.then(|| messages.leave_organization_only_owner())
					})
					.as_deref(),
			),

			MEMBERS if sees_members => state.members.view(&organization, self.member_mark.as_ref()),
			other => vec![(self.pages[other - before].render)(&organization)],
		};

		root.child(
			View()
				.class(appearance.class(Part::Page))
				.child(state.sidebar(&organization, self.logo.as_ref(), &labels, showing))
				.child(
					View()
						.class(appearance.class(Part::PageBody))
						.role(Role::TabPanel)
						.id("organization-section")
						.aria_label(labels[showing].clone())
						.child(
							Heading(2, labels[showing].clone())
								.class(appearance.class(Part::Title)),
						)
						.children(page),
				),
		)
		.child(state.proof.view())
	}
}

impl From<OrganizationProfile> for Element {
	fn from(profile: OrganizationProfile) -> Self {
		profile.render()
	}
}

impl IntoView for OrganizationProfile {
	fn into_view(self) -> Element {
		self.render()
	}
}

/// The General page's place in the navigation.
const GENERAL: usize = 0;
/// The Members page's place in the navigation, for those who see it.
const MEMBERS: usize = 1;

/// The organization page's state, made once under the app's root owner
/// (see [`screens`]) so its queries outlive any one render.
#[derive(Clone, Copy)]
pub(crate) struct ProfileState {
	session: QueryHandle<Option<PublicSession>, ErrorResponse>,
	active: QueryHandle<Option<ActiveOrganization>, ErrorResponse>,
	proof: Proof,
	general: GeneralState,
	domains: DomainsState,
	sso: SsoState,
	policy: PolicyState,
	directory: DirectoryState,
	setup_link: SetupLinkState,
	members: MembersState,
	showing: RwSignal<usize>,
	/// The chosen section's tab, which takes focus when the arrow keys
	/// choose another.
	tab_focus: leptoskit_native::FocusRequest,
}

impl ProfileState {
	/// Made in the owner that holds the `QueryClient`. The organization
	/// loads while someone is signed in, and its members while the Members
	/// page shows.
	pub(crate) fn new() -> Self {
		let session = use_auth();
		let showing = RwSignal::new(GENERAL);
		let signed_in = move || matches!(session.data(), Some(Some(_)));
		let active = use_query_with(
			active_organization(),
			|| (),
			QueryObserverOptions::default().with_enabled(signed_in),
		);
		let mfa = use_query_with(
			mfa(),
			|| (),
			QueryObserverOptions::default().with_enabled(signed_in),
		);
		let proof = Proof::new(mfa);
		let general = GeneralState::new(proof);
		let working_in = Signal::derive(move || active.data().flatten());

		let on_general = move || signed_in() && showing.get() == GENERAL;
		let domains = DomainsState::new(working_in, on_general);
		let sso = SsoState::new(proof, working_in, on_general);
		let policy = PolicyState::new(proof, working_in, on_general);
		let directory = DirectoryState::new(proof, working_in, on_general);
		let setup_link = SetupLinkState::new(proof, working_in, on_general);
		// An owner's General page needs the members too, to tell whether
		// they're the only owner, who can't leave.
		let members = MembersState::new(active, move || {
			signed_in()
				&& active.data().flatten().is_some_and(|organization| {
					organization.can(READ_MEMBERS)
						&& (showing.get() == MEMBERS
							|| (showing.get() == GENERAL
								&& organization.role == leptoskit_auth::OWNER_ROLE))
				})
		});
		// Another organization: nothing typed for the last one stays.
		let shown = RwSignal::new(None);
		Effect::new_isomorphic(move |_| {
			let now = active.data().flatten().map(|organization| organization.id);

			if shown.get() != now {
				shown.set(now);
				general.reset();
				domains.reset();
				sso.reset();
				policy.reset();
				directory.reset();
				setup_link.reset();
				members.reset();
			}
		});

		Self {
			session,
			active,
			proof,
			general,
			domains,
			sso,
			policy,
			directory,
			setup_link,
			members,
			showing,
			tab_focus: leptoskit_native::FocusRequest::new(),
		}
	}

	/// The General page's sections that set the organization up: its
	/// domains, single sign-on, how its members sign in, and directory
	/// sync, for those who may, and the link that lets its IT admin set up
	/// what of them the server offers.
	fn setup(&self, organization: &ActiveOrganization) -> Vec<Element> {
		let domains = self.domains.view(organization);
		let sso = self.sso.view(organization);
		let policy = self.policy.view(organization);
		let directory = self.directory.view(organization);
		let available = SetupParts {
			domains: domains.is_some(),
			sso: sso.is_some(),
			directory: directory.is_some(),
		};
		let link = self.setup_link.view(organization, available);

		[domains, sso, policy, directory, link]
			.into_iter()
			.flatten()
			.collect()
	}

	/// The directory sync section, for a test to show what a change that
	/// never runs there would.
	#[cfg(test)]
	pub(super) fn directory(&self) -> DirectoryState {
		self.directory
	}

	/// The setup link section, for the same.
	#[cfg(test)]
	pub(super) fn setup_link(&self) -> SetupLinkState {
		self.setup_link
	}

	/// The organization's logo and name, and the navigation between pages.
	fn sidebar(
		&self,
		organization: &ActiveOrganization,
		app_logo: Option<&AppLogo>,
		labels: &[String],
		showing: usize,
	) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let title = messages.organization_title();
		// Tabs, not a navigation landmark: they choose which section the
		// page shows, and the page's heading already names it.
		let navigation = crate::parts::section_tabs(
			title.clone(),
			labels,
			showing,
			self.showing,
			self.tab_focus,
			"organization-section",
		);

		View()
			.class(appearance.class(Part::Sidebar))
			.child(
				View()
					.class(appearance.class(Part::SidebarHeader))
					.child(Heading(1, title).class(appearance.class(Part::Title)))
					.child(
						View()
							.class(appearance.class(Part::MenuHeader))
							.child(
								app_logo
									.map_or_else(
										|| {
											logo(
												organization.image_url.as_deref(),
												&organization.name,
											)
										},
										|app_logo| (app_logo.mark)(organization),
									)
									.aria_hidden(true),
							)
							.child(
								Text(organization.name.clone())
									.class(appearance.class(Part::Subtitle)),
							),
					),
			)
			.child(navigation)
	}
}

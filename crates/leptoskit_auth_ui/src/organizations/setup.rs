//! The page a setup link opens, where an organization's IT admin sets up
//! what the link covers (its domains, single sign-on, or directory sync)
//! without joining it, then says they're done.

use leptoskit_auth::ActiveOrganization;
use leptoskit_auth::ErrorResponse;
use leptoskit_auth::Organization;
use leptoskit_auth::PublicSession;
use leptoskit_auth::SetupAccess;
use leptoskit_auth::SetupInvitation;
use leptoskit_auth::client::claim_setup_link;
use leptoskit_auth::client::finish_setup;
use leptoskit_auth::client::mfa;
use leptoskit_auth::client::setup_invitation;
use leptoskit_auth::client::use_auth;
use leptoskit_db::Id;
use leptoskit_native::Element;
use leptoskit_native::FocusRequest;
use leptoskit_native::IntoView;
use leptoskit_native::Role;
use leptoskit_native::components::Alert;
use leptoskit_native::components::Button;
use leptoskit_native::components::Heading;
use leptoskit_native::components::Status;
use leptoskit_native::components::Text;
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
use leptoskit_reactive::Signal;

use super::Then;
use super::directory::DirectoryState;
use super::domains::DomainsState;
use super::logo;
use super::sso::SsoState;
use crate::Element as Part;
use crate::SignIn;
use crate::parts::problem;
use crate::parts::section;
use crate::parts::unloaded;
use crate::proof::Proof;
use crate::screens;
use crate::sign_in::footer;
use crate::sign_in::header;
use crate::use_appearance;
use crate::use_messages;

/// The page a setup link opens, for the organization's IT admin, as other
/// auth services' setup links open theirs: who sent it, for which
/// organization, and what it sets up, then Start, then the organization's
/// domains, single sign-on, or directory sync, as far as the link covers
/// them, and "I'm done", which ends the link. Someone signed out sees the
/// link above [`SignIn`], and signing in (or up) brings them back to Start.
///
/// Opening the link doesn't make them a member: they see only what it sets
/// up, they can't remove the organization's domains or choose who joins
/// through them, and it stops working after seven days, when an owner ends
/// it, or when they say they're done. Setting up single sign-on or a
/// directory token asks them to prove it's them ("Confirm it's you") first.
///
/// Mount it at the server's `setup_page` (`/setup` by default), with the
/// link's `?setup=` parameter.
///
/// ```ignore
/// use leptoskit::auth_ui::OrganizationSetup;
///
/// fn setup(route: &SetupRoute) -> Element {
/// 	OrganizationSetup::new(route.setup.as_deref())
/// 		.on_done(|| navigate("/"))
/// 		.into_view()
/// }
/// ```
#[derive(Clone, Default)]
pub struct OrganizationSetup {
	token: Option<String>,
	done: Option<Then>,
}

impl OrganizationSetup {
	/// The page for the link whose `setup` parameter is `token`.
	#[must_use]
	pub fn new(token: Option<&str>) -> Self {
		Self {
			token: token
				.map(str::trim)
				.filter(|token| !token.is_empty())
				.map(str::to_owned),
			done: None,
		}
	}

	/// What happens once the IT admin says they're done, such as going
	/// home. Either way, the page says they're done.
	#[must_use]
	pub fn on_done(mut self, then: impl Fn() + Send + Sync + 'static) -> Self {
		self.done = Some(std::sync::Arc::new(then));
		self
	}

	fn render(&self) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let state = screens::organization_setup();
		state.open_link(self.token.as_deref());
		let root = View().class(appearance.class(Part::Root));

		let Some(token) = self.token.clone() else {
			return root.child(card(
				messages.setup_title(None),
				None,
				Alert(messages.setup_missing()).class(appearance.class(Part::Alert)),
			));
		};

		if let Some(organization) = state.finished.get() {
			return root.child(card(
				messages.setup_title(Some(&organization)),
				None,
				Status(messages.setup_finished(&organization))
					.tab_index(-1)
					.focus_on(state.finished_focus)
					.class(appearance.class(Part::Notice)),
			));
		}

		let invitation = match (state.invitation.data(), state.invitation.error()) {
			(Some(invitation), _) => invitation,

			(None, Some(error)) if error.error == "not_found" => {
				return root.child(card(
					messages.setup_title(None),
					None,
					Alert(messages.setup_ended()).class(appearance.class(Part::Alert)),
				));
			}

			(None, error) => {
				let query = state.invitation;
				return root.child(card(
					messages.setup_title(None),
					None,
					unloaded(error, move || drop(query.refetch())),
				));
			}
		};

		let title = messages.setup_title(Some(&invitation.organization));

		match state.session.data() {
			Some(Some(_)) => {}
			Some(None) => {
				return root
					.child(card(
						title,
						Some(&invitation),
						Status(messages.setup_sign_in(
							invitation.email.as_ref().map(|address| address.as_str()),
						))
						.class(appearance.class(Part::Notice)),
					))
					.child(SignIn::new().into_view());
			}
			None => {
				let session = state.session;
				return root.child(unloaded(state.session.error(), move || {
					drop(session.refetch());
				}));
			}
		}

		match &invitation.access {
			Some(access) => root
				.child(state.setting_up(&invitation, access, self.done.clone()))
				.child(state.proof.view()),
			None if invitation.claimed => root.child(card(
				title,
				Some(&invitation),
				Alert(messages.setup_taken()).class(appearance.class(Part::Alert)),
			)),
			None => root
				.child(state.start(&invitation, token))
				.children(footer()),
		}
	}
}

impl From<OrganizationSetup> for Element {
	fn from(setup: OrganizationSetup) -> Self {
		setup.render()
	}
}

impl IntoView for OrganizationSetup {
	fn into_view(self) -> Element {
		self.render()
	}
}

/// A card under its own title, saying who asked the IT admin to set up
/// what once it knows.
fn card(title: String, invitation: Option<&SetupInvitation>, body: Element) -> Element {
	let appearance = use_appearance();
	let messages = use_messages();
	let asked = invitation.map_or_else(String::new, |invitation| {
		messages.setup_invited(
			invitation.invited_by.as_ref().map(|email| email.as_str()),
			&invitation.organization,
			&messages.setup_parts(invitation.parts),
		)
	});

	View()
		.class(appearance.class(Part::Card))
		.children(invitation.map(|invitation| {
			logo(invitation.image_url.as_deref(), &invitation.organization).aria_hidden(true)
		}))
		.child(header(title, Text(asked)))
		.child(body)
}

/// The setup page's state, made once and kept.
#[derive(Clone, Copy)]
pub(crate) struct SetupState {
	session: QueryHandle<Option<PublicSession>, ErrorResponse>,
	/// The token from the page's link.
	token: RwSignal<Option<String>>,
	invitation: QueryHandle<SetupInvitation, ErrorResponse>,
	claim: MutationHandle<String, SetupAccess, ErrorResponse>,
	finish: MutationHandle<Id<Organization>, (), ErrorResponse>,
	proof: Proof,
	domains: DomainsState,
	sso: SsoState,
	directory: DirectoryState,
	/// The organization the IT admin said they're done with.
	finished: RwSignal<Option<String>>,
	/// Focus on the page's title once the link opens, and on what's said
	/// once it's done: each takes the place of the button pressed.
	title_focus: FocusRequest,
	finished_focus: FocusRequest,
}

impl SetupState {
	/// Made in the owner that holds the `QueryClient`. The link loads
	/// signed out too, so the page can say what it's for, and again when
	/// someone signs in, since whether it's theirs changes.
	pub(crate) fn new() -> Self {
		let session = use_auth();
		let token = RwSignal::new(None::<String>);
		let signed_in = move || matches!(session.data(), Some(Some(_)));
		let invitation = use_query_with(
			setup_invitation(),
			move || token.get(),
			QueryObserverOptions::default(),
		);
		let access = Signal::derive(move || invitation.data().and_then(|link| link.access));
		let mfa = use_query_with(
			mfa(),
			|| (),
			QueryObserverOptions::default().with_enabled(signed_in),
		);
		let proof = Proof::new(mfa);
		let setting_up = move || signed_in() && access.get().is_some();

		let parts = move || invitation.data().map(|link| link.parts).unwrap_or_default();
		let domains = DomainsState::new(access, move || setting_up() && parts().domains);
		let sso = SsoState::new(proof, access, move || setting_up() && parts().sso);
		let directory =
			DirectoryState::new(proof, access, move || setting_up() && parts().directory);
		// Who's signed in decides whether the link is theirs: ask again
		// when that changes.
		let seen = RwSignal::new(None::<Option<Id<leptoskit_auth::Account>>>);
		Effect::new_isomorphic(move |_| {
			let Some(now) = session
				.data()
				.map(|session| session.map(|session| session.account_id))
			else {
				return;
			};
			let before = seen.get_untracked();
			seen.set(Some(now));

			if before.is_some_and(|before| before != now) && token.get_untracked().is_some() {
				drop(invitation.refetch());
			}
		});

		Self {
			session,
			token,
			invitation,
			claim: use_mutation(claim_setup_link()),
			finish: use_mutation(finish_setup()),
			proof,
			domains,
			sso,
			directory,
			finished: RwSignal::new(None),
			title_focus: FocusRequest::new(),
			finished_focus: FocusRequest::new(),
		}
	}

	/// Looks up the link, once per link.
	fn open_link(&self, token: Option<&str>) {
		if self.token.get_untracked().as_deref() != token {
			self.token.set(token.map(str::to_owned));
			self.finished.set(None);
			self.claim.reset();
			self.finish.reset();
			self.domains.reset();
			self.sso.reset();
			self.directory.reset();
		}
	}

	/// What the link asks, what opening it means, and Start.
	fn start(&self, invitation: &SetupInvitation, token: String) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let this = *self;
		let starting = self.claim.is_pending();

		card(
			messages.setup_title(Some(&invitation.organization)),
			Some(invitation),
			View()
				.class(appearance.class(Part::Form))
				.child(
					Text(messages.setup_not_joining(
						&invitation.organization,
						&messages.date(invitation.expires_at),
					))
					.class(appearance.class(Part::Hint)),
				)
				.children(problem(self.claim.error()))
				.child(
					Button(if starting {
						messages.working()
					} else {
						messages.setup_start()
					})
					.aria_busy(starting)
					.on_press(move || this.begin(token.clone()))
					.class(appearance.class(Part::PrimaryButton)),
				),
		)
	}

	/// Opens the link; the page then shows what it sets up.
	fn begin(&self, token: String) {
		if self.claim.is_pending() {
			return;
		}

		let title_focus = self.title_focus;
		self.claim.mutate_with(
			token,
			MutateCallbacks::new().on_success(move |_| title_focus.request()),
		);
	}

	/// The sections the link covers, and "I'm done".
	fn setting_up(
		&self,
		invitation: &SetupInvitation,
		access: &ActiveOrganization,
		done: Option<Then>,
	) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let parts = invitation.parts;
		let title = messages.setup_title(Some(&access.name));
		let sections = [
			parts.domains.then(|| self.domains.view(access)).flatten(),
			parts.sso.then(|| self.sso.view(access)).flatten(),
			parts
				.directory
				.then(|| self.directory.view(access))
				.flatten(),
		];

		View().class(appearance.class(Part::Page)).child(
			View()
				.class(appearance.class(Part::PageBody))
				.role(Role::Region)
				.aria_label(title.clone())
				.child(
					View()
						.class(appearance.class(Part::MenuHeader))
						.child(logo(access.image_url.as_deref(), &access.name).aria_hidden(true))
						.child(
							Heading(1, title)
								.tab_index(-1)
								.focus_on(self.title_focus)
								.class(appearance.class(Part::Title)),
						),
				)
				.child(
					Text(messages.setup_until(&messages.date(invitation.expires_at)))
						.class(appearance.class(Part::Subtitle)),
				)
				.children(sections.into_iter().flatten())
				.child(section(
					messages.setup_done_title(),
					messages.setup_done_description(),
					[self.finishing(access, done)],
				)),
		)
	}

	/// "I'm done", and why it failed.
	fn finishing(&self, access: &ActiveOrganization, done: Option<Then>) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let this = *self;
		let finishing = self.finish.is_pending();
		let organization = access.id;
		let name = access.name.clone();

		View()
			.class(appearance.class(Part::Form))
			.children(problem(self.finish.error()))
			.child(
				View().class(appearance.class(Part::RowActions)).child(
					Button(if finishing {
						messages.working()
					} else {
						messages.setup_done()
					})
					.aria_busy(finishing)
					.on_press(move || this.end(organization, name.clone(), done.clone()))
					.class(appearance.class(Part::PrimaryButton)),
				),
			)
	}

	/// Ends the link, then runs `done`, or says so.
	fn end(&self, organization: Id<Organization>, name: String, done: Option<Then>) {
		if self.finish.is_pending() {
			return;
		}

		let finished = self.finished;
		let finished_focus = self.finished_focus;
		self.finish.mutate_with(
			organization,
			MutateCallbacks::new().on_success(move |_| {
				finished.set(Some(name.clone()));
				finished_focus.request();

				if let Some(done) = &done {
					done();
				}
			}),
		);
	}

	/// Shows the page as it is once the IT admin is done, for a test.
	#[cfg(test)]
	pub(super) fn show_finished(&self, organization: &str) {
		self.finished.set(Some(organization.to_owned()));
	}
}

//! The page an invitation's link opens: who invited the person, to what,
//! and joining once they're signed in with the invited address.

use std::sync::Arc;

use leptoskit_auth::ActiveOrganization;
use leptoskit_auth::ErrorResponse;
use leptoskit_auth::Invitation;
use leptoskit_auth::OrganizationInfo;
use leptoskit_auth::OrganizationNeed;
use leptoskit_auth::PendingInvitation;
use leptoskit_auth::PublicSession;
use leptoskit_auth::client::accept_invitation;
use leptoskit_auth::client::decline_invitation;
use leptoskit_auth::client::invitation;
use leptoskit_auth::client::use_auth;
use leptoskit_db::Id;
use leptoskit_native::Element;
use leptoskit_native::FocusRequest;
use leptoskit_native::IntoView;
use leptoskit_native::components::Alert;
use leptoskit_native::components::Button;
use leptoskit_native::components::Status;
use leptoskit_native::components::Text;
use leptoskit_native::components::View;
use leptoskit_query::MutateCallbacks;
use leptoskit_query::MutationHandle;
use leptoskit_query::QueryHandle;
use leptoskit_query::QueryObserverOptions;
use leptoskit_query::SuccessArgs;
use leptoskit_query::use_mutation;
use leptoskit_query::use_query_with;
use leptoskit_reactive::Get;
use leptoskit_reactive::GetUntracked;
use leptoskit_reactive::RwSignal;
use leptoskit_reactive::Set;
use leptoskit_reactive::untrack;

use super::logo;
use crate::Element as Part;
use crate::SignIn;
use crate::parts::problem;
use crate::parts::unloaded;
use crate::screens;
use crate::sign_in::footer;
use crate::sign_in::header;
use crate::use_appearance;
use crate::use_messages;

/// Runs once the person has joined.
type Joined = Arc<dyn Fn(ActiveOrganization) + Send + Sync>;

/// The page an invitation's emailed link opens, like Clerk's invitation
/// flow: who invited the person, to which organization, as what, then
/// Join, or Decline. Someone signed out sees the invitation above
/// [`SignIn`], and signing in (or up) with the invited address brings them
/// back to Join.
///
/// Mount it at the server's `invitation_page` (`/join` by default), with
/// the link's `?invitation=` parameter.
///
/// ```ignore
/// use leptoskit::auth_ui::JoinOrganization;
///
/// fn join(route: &JoinRoute) -> Element {
/// 	JoinOrganization::new(route.invitation.as_deref())
/// 		.on_joined(|_| navigate("/"))
/// 		.into_view()
/// }
/// ```
#[derive(Clone, Default)]
pub struct JoinOrganization {
	token: Option<String>,
	joined: Option<Joined>,
}

impl JoinOrganization {
	/// The page for the link whose `invitation` parameter is `token`.
	#[must_use]
	pub fn new(token: Option<&str>) -> Self {
		Self {
			token: token
				.map(str::trim)
				.filter(|token| !token.is_empty())
				.map(str::to_owned),
			joined: None,
		}
	}

	/// What happens once they've joined, such as going to the
	/// organization's home; the session works in it already. Without it,
	/// the page says they've joined. When the organization's sign-in
	/// policy asks more of the session first, it doesn't run, and the page
	/// says what the organization asks.
	#[must_use]
	pub fn on_joined(
		mut self,
		joined: impl Fn(ActiveOrganization) + Send + Sync + 'static,
	) -> Self {
		self.joined = Some(Arc::new(joined));
		self
	}

	fn render(&self) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let state = screens::join_organization();
		state.open_link(self.token.as_deref());
		let root = View().class(appearance.class(Part::Root));

		let Some(token) = self.token.clone() else {
			return root.child(card(
				messages.join_title(None),
				None,
				Alert(messages.join_missing()).class(appearance.class(Part::Alert)),
			));
		};

		let invitation = match (state.invitation.data(), state.invitation.error()) {
			(Some(invitation), _) => invitation,
			(None, error) => {
				let query = state.invitation;
				return root.child(card(
					messages.join_title(None),
					None,
					unloaded(error, move || drop(query.refetch())),
				));
			}
		};

		match state.session.data() {
			Some(Some(_)) => root
				.child(state.answer(&invitation, token, self.joined.clone()))
				.children(footer()),
			Some(None) => root
				.child(card(
					messages.join_title(Some(&invitation.organization)),
					Some(&invitation),
					Status(messages.join_sign_in(invitation.email.as_str()))
						.class(appearance.class(Part::Notice)),
				))
				.child(SignIn::new().into_view()),
			None => {
				let session = state.session;
				root.child(unloaded(state.session.error(), move || {
					drop(session.refetch());
				}))
			}
		}
	}
}

impl From<JoinOrganization> for Element {
	fn from(join: JoinOrganization) -> Self {
		join.render()
	}
}

impl IntoView for JoinOrganization {
	fn into_view(self) -> Element {
		self.render()
	}
}

/// A card under its own title, saying who invited the person to what
/// once it knows.
fn card(title: String, invitation: Option<&PendingInvitation>, body: Element) -> Element {
	let appearance = use_appearance();
	let messages = use_messages();
	let invited = invitation.map_or_else(String::new, |invitation| {
		messages.join_invited(
			invitation.invited_by.as_ref().map(|email| email.as_str()),
			&invitation.organization,
			&invitation.role,
		)
	});

	View()
		.class(appearance.class(Part::Card))
		.children(invitation.map(|invitation| {
			logo(invitation.image_url.as_deref(), &invitation.organization).aria_hidden(true)
		}))
		.child(header(title, Text(invited)))
		.child(body)
}

/// How answering ended.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Answered {
	Joined(String),
	/// Joined, but the session doesn't work in the organization until it
	/// does what the organization's policy asks.
	JoinedBut(String, OrganizationNeed),
	Declined,
}

/// The join page's state, made once and kept.
#[derive(Clone, Copy)]
pub(crate) struct JoinState {
	session: QueryHandle<Option<PublicSession>, ErrorResponse>,
	/// The token from the page's link.
	token: RwSignal<Option<String>>,
	invitation: QueryHandle<PendingInvitation, ErrorResponse>,
	accept: MutationHandle<String, OrganizationInfo, ErrorResponse>,
	decline: MutationHandle<Id<Invitation>, (), ErrorResponse>,
	answered: RwSignal<Option<Answered>>,
	/// Focus on what answering did, which takes the place of the buttons.
	answered_focus: FocusRequest,
}

impl JoinState {
	/// Made in the owner that holds the `QueryClient`. The invitation
	/// loads signed out too, so the page can say what it's for.
	pub(crate) fn new() -> Self {
		let token = RwSignal::new(None::<String>);

		Self {
			session: use_auth(),
			token,
			invitation: use_query_with(
				invitation(),
				move || token.get(),
				QueryObserverOptions::default(),
			),
			accept: use_mutation(accept_invitation()),
			decline: use_mutation(decline_invitation()),
			answered: RwSignal::new(None),
			answered_focus: FocusRequest::new(),
		}
	}

	/// Looks up the link's invitation, once per link.
	fn open_link(&self, token: Option<&str>) {
		if self.token.get_untracked().as_deref() != token {
			self.token.set(token.map(str::to_owned));
			self.answered.set(None);
			self.accept.reset();
			self.decline.reset();
		}
	}

	/// The invitation with Join and Decline, or how answering ended.
	fn answer(
		&self,
		invitation: &PendingInvitation,
		token: String,
		joined: Option<Joined>,
	) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let title = messages.join_title(Some(&invitation.organization));

		if let Some(answered) = self.answered.get() {
			return card(
				title,
				None,
				Status(match answered {
					Answered::Joined(organization) => messages.joined(&organization),
					Answered::JoinedBut(organization, need) => {
						messages.joined_but(&organization, &need)
					}
					Answered::Declined => messages.invitation_declined(),
				})
				.tab_index(-1)
				.focus_on(self.answered_focus)
				.class(appearance.class(Part::Notice)),
			);
		}

		let this = *self;
		let id = invitation.id;
		let joining = self.accept.is_pending();
		let declining = self.decline.is_pending();
		let busy = joining || declining;

		card(
			title,
			Some(invitation),
			View()
				.class(appearance.class(Part::Form))
				.children(problem(
					self.accept.error().or_else(|| self.decline.error()),
				))
				.child(
					Button(if joining {
						messages.working()
					} else {
						messages.join()
					})
					// Pressable while busy, so focus stays on it; the press
					// does nothing then.
					.aria_busy(busy)
					.on_press(move || this.join(token.clone(), joined.clone()))
					.class(appearance.class(Part::PrimaryButton)),
				)
				.child(
					Button(messages.decline())
						.aria_busy(busy)
						.on_press(move || this.refuse(id))
						.class(appearance.class(Part::SecondaryButton)),
				),
		)
	}

	fn is_busy(&self) -> bool {
		self.accept.is_pending() || self.decline.is_pending()
	}

	fn join(&self, token: String, joined: Option<Joined>) {
		if untrack(|| self.is_busy()) {
			return;
		}

		let this = *self;
		self.decline.reset();
		self.accept.mutate_with(
			token,
			MutateCallbacks::new().on_success(
				move |args: SuccessArgs<OrganizationInfo, String, ()>| match (
					&joined,
					args.data.needs.clone(),
				) {
					(_, Some(need)) => {
						this.answered
							.set(Some(Answered::JoinedBut(args.data.name, need)));
						this.answered_focus.request();
					}
					(Some(joined), None) => joined(ActiveOrganization::from(args.data)),
					(None, None) => {
						this.answered.set(Some(Answered::Joined(args.data.name)));
						this.answered_focus.request();
					}
				},
			),
		);
	}

	fn refuse(&self, invitation: Id<Invitation>) {
		if untrack(|| self.is_busy()) {
			return;
		}

		let this = *self;
		self.accept.reset();
		self.decline.mutate_with(
			invitation,
			MutateCallbacks::new().on_success(move |_| {
				this.answered.set(Some(Answered::Declined));
				this.answered_focus.request();
			}),
		);
	}
}

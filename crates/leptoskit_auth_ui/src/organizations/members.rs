//! The organization page's Members page: who's in it with their roles,
//! the requests to join from people at its verified domains, inviting more
//! people, and the invitations no one has answered yet.

use leptoskit_auth::ActiveOrganization;
use leptoskit_auth::ErrorResponse;
use leptoskit_auth::InvitationInfo;
use leptoskit_auth::InviteMember;
use leptoskit_auth::MemberInfo;
use leptoskit_auth::MembershipRequest;
use leptoskit_auth::MembershipRequestInfo;
use leptoskit_auth::OWNER_ROLE;
use leptoskit_auth::Organization;
use leptoskit_auth::RoleInfo;
use leptoskit_auth::client::InvitationOf;
use leptoskit_auth::client::Invite;
use leptoskit_auth::client::MemberChange;
use leptoskit_auth::client::RequestOf;
use leptoskit_auth::client::accept_membership_request;
use leptoskit_auth::client::decline_membership_request;
use leptoskit_auth::client::invite_member;
use leptoskit_auth::client::members;
use leptoskit_auth::client::membership_requests;
use leptoskit_auth::client::organization_invitations;
use leptoskit_auth::client::organization_roles;
use leptoskit_auth::client::remove_member;
use leptoskit_auth::client::revoke_invitation;
use leptoskit_auth::client::set_member_role;
use leptoskit_db::Id;
use leptoskit_native::Element;
use leptoskit_native::FocusRequest;
use leptoskit_native::Keyboard;
use leptoskit_native::SubmitLabel;
use leptoskit_native::components::Button;
use leptoskit_native::components::Text;
use leptoskit_native::components::TextInput;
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
use leptoskit_reactive::With;
use leptoskit_reactive::untrack;

use super::menus::OpenMenu;
use super::menus::role_menu;
use super::profile::MemberMark;
use crate::Element as Part;
use crate::parts::EMAIL_REFUSALS;
use crate::parts::FieldRefusal;
use crate::parts::field;
use crate::parts::form_problem;
use crate::parts::marked_row;
use crate::parts::notice;
use crate::parts::on_enter;
use crate::parts::pressed;
use crate::parts::problem;
use crate::parts::refuses;
use crate::parts::row;
use crate::parts::section;
use crate::parts::section_focusing;
use crate::parts::unloaded;
use crate::use_appearance;
use crate::use_messages;

/// The permission that manages members and invitations.
const MANAGE: &str = "members:manage";

/// The `id` of the invite form's role chooser.
const INVITE_ROLE: &str = "lk-invite-role";
/// The `id` of what's wrong with the address typed to invite.
const INVITE_PROBLEM_ID: &str = "lk-invite-problem";

/// What a member's or an invitation's button just did, said in the list's
/// notice slot: the words come from the view, where the messages are.
#[derive(Clone, PartialEq)]
enum Done {
	/// Someone's role changed: who, and to what.
	Role(String, String),
	Removed(String),
	Accepted(String),
	Declined(String),
	Revoked(String),
}

/// The Members page's state.
#[derive(Clone, Copy)]
pub(super) struct MembersState {
	list: QueryHandle<Vec<MemberInfo>, ErrorResponse>,
	invitations: QueryHandle<Vec<InvitationInfo>, ErrorResponse>,
	roles: QueryHandle<Vec<RoleInfo>, ErrorResponse>,
	requests: QueryHandle<Vec<MembershipRequestInfo>, ErrorResponse>,
	set_role: MutationHandle<MemberChange, MemberInfo, ErrorResponse>,
	remove: MutationHandle<MemberChange, (), ErrorResponse>,
	invite: MutationHandle<Invite, InvitationInfo, ErrorResponse>,
	revoke: MutationHandle<InvitationOf, (), ErrorResponse>,
	accept: MutationHandle<RequestOf, (), ErrorResponse>,
	decline: MutationHandle<RequestOf, (), ErrorResponse>,
	/// Which role menu is open.
	open: OpenMenu,
	/// The invite form: the address, and the role, until the default is
	/// changed.
	email: RwSignal<String>,
	role: RwSignal<Option<String>>,
	/// Whom an invitation just went to.
	sent: RwSignal<Option<String>>,
	/// Why a change to a member or an invitation failed.
	problem: RwSignal<Option<ErrorResponse>>,
	/// Why inviting failed.
	invite_problem: RwSignal<Option<ErrorResponse>>,
	/// Why answering a request failed.
	answer_problem: RwSignal<Option<ErrorResponse>>,
	/// What a row's button just did.
	done: RwSignal<Option<Done>>,
	/// Where focus goes when a row's button goes with its row: the list's
	/// title (members, and requests answered), or the invitations'.
	members_focus: FocusRequest,
	pending_focus: FocusRequest,
	/// Back to the address field once an invitation's sent, for the next.
	email_focus: FocusRequest,
}

impl MembersState {
	/// The lists load while `shown` and the session works in an
	/// organization; its invitations, its requests, and the roles to choose
	/// from only for those who manage members.
	pub(super) fn new(
		active: QueryHandle<Option<ActiveOrganization>, ErrorResponse>,
		shown: impl Fn() -> bool + Clone + Send + Sync + 'static,
	) -> Self {
		let organization = move || active.data().flatten().map(|organization| organization.id);
		let managing = {
			let shown = shown.clone();
			move || {
				shown()
					&& active
						.data()
						.flatten()
						.is_some_and(|organization| organization.can(MANAGE))
			}
		};

		Self {
			list: use_query_with(
				members(),
				organization,
				QueryObserverOptions::default().with_enabled(shown),
			),
			invitations: use_query_with(
				organization_invitations(),
				organization,
				QueryObserverOptions::default().with_enabled(managing.clone()),
			),
			roles: use_query_with(
				organization_roles(),
				|| (),
				QueryObserverOptions::default().with_enabled(managing.clone()),
			),
			requests: use_query_with(
				membership_requests(),
				organization,
				QueryObserverOptions::default().with_enabled(managing),
			),
			set_role: use_mutation(set_member_role()),
			remove: use_mutation(remove_member()),
			invite: use_mutation(invite_member()),
			revoke: use_mutation(revoke_invitation()),
			accept: use_mutation(accept_membership_request()),
			decline: use_mutation(decline_membership_request()),
			open: OpenMenu::new(),
			email: RwSignal::new(String::new()),
			role: RwSignal::new(None),
			sent: RwSignal::new(None),
			problem: RwSignal::new(None),
			invite_problem: RwSignal::new(None),
			answer_problem: RwSignal::new(None),
			done: RwSignal::new(None),
			members_focus: FocusRequest::new(),
			pending_focus: FocusRequest::new(),
			email_focus: FocusRequest::new(),
		}
	}

	/// Forgets what was typed, for another organization.
	pub(super) fn reset(&self) {
		self.open.set(None);
		self.email.set(String::new());
		self.role.set(None);
		self.sent.set(None);
		self.problem.set(None);
		self.invite_problem.set(None);
		self.answer_problem.set(None);
		self.done.set(None);
	}

	/// The page's sections.
	/// Whether the person is the organization's only owner, once its
	/// members have loaded: the server won't let them leave.
	pub(super) fn only_owner(&self, organization: &ActiveOrganization) -> bool {
		organization.role == OWNER_ROLE
			&& self.list.data().is_some_and(|members| {
				!members
					.iter()
					.any(|member| !member.you && member.role == OWNER_ROLE)
			})
	}

	pub(super) fn view(
		&self,
		organization: &ActiveOrganization,
		mark: Option<&MemberMark>,
	) -> Vec<Element> {
		let messages = use_messages();
		let manages = organization.can(MANAGE);

		[section_focusing(
			messages.members_title(),
			messages.members_description(),
			self.members(organization, manages, mark),
			self.members_focus,
		)]
		.into_iter()
		.chain(manages.then(|| self.requests(organization.id)).flatten())
		.chain(manages.then(|| {
			section(
				messages.invite_title(),
				messages.invite_description(),
				[self.inviting(organization.id)],
			)
		}))
		.chain(manages.then(|| {
			section_focusing(
				messages.pending_invitations_title(),
				messages.pending_invitations_description(),
				self.pending(organization.id),
				self.pending_focus,
			)
		}))
		.collect()
	}

	fn is_busy(&self) -> bool {
		self.set_role.is_pending()
			|| self.remove.is_pending()
			|| self.revoke.is_pending()
			|| self.accept.is_pending()
			|| self.decline.is_pending()
	}

	/// The requests to join waiting for an answer, each with Accept and
	/// Decline: nothing while there are none, so an organization without
	/// verified domains doesn't show an empty list.
	fn requests(&self, organization: Id<Organization>) -> Option<Element> {
		let messages = use_messages();

		let body = match self.requests.data() {
			Some(requests) if requests.is_empty() => return None,
			Some(requests) => {
				let busy = self.is_busy();
				requests
					.iter()
					.map(|request| self.request(organization, request, busy))
					.chain(problem(self.answer_problem.get()))
					.collect()
			}
			None => {
				let error = self.requests.error()?;
				let requests = self.requests;
				vec![unloaded(Some(error), move || drop(requests.refetch()))]
			}
		};

		Some(section(
			messages.requests_title(),
			messages.requests_description(),
			body,
		))
	}

	/// Someone who asked to join: their address, when they asked, and
	/// Accept and Decline.
	fn request(
		&self,
		organization: Id<Organization>,
		request: &MembershipRequestInfo,
		busy: bool,
	) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let this = *self;
		let id = request.id;
		let who = request.email.as_ref().map_or_else(
			|| messages.member_without_email(),
			|email| email.as_str().to_owned(),
		);

		row(
			who.clone(),
			[],
			[messages.requested_on(&messages.date(request.created_at))],
			[
				Button(messages.accept())
					.aria_label(messages.accept_request_label(&who))
					.aria_busy(busy)
					.on_press({
						let who = who.clone();
						move || this.answer(organization, id, &who, true)
					})
					.class(appearance.class(Part::SecondaryButton)),
				Button(messages.decline())
					.aria_label(messages.decline_request_label(&who))
					.aria_busy(busy)
					.on_press({
						let who = who.clone();
						move || this.answer(organization, id, &who, false)
					})
					.class(appearance.class(Part::LinkButton)),
			],
		)
	}

	/// Lets someone in who asked to, or turns them away. The request's row
	/// goes, so focus goes to the members' title, where the notice says
	/// what happened.
	fn answer(
		&self,
		organization: Id<Organization>,
		request: Id<MembershipRequest>,
		who: &str,
		accept: bool,
	) {
		if untrack(|| self.is_busy()) {
			return;
		}

		let this = *self;
		let who = who.to_owned();
		let mutation = if accept { self.accept } else { self.decline };
		self.answer_problem.set(None);
		self.done.set(None);
		mutation.mutate_with(
			RequestOf {
				organization,
				request,
			},
			MutateCallbacks::new()
				.on_success(move |_| {
					this.done.set(Some(if accept {
						Done::Accepted(who.clone())
					} else {
						Done::Declined(who.clone())
					}));

					this.members_focus.request();
				})
				.on_error(move |args| this.answer_problem.set(Some(args.error))),
		);
	}

	/// What a row's button just did, in words.
	fn done_words(&self) -> Option<String> {
		let messages = use_messages();
		self.done.get().map(|done| match done {
			Done::Role(who, role) => {
				messages.member_role_changed(&who, &messages.organization_role(&role))
			}
			Done::Removed(who) => messages.member_removed(&who),
			Done::Accepted(who) => messages.request_accepted(&who),
			Done::Declined(who) => messages.request_declined(&who),
			Done::Revoked(email) => messages.invitation_revoked(&email),
		})
	}

	/// Who's in it: each with their role, which those who manage members
	/// may change, and Remove.
	fn members(
		&self,
		organization: &ActiveOrganization,
		manages: bool,
		mark: Option<&MemberMark>,
	) -> Vec<Element> {
		let Some(people) = self.list.data() else {
			let list = self.list;

			return vec![unloaded(self.list.error(), move || drop(list.refetch()))];
		};
		let appearance = use_appearance();
		let messages = use_messages();
		let busy = self.is_busy();
		let owner = organization.role == OWNER_ROLE;
		// Everything but an invitation revoked is said here, the list
		// answering a request ends up in.
		let said = self
			.done_words()
			.filter(|_| !matches!(self.done.get(), Some(Done::Revoked(_))));

		// Only an owner gives or changes the owner role.
		let roles: Vec<RoleInfo> = self
			.roles
			.data()
			.unwrap_or_default()
			.into_iter()
			.filter(|role| owner || role.name != OWNER_ROLE)
			.collect();

		// The notice first, so it keeps its place however many members
		// there are, and its words are announced as they come.
		std::iter::once(notice(said))
			.chain(people.iter().map(|member| {
				let who = member.email.as_ref().map_or_else(
					|| messages.member_without_email(),
					|email| email.as_str().to_owned(),
				);
				let badges = member.you.then(|| messages.you_badge());
				let joined = messages.joined_on(&messages.date(member.joined_at));
				// Yourself: leave from the General page instead.
				let changeable = manages && !member.you && (owner || member.role != OWNER_ROLE);
				// The role is said once, where every row says it: by the
				// chooser, or, where it can't be changed, in quiet words in
				// the chooser's place.
				let actions: Vec<Element> = if changeable {
					self.member_actions(organization.id, member, &who, &roles, busy)
				} else {
					vec![
						Text(messages.organization_role(&member.role))
							.class(appearance.class(Part::RowDetail))
							.test_id("member-role"),
					]
				};

				marked_row(
					mark.and_then(|mark| mark(member)),
					who,
					badges,
					[joined],
					actions,
				)
			}))
			.chain(problem(self.problem.get()))
			.collect()
	}

	/// A member's role chooser and Remove.
	fn member_actions(
		&self,
		organization: Id<Organization>,
		member: &MemberInfo,
		who: &str,
		roles: &[RoleInfo],
		busy: bool,
	) -> Vec<Element> {
		let appearance = use_appearance();
		let messages = use_messages();
		let this = *self;
		let account = member.account_id;
		let named = who.to_owned();
		let [chooser, menu] = role_menu(
			&format!("lk-role-{account}"),
			messages.role_of(who),
			&member.role,
			roles,
			self.open,
			!roles.is_empty(),
			busy,
			move |role| this.set_role(organization, account, &named, role),
		);
		let named = who.to_owned();

		vec![
			chooser,
			menu,
			Button(messages.remove())
				.aria_label(messages.remove_member_label(who))
				.aria_busy(busy)
				.on_press(move || this.remove(organization, account, &named))
				.class(appearance.class(Part::LinkButton)),
		]
	}

	/// The form that invites someone: their address and the role joining
	/// gives.
	fn inviting(&self, organization: Id<Organization>) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let this = *self;
		let email = self.email;
		let label = messages.email_label();
		let sending = self.invite.is_pending();
		let roles: Vec<RoleInfo> = self
			.roles
			.data()
			.unwrap_or_default()
			.into_iter()
			.filter(|role| role.name != OWNER_ROLE)
			.collect();
		let role = self.role.get().or_else(|| {
			roles
				.iter()
				.find(|role| role.default)
				.map(|role| role.name.clone())
		});

		let send = move || this.send(organization);
		let chooser = role.map(|role| {
			let choices = role_menu(
				INVITE_ROLE,
				messages.role_label(),
				&role,
				&roles,
				self.open,
				true,
				sending,
				move |role| this.role.set(Some(role)),
			);
			field(
				messages.role_label(),
				View()
					.class(appearance.class(Part::RowActions))
					.children(choices),
			)
		});

		// An address refused is the Email field's: said under it, which is
		// marked invalid, and focus goes back there; anything else is the
		// form's.
		let refused = self.invite_problem.get();
		let wrong = FieldRefusal::of(refused.as_ref(), EMAIL_REFUSALS, INVITE_PROBLEM_ID);

		View()
			.class(appearance.class(Part::Form))
			.child(
				field(
					label.clone(),
					wrong.mark(
						TextInput()
							.aria_label(label)
							.aria_required(true)
							.keyboard(Keyboard::Email)
							.autocomplete("off")
							.placeholder("grace@example.com")
							.value(email.get())
							.on_change(move |text| email.set(text.to_owned()))
							.submit_label(SubmitLabel::Go)
							.on_key(on_enter(send))
							.focus_on(self.email_focus)
							.class(appearance.class(Part::Input)),
						&[],
					),
				)
				.children(wrong.said()),
			)
			.children(chooser)
			.child(notice(
				self.sent.get().map(|to| messages.invitation_sent(&to)),
			))
			.children(form_problem(refused, &[EMAIL_REFUSALS]))
			.child(
				View().class(appearance.class(Part::RowActions)).child(
					Button(if sending {
						messages.working()
					} else {
						messages.send_invitation()
					})
					.enabled(email.with(|email| !email.trim().is_empty()))
					.aria_busy(sending)
					.on_press(pressed(send))
					.class(appearance.class(Part::PrimaryButton)),
				),
			)
	}

	/// The invitations waiting for an answer, each with Revoke.
	fn pending(&self, organization: Id<Organization>) -> Vec<Element> {
		let Some(invitations) = self.invitations.data() else {
			let invitations = self.invitations;
			return vec![unloaded(self.invitations.error(), move || {
				drop(invitations.refetch());
			})];
		};
		let appearance = use_appearance();
		let messages = use_messages();

		let said = self
			.done_words()
			.filter(|_| matches!(self.done.get(), Some(Done::Revoked(_))));

		if invitations.is_empty() {
			return vec![
				notice(said),
				Text(messages.no_pending_invitations()).class(appearance.class(Part::RowDetail)),
			];
		}

		let busy = self.is_busy();
		// The notice first, so it keeps its place as invitations go.
		std::iter::once(notice(said))
			.chain(invitations.iter().map(|invitation| {
				let this = *self;
				let id = invitation.id;
				let email = invitation.email.as_str().to_owned();
				let detail = messages
					.invitation_detail(&invitation.role, &messages.date(invitation.expires_at));

				row(
					email.clone(),
					[],
					[detail],
					[Button(messages.revoke())
						.aria_label(messages.revoke_invitation_label(&email))
						.aria_busy(busy)
						.on_press({
							let email = email.clone();
							move || this.revoke(organization, id, &email)
						})
						.class(appearance.class(Part::LinkButton))],
				)
			}))
			.collect()
	}

	/// Gives `who` another role; the menu puts focus back on its button,
	/// and the notice says the role they have now.
	fn set_role(
		&self,
		organization: Id<Organization>,
		account: Id<leptoskit_auth::Account>,
		who: &str,
		role: String,
	) {
		if untrack(|| self.is_busy()) {
			return;
		}

		let this = *self;
		let who = who.to_owned();
		let given = role.clone();
		self.problem.set(None);
		self.done.set(None);
		self.set_role.mutate_with(
			MemberChange {
				organization,
				account,
				role: Some(role),
			},
			MutateCallbacks::new()
				.on_success(move |_| this.done.set(Some(Done::Role(who.clone(), given.clone()))))
				.on_error(move |args| this.problem.set(Some(args.error))),
		);
	}

	/// Takes `who` out. Their row goes, so focus goes to the list's title.
	fn remove(
		&self,
		organization: Id<Organization>,
		account: Id<leptoskit_auth::Account>,
		who: &str,
	) {
		if untrack(|| self.is_busy()) {
			return;
		}

		let this = *self;
		let who = who.to_owned();
		self.problem.set(None);
		self.done.set(None);
		self.remove.mutate_with(
			MemberChange {
				organization,
				account,
				role: None,
			},
			MutateCallbacks::new()
				.on_success(move |_| {
					this.done.set(Some(Done::Removed(who.clone())));
					this.members_focus.request();
				})
				.on_error(move |args| this.problem.set(Some(args.error))),
		);
	}

	/// Invites the address typed.
	fn send(&self, organization: Id<Organization>) {
		let email = self.email.get_untracked().trim().to_owned();

		if email.is_empty() || self.invite.is_pending() {
			return;
		}

		let this = *self;
		self.sent.set(None);
		self.invite_problem.set(None);
		self.invite.mutate_with(
			Invite {
				organization,
				invite: InviteMember {
					email,
					role: self.role.get_untracked(),
				},
			},
			MutateCallbacks::new()
				.on_success(move |args: SuccessArgs<InvitationInfo, Invite, ()>| {
					this.email.set(String::new());
					this.sent.set(Some(args.data.email.as_str().to_owned()));
					// Send goes off with the address, so focus goes back to
					// the field for the next.
					this.email_focus.request();
				})
				.on_error(move |args| {
					// The address is the field's to fix: focus goes back to
					// it, which reads what's wrong.
					if refuses(Some(&args.error), EMAIL_REFUSALS) {
						this.email_focus.request();
					}

					this.invite_problem.set(Some(args.error));
				}),
		);
	}

	/// Takes an invitation back. Its row goes, so focus goes to the
	/// invitations' title.
	fn revoke(
		&self,
		organization: Id<Organization>,
		invitation: Id<leptoskit_auth::Invitation>,
		email: &str,
	) {
		if untrack(|| self.is_busy()) {
			return;
		}

		let this = *self;
		let email = email.to_owned();
		self.problem.set(None);
		self.done.set(None);
		self.revoke.mutate_with(
			InvitationOf {
				organization,
				invitation,
			},
			MutateCallbacks::new()
				.on_success(move |_| {
					this.done.set(Some(Done::Revoked(email.clone())));
					this.pending_focus.request();
				})
				.on_error(move |args| this.problem.set(Some(args.error))),
		);
	}
}

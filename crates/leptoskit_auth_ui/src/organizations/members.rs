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
use leptoskit_native::SubmitLabel;
use leptoskit_native::Element;
use leptoskit_native::Keyboard;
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

use super::menus::OpenMenu;
use super::menus::role_menu;
use crate::Element as Part;
use crate::parts::field;
use crate::parts::on_enter;
use crate::parts::notice;
use crate::parts::problem;
use crate::parts::row;
use crate::parts::section;
use crate::parts::unloaded;
use crate::use_appearance;
use crate::use_messages;

/// The permission that manages members and invitations.
const MANAGE: &str = "members:manage";

/// The `id` of the invite form's role chooser.
const INVITE_ROLE: &str = "lk-invite-role";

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

	pub(super) fn view(&self, organization: &ActiveOrganization) -> Vec<Element> {
		let messages = use_messages();
		let manages = organization.can(MANAGE);

		[section(
			messages.members_title(),
			messages.members_description(),
			self.members(organization, manages),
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
			section(
				messages.pending_invitations_title(),
				messages.pending_invitations_description(),
				self.pending(organization.id),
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
					.enabled(!busy)
					.on_press(move || this.answer(organization, id, true))
					.class(appearance.class(Part::SecondaryButton)),
				Button(messages.decline())
					.aria_label(messages.decline_request_label(&who))
					.enabled(!busy)
					.on_press(move || this.answer(organization, id, false))
					.class(appearance.class(Part::LinkButton)),
			],
		)
	}

	/// Lets someone in who asked to, or turns them away.
	fn answer(&self, organization: Id<Organization>, request: Id<MembershipRequest>, accept: bool) {
		let this = *self;
		let mutation = if accept { self.accept } else { self.decline };
		self.answer_problem.set(None);
		mutation.mutate_with(
			RequestOf {
				organization,
				request,
			},
			MutateCallbacks::new().on_error(move |args| this.answer_problem.set(Some(args.error))),
		);
	}

	/// Who's in it: each with their role, which those who manage members
	/// may change, and Remove.
	fn members(&self, organization: &ActiveOrganization, manages: bool) -> Vec<Element> {
		let Some(people) = self.list.data() else {
			let list = self.list;
			return vec![unloaded(self.list.error(), move || drop(list.refetch()))];
		};
		let messages = use_messages();
		let busy = self.is_busy();
		let owner = organization.role == OWNER_ROLE;
		// Only an owner gives or changes the owner role.
		let roles: Vec<RoleInfo> = self
			.roles
			.data()
			.unwrap_or_default()
			.into_iter()
			.filter(|role| owner || role.name != OWNER_ROLE)
			.collect();

		people
			.iter()
			.map(|member| {
				let who = member.email.as_ref().map_or_else(
					|| messages.member_without_email(),
					|email| email.as_str().to_owned(),
				);
				let badges = member.you.then(|| messages.you_badge());
				let joined = messages.joined_on(&messages.date(member.joined_at));
				// Yourself: leave from the General page instead.
				let changeable = manages && !member.you && (owner || member.role != OWNER_ROLE);
				let actions: Vec<Element> = if changeable {
					self.member_actions(organization.id, member, &who, &roles, busy)
				} else {
					Vec::new()
				};

				row(
					who,
					badges,
					[messages.organization_role(&member.role), joined],
					actions,
				)
			})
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
		let [chooser, menu] = role_menu(
			&format!("lk-role-{account}"),
			messages.role_of(who),
			&member.role,
			roles,
			self.open,
			!roles.is_empty(),
			busy,
			move |role| this.set_role(organization, account, role),
		);

		vec![
			chooser,
			menu,
			Button(messages.remove())
				.aria_label(messages.remove_member_label(who))
				.enabled(!busy)
				.on_press(move || this.remove(organization, account))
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

		View()
			.class(appearance.class(Part::Form))
			.child(field(
				label.clone(),
				TextInput()
					.aria_label(label)
					.aria_required(true)
					.keyboard(Keyboard::Email)
					.autocomplete("off")
					.placeholder("grace@example.com")
					.value(email.get_untracked())
					.on_change(move |text| email.set(text.to_owned()))
					.submit_label(SubmitLabel::Go)
					.on_key(on_enter(send))
					.class(appearance.class(Part::Input)),
			))
			.children(chooser)
			.child(notice(self.sent.get().map(|to| messages.invitation_sent(&to))))
			.children(problem(self.invite_problem.get()))
			.child(
				View().class(appearance.class(Part::RowActions)).child(
					Button(if sending {
						messages.working()
					} else {
						messages.send_invitation()
					})
					.enabled(!sending && email.with(|email| !email.trim().is_empty()))
					.aria_busy(sending)
					.on_press(send)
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

		if invitations.is_empty() {
			return vec![
				Text(messages.no_pending_invitations()).class(appearance.class(Part::RowDetail)),
			];
		}

		let busy = self.is_busy();
		invitations
			.iter()
			.map(|invitation| {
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
						.enabled(!busy)
						.on_press(move || this.revoke(organization, id))
						.class(appearance.class(Part::LinkButton))],
				)
			})
			.collect()
	}

	fn set_role(
		&self,
		organization: Id<Organization>,
		account: Id<leptoskit_auth::Account>,
		role: String,
	) {
		let this = *self;
		self.problem.set(None);
		self.set_role.mutate_with(
			MemberChange {
				organization,
				account,
				role: Some(role),
			},
			MutateCallbacks::new().on_error(move |args| this.problem.set(Some(args.error))),
		);
	}

	fn remove(&self, organization: Id<Organization>, account: Id<leptoskit_auth::Account>) {
		let this = *self;
		self.problem.set(None);
		self.remove.mutate_with(
			MemberChange {
				organization,
				account,
				role: None,
			},
			MutateCallbacks::new().on_error(move |args| this.problem.set(Some(args.error))),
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
				})
				.on_error(move |args| this.invite_problem.set(Some(args.error))),
		);
	}

	fn revoke(&self, organization: Id<Organization>, invitation: Id<leptoskit_auth::Invitation>) {
		let this = *self;
		self.problem.set(None);
		self.revoke.mutate_with(
			InvitationOf {
				organization,
				invitation,
			},
			MutateCallbacks::new().on_error(move |args| this.problem.set(Some(args.error))),
		);
	}
}

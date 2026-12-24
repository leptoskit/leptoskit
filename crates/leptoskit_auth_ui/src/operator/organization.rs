//! One organization, for an app's operators: who's in it, who's invited,
//! its domains, how its people sign in, and its setup link, with what
//! support can do to it.

use std::sync::Arc;

use leptoskit_auth::Account;
use leptoskit_auth::CreateSetupLink;
use leptoskit_auth::ErrorResponse;
use leptoskit_auth::MemberInfo;
use leptoskit_auth::OWNER_ROLE;
use leptoskit_auth::Organization as Org;
use leptoskit_auth::OrganizationOverview;
use leptoskit_auth::SetupLinkInfo;
use leptoskit_auth::SetupLinkMade;
use leptoskit_auth::SetupParts;
use leptoskit_auth::client::OPERATOR_ROUTES;
use leptoskit_auth::client::OperatorSetupLink;
use leptoskit_auth::client::OrganizationAction;
use leptoskit_auth::client::OrganizationFix;
use leptoskit_auth::client::mfa;
use leptoskit_auth::client::operator_create_setup_link;
use leptoskit_auth::client::operator_organization;
use leptoskit_auth::client::operator_organization_change;
use leptoskit_auth::client::use_auth;
use leptoskit_db::Id;
use leptoskit_native::Element;
use leptoskit_native::FocusRequest;
use leptoskit_native::IntoView;
use leptoskit_native::Keyboard;
use leptoskit_native::SubmitLabel;
use leptoskit_native::components::Button;
use leptoskit_native::components::Pressable;
use leptoskit_native::components::Status;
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
use leptoskit_reactive::Update;
use leptoskit_reactive::With;
use leptoskit_reactive::WithUntracked;
use leptoskit_reactive::untrack;

use super::Open;
use super::Then;
use super::pages;
use crate::Element as Part;
use crate::SetupPart;
use crate::parts::field;
use crate::parts::notice;
use crate::parts::on_enter;
use crate::parts::problem;
use crate::parts::row;
use crate::parts::section;
use crate::parts::section_focusing;
use crate::parts::unloaded;
use crate::proof::Proof;
use crate::screens;
use crate::use_appearance;
use crate::use_messages;

/// Every part, which a new link covers until the operator says otherwise.
const EVERY_PART: SetupParts = SetupParts {
	domains: true,
	sso: true,
	directory: true,
};

/// One organization, as an app's operators see it, like an
/// organization's page in Clerk's dashboard, or
/// [WorkOS's](https://workos.com/docs/admin-portal): who's in it and
/// their roles, the invitations waiting, its domains, how its people sign
/// in (its policy, single sign-on, and directory sync), and the setup link
/// for its IT admin. Support can make a member an owner, such as after the
/// last one left, take a member out, make or end the setup link, and
/// delete it. Each asks before it acts, and asks the operator to prove
/// it's them ("Confirm it's you") when the server wants a recent sign-in.
/// The operator's own membership only shows.
///
/// It reads the app's `/auth/operator` routes, or those `routes` names,
/// and the signed-in person must be one of the app's operators. It reads
/// the app's [`Appearance`](crate::Appearance) and
/// [`Messages`](crate::Messages), and needs [`provide`](crate::provide)
/// when the app starts.
///
/// ```ignore
/// use leptoskit::auth_ui::operator;
///
/// fn organization(id: Id<leptoskit::auth::Organization>) -> Element {
/// 	operator::Organization::new(id)
/// 		.on_deleted(|| navigate("/organizations"))
/// 		.on_account(|account| navigate(&format!("/users/{account}")))
/// 		.into_view()
/// }
/// ```
#[derive(Clone)]
pub struct Organization {
	id: Id<Org>,
	routes: String,
	deleted: Option<Then>,
	account: Option<Open<Account>>,
}

impl Organization {
	/// The page of `organization`, from this site's own operator routes.
	#[must_use]
	pub fn new(organization: Id<Org>) -> Self {
		Self {
			id: organization,
			routes: OPERATOR_ROUTES.to_owned(),
			deleted: None,
			account: None,
		}
	}

	/// Reads and changes the organization through `routes`, which pass the
	/// `/auth/operator` routes on, such as `/admin/api/operator`.
	#[must_use]
	pub fn routes(mut self, routes: impl Into<String>) -> Self {
		self.routes = routes.into();
		self
	}

	/// What the app does once the organization is deleted, such as going
	/// back to the list. Without it, the page says it's gone.
	#[must_use]
	pub fn on_deleted(mut self, deleted: impl Fn() + Send + Sync + 'static) -> Self {
		self.deleted = Some(Arc::new(deleted));
		self
	}

	/// What Open does with a member's account, such as going to its page.
	/// Without it, members have no Open.
	#[must_use]
	pub fn on_account(mut self, open: impl Fn(Id<Account>) + Send + Sync + 'static) -> Self {
		self.account = Some(Arc::new(open));
		self
	}

	fn render(&self) -> Element {
		let state = screens::operator_organization();
		state.at(&self.routes, self.id);
		state.view(self.deleted.as_ref(), self.account.as_ref())
	}
}

impl From<Organization> for Element {
	fn from(organization: Organization) -> Self {
		organization.render()
	}
}

impl IntoView for Organization {
	fn into_view(self) -> Element {
		self.render()
	}
}

/// What the page is asking about before it acts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Asking {
	/// Making this member an owner.
	Owner(Id<Account>),
	/// Taking this member out.
	Remove(Id<Account>),
	/// Deleting the organization.
	Delete,
}

/// What the last change did, for the notice in its section.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Done {
	/// This member is an owner now.
	Owner(String),
	/// This member was taken out.
	Removed(String),
	/// The setup link was ended.
	LinkEnded,
}

/// The section a change was asked in, where its problem shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Spot {
	Organization,
	Members,
	SetupLink,
}

/// A link just made, until the operator says they copied it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Made {
	/// Its address.
	link: String,
	/// The address it was emailed to, if it was.
	emailed: Option<String>,
}

/// The organization page's state, made once under the app's root owner.
#[derive(Clone, Copy)]
pub(crate) struct OrganizationState {
	/// Where the operator routes are.
	routes: RwSignal<String>,
	/// The organization shown.
	organization: RwSignal<Option<Id<Org>>>,
	overview: QueryHandle<OrganizationOverview, ErrorResponse>,
	proof: Proof,
	change: MutationHandle<OrganizationFix, (), ErrorResponse>,
	create: MutationHandle<OperatorSetupLink, SetupLinkMade, ErrorResponse>,
	asking: RwSignal<Option<Asking>>,
	/// What the operator typed to delete it.
	typed: RwSignal<String>,
	/// What the next setup link sets up, of what the app offers.
	parts: RwSignal<SetupParts>,
	/// The IT admin's address, if the operator gives one.
	email: RwSignal<String>,
	made: RwSignal<Option<Made>>,
	notice: RwSignal<Option<Done>>,
	/// The organization this page deleted.
	deleted: RwSignal<Option<Id<Org>>>,
	problem: RwSignal<Option<(Spot, ErrorResponse)>>,
	/// The last question asked, whose button takes focus back as it
	/// closes.
	asked: RwSignal<Option<Asking>>,
	/// Focus: what answers a question, as it opens; the button that
	/// asked, as it closes; the members' title once a member's buttons go;
	/// the link just made; End, once it's copied; the setup link's title,
	/// once the link ends.
	answer_focus: FocusRequest,
	back_focus: FocusRequest,
	members_focus: FocusRequest,
	made_focus: FocusRequest,
	end_focus: FocusRequest,
	link_focus: FocusRequest,
}

impl OrganizationState {
	/// Made in the owner that holds the `QueryClient`. The organization
	/// loads once the screen says which, and where the routes are.
	pub(crate) fn new() -> Self {
		let session = use_auth();
		let signed_in = move || matches!(session.data(), Some(Some(_)));
		let routes = RwSignal::new(String::new());
		let organization = RwSignal::new(None);
		let mfa = use_query_with(
			mfa(),
			|| (),
			QueryObserverOptions::default().with_enabled(signed_in),
		);

		Self {
			routes,
			organization,
			overview: use_query_with(
				operator_organization(),
				move || {
					let routes = routes.get();
					let organization = organization.get()?;
					(!routes.is_empty()).then_some((routes, organization))
				},
				QueryObserverOptions::default(),
			),
			proof: Proof::new(mfa),
			change: use_mutation(operator_organization_change()),
			create: use_mutation(operator_create_setup_link()),
			asking: RwSignal::new(None),
			typed: RwSignal::new(String::new()),
			parts: RwSignal::new(EVERY_PART),
			email: RwSignal::new(String::new()),
			made: RwSignal::new(None),
			notice: RwSignal::new(None),
			deleted: RwSignal::new(None),
			problem: RwSignal::new(None),
			asked: RwSignal::new(None),
			answer_focus: FocusRequest::new(),
			back_focus: FocusRequest::new(),
			members_focus: FocusRequest::new(),
			made_focus: FocusRequest::new(),
			end_focus: FocusRequest::new(),
			link_focus: FocusRequest::new(),
		}
	}

	/// Shows `organization` from `routes`, starting over when either
	/// changes.
	fn at(&self, routes: &str, organization: Id<Org>) {
		let moved = self.routes.with_untracked(|shown| shown != routes);

		if moved || self.organization.get_untracked() != Some(organization) {
			self.routes.set(routes.to_owned());
			self.organization.set(Some(organization));
			self.parts.set(EVERY_PART);
			self.email.set(String::new());
			self.made.set(None);
			self.notice.set(None);
			self.create.reset();

			self.close();
		}
	}

	fn view(&self, deleted: Option<&Then>, account: Option<&Open<Account>>) -> Element {
		let messages = use_messages();
		let organization = self.organization.get();

		let page = if organization.is_some() && self.deleted.get() == organization {
			pages(
				messages.operator_organization_title(),
				vec![
					Status(messages.operator_organization_deleted())
						.class(use_appearance().class(Part::Notice)),
				],
			)
		} else if let Some(overview) = self.overview.data() {
			let sections = [
				Some(self.summary(&overview, deleted)),
				Some(self.members(&overview, account)),
				invitations(&overview),
				domains(&overview),
				Some(sign_in(&overview)),
				self.setup_link(&overview),
			];
			pages(
				overview.name.clone(),
				sections.into_iter().flatten().collect(),
			)
		} else {
			let overview = self.overview;
			pages(
				messages.operator_organization_title(),
				vec![unloaded(self.overview.error(), move || {
					drop(overview.refetch());
				})],
			)
		};

		page.child(self.proof.view())
	}

	/// The organization: its name, slug, when it was made, and Delete.
	fn summary(&self, overview: &OrganizationOverview, deleted: Option<&Then>) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let this = *self;
		let asking = self.asking.get();
		let delete = asking.is_none().then(|| {
			self.back(
				Button(messages.operator_delete_organization())
					.aria_busy(self.is_busy())
					.on_press(move || this.ask(Asking::Delete))
					.class(appearance.class(Part::DangerButton)),
				Asking::Delete,
			)
		});
		let mut body = vec![row(
			overview.name.clone(),
			[],
			[
				overview.slug.clone(),
				messages.made_on(&messages.date(overview.created_at)),
				messages.id_detail(&overview.id.to_string()),
			],
			delete,
		)];

		if asking == Some(Asking::Delete) {
			body.push(self.delete_form(&overview.slug, deleted));
		} else {
			body.extend(self.problem_at(Spot::Organization));
		}

		section(
			messages.operator_organization_title(),
			messages.operator_organization_description(),
			body,
		)
	}

	/// What deleting asks: the organization's slug, typed.
	fn delete_form(&self, slug: &str, deleted: Option<&Then>) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let this = *self;
		let typed = self.typed;
		let busy = self.is_busy();
		let prompt = messages.operator_delete_organization_prompt(slug);
		let matches = typed.with(|typed| confirms(typed, slug));
		let then = deleted.cloned();

		let delete = {
			let slug = slug.to_owned();
			let then = then.clone();
			move || {
				if typed.with_untracked(|typed| confirms(typed, &slug)) {
					this.change(
						OrganizationAction::Delete,
						Spot::Organization,
						None,
						then.clone(),
					);
				}
			}
		};

		View()
			.class(appearance.class(Part::Form))
			.child(field(
				prompt.clone(),
				TextInput()
					.aria_label(prompt)
					.aria_required(true)
					.autocomplete("off")
					.placeholder(slug.to_owned())
					.value(typed.get_untracked())
					.on_change(move |text| typed.set(text.to_owned()))
					.submit_label(SubmitLabel::Go)
					.on_key(on_enter(delete))
					.focus_on(self.answer_focus)
					.class(appearance.class(Part::Input)),
			))
			.children(self.problem_at(Spot::Organization))
			.child(
				View()
					.class(appearance.class(Part::RowActions))
					.child(
						Button(if busy {
							messages.working()
						} else {
							messages.operator_delete_organization()
						})
						.enabled(matches)
						.aria_busy(busy)
						.on_press(move || {
							if untrack(|| this.is_busy()) {
								return;
							}

							this.change(
								OrganizationAction::Delete,
								Spot::Organization,
								None,
								then.clone(),
							);
						})
						.class(appearance.class(Part::DangerButton)),
					)
					.child(self.cancel()),
			)
	}

	/// Who's in it, with Open, Make owner, and Remove.
	fn members(&self, overview: &OrganizationOverview, account: Option<&Open<Account>>) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let asking = self.asking.get();
		let mut body = Vec::new();

		if overview.members.is_empty() {
			body.push(Status(messages.operator_no_members()).class(appearance.class(Part::Empty)));
		}

		for member in &overview.members {
			body.push(self.member(member, asking, account));

			match asking {
				Some(Asking::Owner(id)) if id == member.account_id => {
					body.push(self.member_form(member, &overview.name, true));
				}

				Some(Asking::Remove(id)) if id == member.account_id => {
					body.push(self.member_form(member, &overview.name, false));
				}

				_ => {}
			}
		}

		if !matches!(asking, Some(Asking::Owner(_) | Asking::Remove(_))) {
			body.extend(self.problem_at(Spot::Members));
		}

		// Always there and first, so it keeps its place however many
		// members there are, and a change is announced as it happens.
		body.insert(
			0,
			notice(self.notice.get().and_then(|done| match done {
				Done::Owner(who) => Some(messages.operator_made_owner(&who)),
				Done::Removed(who) => Some(messages.operator_removed(&who)),
				Done::LinkEnded => None,
			})),
		);

		section_focusing(
			messages.members_title(),
			messages.operator_members_description(),
			body,
			self.members_focus,
		)
	}

	/// One member: who, their role, when they joined, and what support can
	/// do. The operator's own membership only shows.
	fn member(
		&self,
		member: &MemberInfo,
		asking: Option<Asking>,
		account: Option<&Open<Account>>,
	) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let this = *self;
		let who = who(member);
		let id = member.account_id;
		let badges = [
			Some(messages.organization_role(&member.role)),
			member.you.then(|| messages.you_badge()),
		]
		.into_iter()
		.flatten();
		let mut actions: Vec<Element> = account
			.cloned()
			.map(|open| {
				Button(messages.operator_open())
					.aria_label(messages.operator_open_label(&who))
					.on_press(move || open(id))
					.class(appearance.class(Part::LinkButton))
			})
			.into_iter()
			.collect();

		if !member.you && asking.is_none() {
			let busy = self.is_busy();

			if member.role != OWNER_ROLE {
				actions.push(
					self.back(
						Button(messages.operator_make_owner())
							.aria_label(messages.operator_make_owner_label(&who))
							.aria_busy(busy)
							.on_press(move || this.ask(Asking::Owner(id)))
							.class(appearance.class(Part::LinkButton)),
						Asking::Owner(id),
					),
				);
			}

			actions.push(
				self.back(
					Button(messages.remove())
						.aria_label(messages.remove_member_label(&who))
						.aria_busy(busy)
						.on_press(move || this.ask(Asking::Remove(id)))
						.class(appearance.class(Part::LinkButton)),
					Asking::Remove(id),
				),
			);
		}

		row(
			who,
			badges,
			[messages.joined_on(&messages.date(member.joined_at))],
			actions,
		)
	}

	/// What making a member an owner, or taking them out, asks.
	fn member_form(&self, member: &MemberInfo, organization: &str, owner: bool) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let this = *self;
		let busy = self.is_busy();
		let who = who(member);
		let account = member.account_id;
		let (explained, label, class) = if owner {
			(
				messages.operator_make_owner_explained(&who, organization),
				messages.operator_make_owner(),
				Part::PrimaryButton,
			)
		} else {
			(
				messages.operator_remove_explained(&who, organization),
				messages.remove(),
				Part::DangerButton,
			)
		};

		let go = move || {
			let (action, done) = if owner {
				(
					OrganizationAction::SetRole {
						account,
						role: OWNER_ROLE.to_owned(),
					},
					Done::Owner(who.clone()),
				)
			} else {
				(
					OrganizationAction::Remove { account },
					Done::Removed(who.clone()),
				)
			};

			this.change(action, Spot::Members, Some(done), None);
		};

		View()
			.class(appearance.class(Part::Form))
			.child(Text(explained).class(appearance.class(Part::Hint)))
			.children(self.problem_at(Spot::Members))
			.child(
				View()
					.class(appearance.class(Part::RowActions))
					.child(
						Button(if busy { messages.working() } else { label })
							.aria_busy(busy)
							.on_press(move || {
								if !untrack(|| this.is_busy()) {
									go();
								}
							})
							.focus_on(self.answer_focus)
							.class(appearance.class(class)),
					)
					.child(self.cancel()),
			)
	}

	/// The setup link for its IT admin: the one just made, the one that
	/// works now with End, or a form that makes one.
	fn setup_link(&self, overview: &OrganizationOverview) -> Option<Element> {
		if overview.offers.is_empty() && overview.setup_link.is_none() {
			return None;
		}

		let messages = use_messages();
		let mut body = Vec::new();
		body.extend(self.made());

		match &overview.setup_link {
			Some(link) => body.push(self.link(link)),

			None if self.made.with(Option::is_none) => {
				body.push(self.link_form(overview.offers));
			}

			None => {}
		}

		// Always there and first, so it keeps its place whatever is shown,
		// and ending the link is announced as it happens.
		body.insert(
			0,
			notice(
				matches!(self.notice.get(), Some(Done::LinkEnded))
					.then(|| messages.setup_link_ended()),
			),
		);
		body.extend(self.problem_at(Spot::SetupLink));

		Some(section_focusing(
			messages.setup_link_title(),
			messages.operator_setup_link_description(),
			body,
			self.link_focus,
		))
	}

	/// The link just made, until the operator says they copied it.
	fn made(&self) -> Option<Element> {
		let appearance = use_appearance();
		let messages = use_messages();
		let made = self.made.get()?;
		let shown = self.made;
		let end_focus = self.end_focus;

		Some(
			View()
				.class(appearance.class(Part::Form))
				.child(
					// Focus comes here as it's shown, so it's read first.
					Status(messages.setup_link_once(made.emailed.as_deref()))
						.tab_index(-1)
						.focus_on(self.made_focus)
						.class(appearance.class(Part::Notice)),
				)
				.child(field(
					messages.setup_link_label(),
					Text(made.link).class(appearance.class(Part::Secret)),
				))
				.child(
					View().class(appearance.class(Part::RowActions)).child(
						Button(messages.copied_secret())
							.on_press(move || {
								shown.set(None);
								end_focus.request();
							})
							.class(appearance.class(Part::PrimaryButton)),
					),
				),
		)
	}

	/// The link that works now: who it's for or who opened it, what it
	/// sets up and until when, and End.
	fn link(&self, link: &SetupLinkInfo) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let this = *self;
		let busy = self.is_busy();
		let opened = link.claimed_at.map(|at| {
			messages.setup_link_opened(
				link.claimed_by.as_ref().map(|address| address.as_str()),
				&messages.date(at),
			)
		});
		let who = opened.unwrap_or_else(|| {
			messages.setup_link_for(link.email.as_ref().map(|address| address.as_str()))
		});
		let covers = messages.setup_link_covers(
			&messages.setup_parts(link.parts),
			&messages.date(link.expires_at),
		);

		row(
			messages.setup_link_label(),
			link.claimed_at.map(|_| messages.setup_link_opened_badge()),
			[who, covers],
			[Button(if self.change.is_pending() {
				messages.working()
			} else {
				messages.setup_link_end()
			})
			.aria_label(messages.setup_link_end_label())
			.aria_busy(busy)
			.focus_on(self.end_focus)
			.on_press(move || {
				if untrack(|| this.is_busy()) {
					return;
				}

				this.change(
					OrganizationAction::RevokeSetupLink,
					Spot::SetupLink,
					Some(Done::LinkEnded),
					None,
				);
			})
			.class(appearance.class(Part::LinkButton))],
		)
	}

	/// What a new link sets up, of what the app `offers`, who it's for,
	/// and "Make a link".
	fn link_form(&self, offers: SetupParts) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let this = *self;
		let busy = self.is_busy();
		let making = self.create.is_pending();
		let chosen = covered(self.parts.get(), offers);
		let parts = self.parts;
		let email = self.email;

		let label = messages.setup_link_email();

		View()
			.class(appearance.class(Part::Form))
			.children(
				SetupPart::ALL
					.into_iter()
					.filter(|part| part.covered_by(offers))
					.map(|part| {
						let on = part.covered_by(chosen);
						let name = messages.setup_part(part);
						let detail = messages.setup_part_detail(part);

						Pressable(name.clone())
							.aria_pressed(on)
							.aria_description(detail.clone())
							.aria_busy(busy)
							.on_press(move || {
								if !untrack(|| this.is_busy()) {
									parts.update(|parts| *parts = part.set(*parts, !on));
								}
							})
							.class(appearance.class(if on {
								Part::ChoiceSelected
							} else {
								Part::Choice
							}))
							.child(Text(name).class(appearance.class(Part::RowTitle)))
							.child(Text(detail).class(appearance.class(Part::RowDetail)))
					}),
			)
			.child(field(
				label.clone(),
				View()
					.class(appearance.class(Part::Field))
					.child(
						TextInput()
							.aria_label(label)
							.keyboard(Keyboard::Email)
							.autocomplete("off")
							.value(email.get_untracked())
							.on_change(move |text| email.set(text.to_owned()))
							.submit_label(SubmitLabel::Go)
							.on_key(on_enter(move || this.make_link(offers)))
							.class(appearance.class(Part::Input)),
					)
					.child(
						Text(messages.setup_link_email_hint()).class(appearance.class(Part::Hint)),
					),
			))
			.child(
				View().class(appearance.class(Part::RowActions)).child(
					Button(if making {
						messages.working()
					} else {
						messages.setup_link_make()
					})
					.enabled(!chosen.is_empty())
					.aria_busy(busy)
					.on_press(move || {
						if !untrack(|| this.is_busy()) {
							this.make_link(offers);
						}
					})
					.class(appearance.class(Part::PrimaryButton)),
				),
			)
	}

	fn cancel(&self) -> Element {
		let this = *self;

		Button(use_messages().cancel())
			.aria_busy(self.is_busy())
			.on_press(move || {
				if untrack(|| this.is_busy()) {
					return;
				}

				this.close();
				this.back_focus.request();
			})
			.class(use_appearance().class(Part::LinkButton))
	}

	/// `button`, which asked `asking`: it takes focus back as the question
	/// closes.
	fn back(&self, button: Element, asking: Asking) -> Element {
		if self.asked.get() == Some(asking) {
			button.focus_on(self.back_focus)
		} else {
			button
		}
	}

	/// What went wrong with the change asked in `spot`.
	fn problem_at(&self, spot: Spot) -> Option<Element> {
		problem(
			self.problem
				.get()
				.filter(|(at, _)| *at == spot)
				.map(|(_, error)| error),
		)
	}

	fn is_busy(&self) -> bool {
		self.change.is_pending() || self.create.is_pending() || self.proof.is_asking()
	}

	/// Asks before it acts, with focus on what answers.
	fn ask(&self, asking: Asking) {
		if untrack(|| self.is_busy()) {
			return;
		}

		self.typed.set(String::new());
		self.problem.set(None);
		self.notice.set(None);
		self.asked.set(Some(asking));
		self.asking.set(Some(asking));
		self.answer_focus.request();
	}

	/// Stops asking, and forgets what was typed.
	fn close(&self) {
		self.asking.set(None);
		self.typed.set(String::new());
		self.problem.set(None);
	}

	/// Makes the change, then says `done`, or runs `then` once it's
	/// deleted.
	fn change(
		&self,
		action: OrganizationAction,
		spot: Spot,
		done: Option<Done>,
		then: Option<Then>,
	) {
		let Some(organization) = self.organization.get_untracked() else {
			return;
		};

		if self.change.is_pending() {
			return;
		}

		let this = *self;
		let again = (action.clone(), done.clone(), then.clone());
		let deleting = matches!(action, OrganizationAction::Delete);
		self.problem.set(None);
		self.notice.set(None);
		self.change.mutate_with(
			OrganizationFix {
				routes: self.routes.get_untracked(),
				organization,
				action,
			},
			MutateCallbacks::new()
				.on_success(move |_| {
					this.close();

					if deleting {
						this.deleted.set(Some(organization));

						if let Some(then) = then {
							then();
						}
					} else {
						// The buttons pressed go with the change: focus
						// goes to the section's title, where it's said.
						if matches!(done, Some(Done::LinkEnded)) {
							this.made.set(None);
							this.link_focus.request();
						} else {
							this.members_focus.request();
						}

						this.notice.set(done);
					}
				})
				.on_error(move |args| {
					let retry = move || {
						let (action, done, then) = again.clone();
						this.change(action, spot, done, then);
					};

					if !this.proof.refused(&args.error, retry) {
						this.problem.set(Some((spot, args.error)));
					}
				}),
		);
	}

	/// Makes a setup link for what's chosen of what the app `offers`, and
	/// shows it.
	fn make_link(&self, offers: SetupParts) {
		let Some(organization) = self.organization.get_untracked() else {
			return;
		};
		let parts = covered(self.parts.get_untracked(), offers);

		if self.create.is_pending() || parts.is_empty() {
			return;
		}

		let this = *self;
		let email = self.email.get_untracked().trim().to_owned();
		self.made.set(None);
		self.notice.set(None);
		self.problem.set(None);
		self.create.mutate_with(
			OperatorSetupLink {
				routes: self.routes.get_untracked(),
				organization,
				create: CreateSetupLink {
					email: (!email.is_empty()).then_some(email),
					parts,
				},
			},
			MutateCallbacks::new()
				.on_success(
					move |made: SuccessArgs<SetupLinkMade, OperatorSetupLink, ()>| {
						let made = made.data;
						let emailed = made
							.emailed
							.then(|| made.setup.email.map(|address| address.to_string()))
							.flatten();
						this.email.set(String::new());
						this.parts.set(EVERY_PART);
						this.made.set(Some(Made {
							link: made.link,
							emailed,
						}));
						this.made_focus.request();
					},
				)
				.on_error(move |args| {
					if this
						.proof
						.refused(&args.error, move || this.make_link(offers))
					{
						this.create.reset();
					} else {
						this.problem.set(Some((Spot::SetupLink, args.error)));
					}
				}),
		);
	}
}

/// What the page calls a member: their address, or that they have none.
fn who(member: &MemberInfo) -> String {
	member.email.as_ref().map_or_else(
		|| use_messages().member_without_email(),
		|email| email.as_str().to_owned(),
	)
}

/// Whether `typed` is the organization's slug, without regard to case or
/// the spaces around it.
fn confirms(typed: &str, slug: &str) -> bool {
	typed.trim().eq_ignore_ascii_case(slug.trim())
}

/// What's chosen of what's `offered`.
const fn covered(chosen: SetupParts, offered: SetupParts) -> SetupParts {
	SetupParts {
		domains: chosen.domains && offered.domains,
		sso: chosen.sso && offered.sso,
		directory: chosen.directory && offered.directory,
	}
}

/// The invitations still waiting, when there are any.
fn invitations(overview: &OrganizationOverview) -> Option<Element> {
	if overview.invitations.is_empty() {
		return None;
	}

	let messages = use_messages();
	let body = overview.invitations.iter().map(|invitation| {
		let detail =
			messages.invitation_detail(&invitation.role, &messages.date(invitation.expires_at));
		let by = invitation
			.invited_by
			.as_ref()
			.map(|by| messages.operator_invited_by(by.as_str()));

		row(
			invitation.email.as_str().to_owned(),
			[],
			[Some(detail), by].into_iter().flatten(),
			[],
		)
	});

	Some(section(
		messages.pending_invitations_title(),
		messages.pending_invitations_description(),
		body,
	))
}

/// Its domains, how each was proved, and how people there join, when it
/// has any.
fn domains(overview: &OrganizationOverview) -> Option<Element> {
	if overview.domains.is_empty() {
		return None;
	}

	let messages = use_messages();
	let body = overview.domains.iter().map(|domain| {
		let badge = if domain.verified() {
			messages.verified_badge()
		} else {
			messages.unverified_badge()
		};

		let proved = domain
			.owned_at
			.map(|at| messages.domain_verified_by_dns(&messages.date(at)))
			.or_else(|| {
				domain
					.affiliated_at
					.map(|at| messages.domain_verified_by_email(&messages.date(at)))
			});
		let elsewhere = (domain.owned_elsewhere && domain.owned_at.is_none())
			.then(|| messages.domain_owned_elsewhere());

		row(
			domain.domain.clone(),
			[badge],
			[
				proved,
				Some(messages.enrollment(domain.enrollment)),
				elsewhere,
			]
			.into_iter()
			.flatten(),
			[],
		)
	});

	Some(section(
		messages.domains_title(),
		messages.operator_domains_description(),
		body,
	))
}

/// How its people sign in: its policy, its single sign-on, and its
/// directory sync.
fn sign_in(overview: &OrganizationOverview) -> Element {
	let messages = use_messages();
	let policy = &overview.policy;
	let provider = overview
		.sso
		.as_ref()
		.map_or_else(|| messages.sso_title(), |sso| sso.name.clone());
	let mut body = vec![row(
		messages.policy_title(),
		[],
		[
			messages.operator_policy_sso(policy.require_sso, &provider),
			messages.operator_policy_second_step(policy.require_second_step),
			messages.operator_policy_hours(policy.session_hours),
		],
		[],
	)];

	if let Some(sso) = &overview.sso {
		let badge = if sso.enabled {
			messages.sso_on_badge()
		} else {
			messages.sso_off_badge()
		};

		let test = sso.last_test.as_ref().map(|test| {
			let at = messages.date(test.tested_at);
			match &test.error {
				Some(why) => messages.sso_test_failed(&at, why),
				None => {
					messages.sso_test_worked(&at, test.email.as_ref().map(|email| email.as_str()))
				}
			}
		});

		body.push(row(
			sso.name.clone(),
			[badge],
			[
				Some(messages.sso_protocol(sso.protocol)),
				Some(sso.issuer.clone()),
				test,
			]
			.into_iter()
			.flatten(),
			[],
		));
	}

	if let Some(directory) = &overview.directory {
		body.push(row(
			messages.directory_title(),
			[],
			[
				messages.directory_people(directory.users, directory.active_users),
				messages.directory_last_synced(
					directory
						.last_used_at
						.map(|at| messages.date(at))
						.as_deref(),
				),
			],
			[],
		));
	}

	section(
		messages.operator_sign_in_title(),
		messages.operator_sign_in_description(),
		body,
	)
}

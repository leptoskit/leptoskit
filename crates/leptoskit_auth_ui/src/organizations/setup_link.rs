//! The organization page's setup link, on its General page, for those who
//! may set up single sign-on (`sso:manage`, owners unless the app says
//! otherwise): a link that lets the organization's IT admin set up its
//! domains, single sign-on, or directory sync without joining it, shown
//! once when it's made, who it's for and whether they've opened it, and
//! ending it.

use leptoskit_auth::ActiveOrganization;
use leptoskit_auth::CreateSetupLink;
use leptoskit_auth::ErrorResponse;
use leptoskit_auth::MANAGE_SSO;
use leptoskit_auth::Organization;
use leptoskit_auth::SETUP_ROLE;
use leptoskit_auth::SetupLinkInfo;
use leptoskit_auth::SetupLinkMade;
use leptoskit_auth::SetupParts;
use leptoskit_auth::client::SetupLinkFor;
use leptoskit_auth::client::create_setup_link;
use leptoskit_auth::client::revoke_setup_link;
use leptoskit_auth::client::setup_link;
use leptoskit_db::Id;
use leptoskit_native::SubmitLabel;
use leptoskit_native::Element;
use leptoskit_native::FocusRequest;
use leptoskit_native::Keyboard;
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
use leptoskit_reactive::Signal;
use leptoskit_reactive::Update;
use leptoskit_reactive::untrack;

use crate::Element as Part;
use crate::SetupPart;
use crate::parts::field;
use crate::parts::notice;
use crate::parts::on_enter;
use crate::parts::problem;
use crate::parts::row;
use crate::parts::section_focusing;
use crate::parts::unloaded;
use crate::proof::Proof;
use crate::use_appearance;
use crate::use_messages;

/// A link just made, until the person says they copied it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Made {
	/// Its address.
	link: String,
	/// The address it was emailed to, if it was.
	emailed: Option<String>,
}

/// Every part, which a new link covers until the person says otherwise.
const EVERY_PART: SetupParts = SetupParts {
	domains: true,
	sso: true,
	directory: true,
};

/// The setup link section's state.
#[derive(Clone, Copy)]
pub(super) struct SetupLinkState {
	proof: Proof,
	link: QueryHandle<Option<SetupLinkInfo>, ErrorResponse>,
	create: MutationHandle<SetupLinkFor, SetupLinkMade, ErrorResponse>,
	revoke: MutationHandle<Id<Organization>, (), ErrorResponse>,
	/// What the next link sets up, of what there is to.
	parts: RwSignal<SetupParts>,
	/// The IT admin's address, if the person gives one.
	email: RwSignal<String>,
	/// The link just made.
	made: RwSignal<Option<Made>>,
	/// Whether the link was just ended, to say so.
	ended: RwSignal<bool>,
	/// Why making or ending a link failed.
	problem: RwSignal<Option<ErrorResponse>>,
	/// Focus: the link just made, as it's shown; End, once it's copied;
	/// the section's title, once the link is ended.
	made_focus: FocusRequest,
	end_focus: FocusRequest,
	title_focus: FocusRequest,
}

impl SetupLinkState {
	/// It loads while `shown` and the session works in an organization
	/// whose single sign-on the person may set up as a member.
	pub(super) fn new(
		proof: Proof,
		active: Signal<Option<ActiveOrganization>>,
		shown: impl Fn() -> bool + Send + Sync + 'static,
	) -> Self {
		let organization = move || active.get().map(|organization| organization.id);
		let managing = move || {
			shown()
				&& active
					.get()
					.is_some_and(|organization| makes(&organization))
		};

		Self {
			proof,
			link: use_query_with(
				setup_link(),
				organization,
				QueryObserverOptions::default().with_enabled(managing),
			),
			create: use_mutation(create_setup_link()),
			revoke: use_mutation(revoke_setup_link()),
			parts: RwSignal::new(EVERY_PART),
			email: RwSignal::new(String::new()),
			made: RwSignal::new(None),
			ended: RwSignal::new(false),
			problem: RwSignal::new(None),
			made_focus: FocusRequest::new(),
			end_focus: FocusRequest::new(),
			title_focus: FocusRequest::new(),
		}
	}

	/// Forgets the link shown and what was typed, for another
	/// organization.
	pub(super) fn reset(&self) {
		self.parts.set(EVERY_PART);
		self.email.set(String::new());
		self.made.set(None);
		self.ended.set(false);
		self.problem.set(None);
		self.create.reset();
	}

	/// The section, for members who may make a link, when the server and
	/// their role leave something `available` to set up.
	pub(super) fn view(
		&self,
		organization: &ActiveOrganization,
		available: SetupParts,
	) -> Option<Element> {
		if !makes(organization) || available.is_empty() {
			return None;
		}

		let messages = use_messages();
		let mut body = Vec::new();

		match (self.link.data(), self.link.error()) {
			(None, Some(error)) if error.error == "not_found" => return None,
			(Some(link), _) => {
				body.extend(self.made());
				body.push(match &link {
					Some(link) => self.link(organization.id, link),
					None => self.form(organization.id, available),
				});
			}
			(None, error) => {
				let link = self.link;
				body.push(unloaded(error, move || drop(link.refetch())));
			}
		}

		// Always there, so ending the link is announced as it happens.
		body.insert(0, notice(
			self.ended
				.get()
				.then(|| messages.setup_link_ended()),
		));
		body.extend(problem(self.problem.get()));

		Some(section_focusing(
			messages.setup_link_title(),
			messages.setup_link_description(),
			body,
			self.title_focus,
		))
	}

	fn is_busy(&self) -> bool {
		self.create.is_pending() || self.revoke.is_pending()
	}

	/// What a new link sets up, who it's for, and "Make a link".
	fn form(&self, organization: Id<Organization>, available: SetupParts) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let this = *self;
		let busy = self.is_busy();
		let making = self.create.is_pending();
		let chosen = covered(self.parts.get(), available);
		let parts = self.parts;
		let email = self.email;
		let label = messages.setup_link_email();
		let make = move || this.make(organization, available);

		View()
			.class(appearance.class(Part::Form))
			.children(
				SetupPart::ALL
					.into_iter()
					.filter(|part| part.covered_by(available))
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
							.on_key(on_enter(make))
							.aria_described_by(["lk-setup-link-email-hint".to_owned()])
							.class(appearance.class(Part::Input)),
					)
					.child(
						Text(messages.setup_link_email_hint())
							.id("lk-setup-link-email-hint")
							.class(appearance.class(Part::Hint)),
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
					.on_press(make)
					// The page's one primary is its profile's Save: a setup
					// link is one of its quieter tools.
					.class(appearance.class(Part::SecondaryButton)),
				),
			)
	}

	/// The link just made, until the person says they copied it.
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
	/// sets up and until when, and "End".
	fn link(&self, organization: Id<Organization>, link: &SetupLinkInfo) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let this = *self;
		let busy = self.is_busy();
		let ending = self.revoke.is_pending();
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
			[Button(if ending {
				messages.working()
			} else {
				messages.setup_link_end()
			})
			.aria_label(messages.setup_link_end_label())
			.aria_busy(busy)
			.on_press(move || this.end(organization))
			.focus_on(self.end_focus)
			.class(appearance.class(Part::LinkButton))],
		)
	}

	/// Makes a link for what's chosen of what's `available`, once the
	/// person proves it's them if the server asks, and shows it.
	fn make(&self, organization: Id<Organization>, available: SetupParts) {
		let parts = covered(self.parts.get_untracked(), available);

		if parts.is_empty() || untrack(|| self.is_busy()) {
			return;
		}

		let this = *self;
		let email = self.email.get_untracked().trim().to_owned();
		self.made.set(None);
		self.ended.set(false);
		self.problem.set(None);
		self.create.mutate_with(
			SetupLinkFor {
				organization,
				create: CreateSetupLink {
					email: (!email.is_empty()).then_some(email),
					parts,
				},
			},
			MutateCallbacks::new()
				.on_success(move |made: SuccessArgs<SetupLinkMade, SetupLinkFor, ()>| {
					this.show_link(made.data);
				})
				.on_error(move |args| {
					if this.proof.refused(&args.error, move || {
						this.make(organization, available);
					}) {
						this.create.reset();
					} else {
						this.problem.set(Some(args.error));
					}
				}),
		);
	}

	/// Shows the link just made, until the person says they copied it.
	pub(super) fn show_link(&self, made: SetupLinkMade) {
		let emailed = made
			.emailed
			.then(|| made.setup.email.map(|address| address.to_string()))
			.flatten();
		self.email.set(String::new());
		self.parts.set(EVERY_PART);
		self.made.set(Some(Made {
			link: made.link,
			emailed,
		}));
		self.made_focus.request();
	}

	/// Ends the link, for whoever opened it too. Its row goes, so focus
	/// goes to the section's title.
	fn end(&self, organization: Id<Organization>) {
		if untrack(|| self.is_busy()) {
			return;
		}

		let this = *self;
		self.problem.set(None);
		self.revoke.mutate_with(
			organization,
			MutateCallbacks::new()
				.on_success(move |_| {
					this.made.set(None);
					this.ended.set(true);
					this.title_focus.request();
				})
				.on_error(move |args| this.problem.set(Some(args.error))),
		);
	}
}

/// Whether the person makes the organization's setup links: a member who
/// may set up its single sign-on, not an IT admin with a link of their own.
fn makes(organization: &ActiveOrganization) -> bool {
	organization.can(MANAGE_SSO) && organization.role != SETUP_ROLE
}

/// What's chosen of what's `available`.
const fn covered(chosen: SetupParts, available: SetupParts) -> SetupParts {
	SetupParts {
		domains: chosen.domains && available.domains,
		sso: chosen.sso && available.sso,
		directory: chosen.directory && available.directory,
	}
}

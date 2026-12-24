//! The organization page's verified domains, on its General page: adding
//! an email domain, verifying it with a code sent to an address there or
//! with a DNS record, how people at it join, and removing it.

use leptoskit_auth::ActiveOrganization;
use leptoskit_auth::ConfirmDomain;
use leptoskit_auth::DomainEnrollment;
use leptoskit_auth::DomainInfo;
use leptoskit_auth::ErrorResponse;
use leptoskit_auth::MANAGE_DOMAINS;
use leptoskit_auth::Organization;
use leptoskit_auth::OrganizationDomain;
use leptoskit_auth::SETUP_ROLE;
use leptoskit_auth::client::DomainChange;
use leptoskit_auth::client::DomainCodeFor;
use leptoskit_auth::client::DomainConfirmation;
use leptoskit_auth::client::DomainOf;
use leptoskit_auth::client::NewDomain;
use leptoskit_auth::client::add_domain;
use leptoskit_auth::client::check_domain_record;
use leptoskit_auth::client::confirm_domain;
use leptoskit_auth::client::organization_domains;
use leptoskit_auth::client::remove_domain;
use leptoskit_auth::client::send_domain_code;
use leptoskit_auth::client::set_domain_enrollment;
use leptoskit_db::Id;
use leptoskit_native::Capitalize;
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
use leptoskit_reactive::Signal;
use leptoskit_reactive::Update;
use leptoskit_reactive::With;
use leptoskit_reactive::WithUntracked;
use leptoskit_reactive::untrack;

use super::menus::Choice;
use super::menus::OpenMenu;
use super::menus::choice_menu;
use crate::Element as Part;
use crate::parts::CODE_REFUSALS;
use crate::parts::FieldRefusal;
use crate::parts::ResendWait;
use crate::parts::field;
use crate::parts::form_problem;
use crate::parts::notice;
use crate::parts::on_enter;
use crate::parts::pressed;
use crate::parts::problem;
use crate::parts::refuses;
use crate::parts::row;
use crate::parts::section_focusing;
use crate::parts::unloaded;
use crate::use_appearance;
use crate::use_messages;

/// The refusals of a domain typed to add: not a domain, a public or
/// throwaway one, one the organisation has, or one past its tenth.
const DOMAIN_REFUSALS: &[&str] = &["organization_refused"];
/// The refusals of an address typed to verify a domain by: not an address,
/// one the app's rules refuse, or one at another domain.
const ADDRESS_REFUSALS: &[&str] = &[
	"invalid_email",
	"address_not_allowed",
	"organization_refused",
];
/// What the domain field names as its description: its refusal, then its
/// hint, in the order they're seen.
const DOMAIN_PROBLEM_ID: &str = "lk-domain-problem";
const DOMAIN_HINT_ID: &str = "lk-domain-hint";
/// The same for verifying one: the refusal of the address or code typed,
/// and the step's hint or the notice that a code was sent.
const VERIFY_PROBLEM_ID: &str = "lk-domain-verify-problem";
const VERIFY_HINT_ID: &str = "lk-domain-verify-hint";
const NOTICE_ID: &str = "lk-domains-notice";
/// Where the code went, over the Code field, which it describes.
const SENT_ID: &str = "lk-domain-code-sent";

/// How people at a domain may join, in the order its menu offers them.
const ENROLLMENTS: [DomainEnrollment; 3] = [
	DomainEnrollment::Manual,
	DomainEnrollment::AutomaticInvitation,
	DomainEnrollment::AutomaticSuggestion,
];

/// How far verifying a domain by email has got.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Step {
	/// Typing an address at the domain.
	Address,
	/// A code went to this address.
	Code(String),
}

/// What a domain's button just did, besides verifying it.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Said {
	Removed(String),
	Enrollment(String, DomainEnrollment),
}

/// The verified domains section's state.
#[derive(Clone, Copy)]
pub(super) struct DomainsState {
	list: QueryHandle<Vec<DomainInfo>, ErrorResponse>,
	add: MutationHandle<NewDomain, DomainInfo, ErrorResponse>,
	remove: MutationHandle<DomainOf, (), ErrorResponse>,
	enrollment: MutationHandle<DomainChange, DomainInfo, ErrorResponse>,
	send_code: MutationHandle<DomainCodeFor, (), ErrorResponse>,
	confirm: MutationHandle<DomainConfirmation, DomainInfo, ErrorResponse>,
	check: MutationHandle<DomainOf, DomainInfo, ErrorResponse>,
	/// Which enrollment menu is open.
	open: OpenMenu,
	/// Whether the form that adds a domain is open, and what's typed there.
	adding: RwSignal<bool>,
	typed: RwSignal<String>,
	/// The domain being verified, and how far by email.
	verifying: RwSignal<Option<(Id<OrganizationDomain>, Step)>>,
	address: RwSignal<String>,
	code: RwSignal<String>,
	/// The domain just verified.
	verified: RwSignal<Option<String>>,
	/// Why changing a domain's enrollment, or removing it, failed.
	problem: RwSignal<Option<ErrorResponse>>,
	/// Why verifying failed.
	refused: RwSignal<Option<ErrorResponse>>,
	/// A domain removed, or how people join through one changed.
	said: RwSignal<Option<Said>>,
	/// How many codes went to the address being verified: past the first,
	/// the notice says a new one went.
	sends: RwSignal<u32>,
	/// The wait before another code may go to the same address.
	wait: ResendWait,
	/// The domain whose Verify takes focus back as its ways to verify
	/// close.
	verify_of: RwSignal<Option<Id<OrganizationDomain>>>,
	/// Focus: the first thing to answer as verifying opens or moves on;
	/// that domain's Verify as it closes; the domain field as adding
	/// opens; Add a domain as it closes; the section's title as a row
	/// goes.
	verify_focus: FocusRequest,
	verify_back: FocusRequest,
	add_focus: FocusRequest,
	add_opener: FocusRequest,
	title_focus: FocusRequest,
}

impl DomainsState {
	/// The list loads while `shown` and the session works in an
	/// organization whose domains the person manages.
	pub(super) fn new(
		active: Signal<Option<ActiveOrganization>>,
		shown: impl Fn() -> bool + Send + Sync + 'static,
	) -> Self {
		let organization = move || active.get().map(|organization| organization.id);
		let managing = move || {
			shown()
				&& active
					.get()
					.is_some_and(|organization| organization.can(MANAGE_DOMAINS))
		};

		Self {
			list: use_query_with(
				organization_domains(),
				organization,
				QueryObserverOptions::default().with_enabled(managing),
			),
			add: use_mutation(add_domain()),
			remove: use_mutation(remove_domain()),
			enrollment: use_mutation(set_domain_enrollment()),
			send_code: use_mutation(send_domain_code()),
			confirm: use_mutation(confirm_domain()),
			check: use_mutation(check_domain_record()),
			open: OpenMenu::new(),
			adding: RwSignal::new(false),
			typed: RwSignal::new(String::new()),
			verifying: RwSignal::new(None),
			address: RwSignal::new(String::new()),
			code: RwSignal::new(String::new()),
			verified: RwSignal::new(None),
			problem: RwSignal::new(None),
			refused: RwSignal::new(None),
			said: RwSignal::new(None),
			sends: RwSignal::new(0),
			wait: ResendWait::new(),
			verify_of: RwSignal::new(None),
			verify_focus: FocusRequest::new(),
			verify_back: FocusRequest::new(),
			add_focus: FocusRequest::new(),
			add_opener: FocusRequest::new(),
			title_focus: FocusRequest::new(),
		}
	}

	/// Forgets what was typed, for another organization.
	pub(super) fn reset(&self) {
		self.open.set(None);
		self.adding.set(false);
		self.typed.set(String::new());
		self.verified.set(None);
		self.problem.set(None);
		self.stop_verifying();
		self.add.reset();
	}

	/// The section, for those who manage the organization's domains.
	pub(super) fn view(&self, organization: &ActiveOrganization) -> Option<Element> {
		if !organization.can(MANAGE_DOMAINS) {
			return None;
		}

		let appearance = use_appearance();
		let messages = use_messages();
		let mut body = Vec::new();

		match self.list.data() {
			Some(domains) if domains.is_empty() => {
				body.push(Text(messages.no_domains()).class(appearance.class(Part::Empty)));
			}

			Some(domains) => {
				let busy = self.is_busy();
				let verifying = self.verifying.get();
				// A setup link adds and proves domains; only members
				// remove them, or choose who joins through them.
				let member = organization.role != SETUP_ROLE;

				for domain in &domains {
					body.push(self.row(organization.id, domain, busy, member));

					if let Some((_, step)) = verifying.as_ref().filter(|(id, _)| *id == domain.id) {
						body.push(self.verifying(organization.id, domain, step));
					}
				}
			}
			None => {
				let list = self.list;
				body.push(unloaded(self.list.error(), move || drop(list.refetch())));
			}
		}

		// One slot says what happened: a domain verified, removed or
		// changed. Where a code went is the code form's own words, which
		// its field names as its description: focus moves there as a code
		// is sent, so they're read once, not announced here as well.
		// First, so it keeps its place however many domains there are, and
		// its words are announced when they come.
		let said = self.said.get().map(|said| match said {
			Said::Removed(domain) => messages.domain_removed(&domain),
			Said::Enrollment(domain, enrollment) => {
				messages.enrollment_changed(&domain, &messages.enrollment(enrollment))
			}
		});

		body.insert(
			0,
			notice(
				self.verified
					.get()
					.map(|domain| messages.domain_verified(&domain))
					.or(said),
			)
			.id(NOTICE_ID),
		);
		body.extend(problem(self.problem.get()));
		body.push(self.adding(organization.id));

		Some(section_focusing(
			messages.domains_title(),
			messages.domains_description(),
			body,
			self.title_focus,
		))
	}

	fn is_busy(&self) -> bool {
		self.add.is_pending()
			|| self.remove.is_pending()
			|| self.enrollment.is_pending()
			|| self.send_code.is_pending()
			|| self.confirm.is_pending()
			|| self.check.is_pending()
	}

	/// One domain: whether and how it's verified, how people there join,
	/// and Verify and Remove, which only a `member` has, with the choice of
	/// how people join.
	fn row(
		&self,
		organization: Id<Organization>,
		domain: &DomainInfo,
		busy: bool,
		member: bool,
	) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let this = *self;
		let id = domain.id;
		let name = domain.domain.clone();
		let verified = domain.verified();
		let badge = if verified {
			messages.verified_badge()
		} else {
			messages.unverified_badge()
		};

		let details = domain
			.owned_at
			.map(|at| messages.domain_verified_by_dns(&messages.date(at)))
			.or_else(|| {
				domain
					.affiliated_at
					.map(|at| messages.domain_verified_by_email(&messages.date(at)))
			})
			.into_iter()
			.chain(
				(domain.owned_elsewhere && domain.owned_at.is_none())
					.then(|| messages.domain_owned_elsewhere()),
			);
		let choices = ENROLLMENTS
			.into_iter()
			.map(|enrollment| Choice {
				label: messages.enrollment(enrollment),
				value: enrollment,
				current: enrollment == domain.enrollment,
			})
			.collect();
		// Anything but invitations needs a verified domain.
		let [chooser, menu] = choice_menu(
			&format!("lk-enrollment-{id}"),
			messages.enrollment_of(&name),
			messages.enrollment(domain.enrollment),
			choices,
			self.open,
			verified,
			busy,
			{
				let name = name.clone();
				move |enrollment| this.set_enrollment(organization, id, &name, enrollment)
			},
		);
		let open = self
			.verifying
			.with(|verifying| verifying.as_ref().is_some_and(|(at, _)| *at == id));
		let verify = (domain.owned_at.is_none() && !open).then(|| {
			Button(if verified {
				messages.verify_by_dns()
			} else {
				messages.verify()
			})
			.aria_label(messages.verify_domain_label(&name))
			.aria_busy(busy)
			.on_press(move || this.start_verifying(id))
			.class(appearance.class(Part::LinkButton))
		});

		let verify = verify.map(|verify| {
			if self.verify_of.get() == Some(id) {
				verify.focus_on(self.verify_back)
			} else {
				verify
			}
		});
		let remove = member.then(|| {
			let removed = name.clone();
			Button(messages.remove())
				.aria_label(messages.remove_domain_label(&name))
				.aria_busy(busy)
				.on_press(move || this.remove(organization, id, &removed))
				.class(appearance.class(Part::LinkButton))
		});
		let actions = member
			.then_some([chooser, menu])
			.into_iter()
			.flatten()
			.chain(verify)
			.chain(remove);

		row(name, [badge], details, actions)
	}

	/// Verifying `domain` with a code sent to an address there: the address,
	/// then the code.
	fn by_email(
		&self,
		organization: Id<Organization>,
		domain: &DomainInfo,
		step: &Step,
		busy: bool,
	) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let this = *self;
		let id = domain.id;
		let name = domain.domain.clone();

		match step {
			Step::Address => {
				let address = self.address;
				let label = messages.email_label();
				let sending = self.send_code.is_pending();
				let send = move || this.send_code(organization, id);
				let wrong = FieldRefusal::of(
					self.refused.get().as_ref(),
					ADDRESS_REFUSALS,
					VERIFY_PROBLEM_ID,
				);

				// The field, what went wrong with it, then its hint, as
				// every field reads: in the order its description gives.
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
									.autocomplete("email")
									.placeholder(format!("you@{name}"))
									.value(address.get_untracked())
									.on_change(move |text| address.set(text.to_owned()))
									.submit_label(SubmitLabel::Go)
									.on_key(on_enter(send))
									.focus_on(self.verify_focus)
									.class(appearance.class(Part::Input)),
								&[VERIFY_HINT_ID],
							),
						)
						.children(wrong.said())
						.child(
							Text(messages.domain_email_hint(&name))
								.id(VERIFY_HINT_ID)
								.class(appearance.class(Part::Hint)),
						),
					)
					.child(
						View().class(appearance.class(Part::RowActions)).child(
							Button(if sending {
								messages.working()
							} else {
								messages.send_code()
							})
							.enabled(address.with(|address| !address.trim().is_empty()))
							.aria_busy(busy)
							.on_press(pressed(send))
							.class(appearance.class(Part::PrimaryButton)),
						),
					)
			}

			Step::Code(email) => {
				let code = self.code;
				let label = messages.code_label();
				let confirming = self.confirm.is_pending();
				let send = move || this.confirm(organization, id);
				let wrong = FieldRefusal::of(
					self.refused.get().as_ref(),
					CODE_REFUSALS,
					VERIFY_PROBLEM_ID,
				);
				let went = if self.sends.get() > 1 {
					messages.new_code_sent(email)
				} else {
					messages.domain_code_sent(email)
				};

				View()
					.class(appearance.class(Part::Form))
					.child(Text(went).id(SENT_ID).class(appearance.class(Part::Hint)))
					.child(
						field(
							label.clone(),
							// Described by the words over it that say where
							// the code went.
							wrong.mark(
								TextInput()
									.aria_label(label)
									.aria_required(true)
									// Emailed codes have letters: the full
									// keyboard, in capitals.
									.capitalize(Capitalize::Characters)
									.autocorrect(false)
									.autocomplete("one-time-code")
									.value(code.get_untracked())
									.on_change(move |text| code.set(text.to_owned()))
									.submit_label(SubmitLabel::Go)
									.on_key(on_enter(send))
									.focus_on(self.verify_focus)
									.class(appearance.class(Part::CodeInput)),
								&[SENT_ID],
							),
						)
						.children(wrong.said()),
					)
					.child(
						View()
							.class(appearance.class(Part::RowActions))
							.child(
								Button(if confirming {
									messages.working()
								} else {
									messages.verify()
								})
								.enabled(code.with(|code| !code.trim().is_empty()))
								.aria_busy(busy)
								.on_press(pressed(send))
								.class(appearance.class(Part::PrimaryButton)),
							)
							// Another code to the same address, without
							// starting over, beside the button that uses it.
							.child(
								Button(messages.send_new_code())
									.aria_busy(busy)
									.on_press(
										self.wait.press(move || this.send_code(organization, id)),
									)
									.class(appearance.class(Part::LinkButton)),
							),
					)
					.child(self.wait.status())
			}
		}
	}

	/// The ways to verify `domain`: a code sent to an address there, until
	/// it's verified, and its DNS record.
	fn verifying(
		&self,
		organization: Id<Organization>,
		domain: &DomainInfo,
		step: &Step,
	) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let this = *self;
		let id = domain.id;
		let name = domain.domain.clone();
		let busy = self.is_busy();
		let by_email =
			(!domain.verified()).then(|| self.by_email(organization, domain, step, busy));
		let checking = self.check.is_pending();
		let check = Button(if checking {
			messages.working()
		} else {
			messages.check_dns_record()
		})
		.aria_busy(busy)
		.on_press(move || this.check(organization, id))
		.class(appearance.class(Part::SecondaryButton));
		// A verified domain has no address step: its check takes focus.
		let check = if domain.verified() {
			check.focus_on(self.verify_focus)
		} else {
			check
		};

		let by_dns = View()
			.class(appearance.class(Part::Form))
			.child(
				Text(messages.domain_dns_hint(&name, domain.verified()))
					.class(appearance.class(Part::Hint)),
			)
			.child(field(
				messages.dns_record_type(),
				Text("TXT").class(appearance.class(Part::Secret)),
			))
			.child(field(
				messages.dns_record_name(),
				Text(domain.record.name.clone()).class(appearance.class(Part::Secret)),
			))
			.child(field(
				messages.dns_record_value(),
				Text(domain.record.value.clone()).class(appearance.class(Part::Secret)),
			))
			.child(
				View()
					.class(appearance.class(Part::RowActions))
					.child(check)
					.child(
						Button(messages.cancel())
							.aria_busy(busy)
							.on_press(move || this.cancel_verifying())
							.class(appearance.class(Part::LinkButton)),
					),
			);

		// A refusal of what was typed is said under its field; any other
		// (a DNS record not found yet, a rate limit) under the buttons.
		let fields: &[&[&str]] = match step {
			Step::Address if !domain.verified() => &[ADDRESS_REFUSALS],

			Step::Code(_) if !domain.verified() => &[CODE_REFUSALS],
			_ => &[],
		};

		View()
			.class(appearance.class(Part::Form))
			.children(by_email)
			.child(by_dns)
			.children(form_problem(self.refused.get(), fields))
	}

	/// The button that starts adding a domain, or the form that adds it.
	fn adding(&self, organization: Id<Organization>) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let this = *self;
		let busy = self.is_busy();

		if !self.adding.get() {
			return View().class(appearance.class(Part::RowActions)).child(
				Button(messages.add_domain())
					.aria_busy(busy)
					.on_press(move || {
						if untrack(|| this.is_busy()) {
							return;
						}

						this.add.reset();
						this.typed.set(String::new());
						this.adding.set(true);
						this.add_focus.request();
					})
					.focus_on(self.add_opener)
					.class(appearance.class(Part::SecondaryButton)),
			);
		}

		let typed = self.typed;
		let label = messages.domain_label();
		let sending = self.add.is_pending();
		let send = move || this.add(organization);
		let refused = self.add.error();
		let wrong = FieldRefusal::of(refused.as_ref(), DOMAIN_REFUSALS, DOMAIN_PROBLEM_ID);

		View()
			.class(appearance.class(Part::Form))
			// The field, what's wrong with it, then its hint, in the order
			// its description names them.
			.child(field(
				label.clone(),
				View()
					.class(appearance.class(Part::Field))
					.child(
						wrong.mark(
							TextInput()
								.aria_label(label)
								.aria_required(true)
								.keyboard(Keyboard::Url)
								.autocomplete("off")
								.placeholder("acme.com")
								.value(typed.get_untracked())
								.on_change(move |text| typed.set(text.to_owned()))
								.submit_label(SubmitLabel::Go)
								.on_key(on_enter(send))
								.focus_on(self.add_focus)
								.class(appearance.class(Part::Input)),
							&[DOMAIN_HINT_ID],
						),
					)
					.children(wrong.said())
					.child(
						Text(messages.domain_hint())
							.id(DOMAIN_HINT_ID)
							.class(appearance.class(Part::Hint)),
					),
			))
			.children(form_problem(refused, &[DOMAIN_REFUSALS]))
			.child(
				View()
					.class(appearance.class(Part::RowActions))
					.child(
						Button(if sending {
							messages.working()
						} else {
							messages.add()
						})
						.enabled(typed.with(|typed| !typed.trim().is_empty()))
						.aria_busy(busy)
						.on_press(pressed(send))
						.class(appearance.class(Part::PrimaryButton)),
					)
					.child(
						Button(messages.cancel())
							.aria_busy(sending)
							.on_press(move || {
								if untrack(|| this.add.is_pending()) {
									return;
								}

								this.adding.set(false);
								this.typed.set(String::new());
								this.add.reset();
								this.add_opener.request();
							})
							.class(appearance.class(Part::LinkButton)),
					),
			)
	}

	/// Adds the domain typed, and asks to verify it unless the person's
	/// own address there did already.
	fn add(&self, organization: Id<Organization>) {
		let domain = self.typed.get_untracked().trim().to_owned();

		if domain.is_empty() || untrack(|| self.is_busy()) {
			return;
		}

		let this = *self;
		self.verified.set(None);
		self.said.set(None);
		self.problem.set(None);
		self.add.mutate_with(
			NewDomain {
				organization,
				domain,
			},
			MutateCallbacks::new()
				.on_success(move |args: SuccessArgs<DomainInfo, NewDomain, ()>| {
					this.adding.set(false);
					this.typed.set(String::new());

					// The form goes: focus to Add a domain, or to the new
					// domain's first way to verify it.
					if args.data.verified() {
						this.verified.set(Some(args.data.domain));
						this.add_opener.request();
					} else {
						this.open_verifying(args.data.id);
					}
				})
				// A refusal of the domain typed: back to the field, which
				// it now describes.
				.on_error(move |args| {
					if refuses(Some(&args.error), DOMAIN_REFUSALS) {
						this.add_focus.request();
					}
				}),
		);
	}

	/// Removes `name`. Its row goes, so focus goes to the section's title.
	fn remove(&self, organization: Id<Organization>, domain: Id<OrganizationDomain>, name: &str) {
		if untrack(|| self.is_busy()) {
			return;
		}

		let this = *self;
		let name = name.to_owned();
		self.problem.set(None);
		self.verified.set(None);
		self.said.set(None);

		if self
			.verifying
			.with_untracked(|verifying| verifying.as_ref().is_some_and(|(at, _)| *at == domain))
		{
			self.stop_verifying();
		}

		self.remove.mutate_with(
			DomainOf {
				organization,
				domain,
			},
			MutateCallbacks::new()
				.on_success(move |_| {
					this.said.set(Some(Said::Removed(name.clone())));
					this.title_focus.request();
				})
				.on_error(move |args| this.problem.set(Some(args.error))),
		);
	}

	/// Changes how people at `name` join; the menu puts focus back on its
	/// button, and the notice says what it is now.
	fn set_enrollment(
		&self,
		organization: Id<Organization>,
		domain: Id<OrganizationDomain>,
		name: &str,
		enrollment: DomainEnrollment,
	) {
		if untrack(|| self.is_busy()) {
			return;
		}

		let this = *self;
		let name = name.to_owned();
		self.problem.set(None);
		self.verified.set(None);
		self.said.set(None);
		self.enrollment.mutate_with(
			DomainChange {
				organization,
				domain,
				enrollment,
			},
			MutateCallbacks::new()
				.on_success(move |_| {
					this.said
						.set(Some(Said::Enrollment(name.clone(), enrollment)));
				})
				.on_error(move |args| this.problem.set(Some(args.error))),
		);
	}

	/// Verify, pressed: opens the ways to verify `domain`.
	fn start_verifying(&self, domain: Id<OrganizationDomain>) {
		if untrack(|| self.is_busy()) {
			return;
		}

		self.open_verifying(domain);
	}

	/// Opens the ways to verify `domain`, starting with an address there,
	/// with focus on the first thing to answer.
	fn open_verifying(&self, domain: Id<OrganizationDomain>) {
		self.stop_verifying();
		self.verified.set(None);
		self.said.set(None);
		self.verify_of.set(Some(domain));
		self.sends.set(0);
		self.verifying.set(Some((domain, Step::Address)));
		self.verify_focus.request();
	}

	/// Cancel, pressed: closes them, with focus back on that domain's
	/// Verify.
	fn cancel_verifying(&self) {
		if untrack(|| self.is_busy()) {
			return;
		}

		self.stop_verifying();
		self.verify_back.request();
	}

	/// Closes them, keeping nothing typed.
	fn stop_verifying(&self) {
		self.verifying.set(None);
		self.address.set(String::new());
		self.code.set(String::new());
		self.refused.set(None);
	}

	/// The domain is verified: the ways to verify it close, and say so.
	fn done(&self, domain: String) {
		self.stop_verifying();
		self.verified.set(Some(domain));
	}

	/// Sends a code to the address typed.
	fn send_code(&self, organization: Id<Organization>, domain: Id<OrganizationDomain>) {
		let email = self.address.get_untracked().trim().to_owned();

		if email.is_empty() || untrack(|| self.is_busy()) {
			return;
		}

		let this = *self;
		self.refused.set(None);
		self.send_code.mutate_with(
			DomainCodeFor {
				organization,
				domain,
				email: email.clone(),
			},
			MutateCallbacks::new()
				.on_success(move |_| {
					this.code.set(String::new());
					this.sends.update(|sends| *sends += 1);
					this.wait.sent();
					this.verifying
						.set(Some((domain, Step::Code(email.clone()))));
					// The address field gives way to the code's.
					this.verify_focus.request();
				})
				.on_error(move |args| this.refused_field(args.error)),
		);
	}

	/// Verifies the domain with the code its address was sent.
	fn confirm(&self, organization: Id<Organization>, domain: Id<OrganizationDomain>) {
		let Some((_, Step::Code(email))) = self.verifying.get_untracked() else {
			return;
		};
		let code = self.code.get_untracked().trim().to_owned();

		if code.is_empty() || untrack(|| self.is_busy()) {
			return;
		}

		let this = *self;
		self.refused.set(None);
		self.confirm.mutate_with(
			DomainConfirmation {
				organization,
				domain,
				confirm: ConfirmDomain { email, code },
			},
			MutateCallbacks::new()
				.on_success(
					move |args: SuccessArgs<DomainInfo, DomainConfirmation, ()>| {
						this.done(args.data.domain);
						// Verify by DNS stays on its row.
						this.verify_back.request();
					},
				)
				.on_error(move |args| this.refused_field(args.error)),
		);
	}

	/// Says what went wrong sending or confirming a code; when it's what
	/// was typed, focus goes back to the field, which it now describes.
	fn refused_field(&self, error: ErrorResponse) {
		let typed = match self.verifying.get_untracked() {
			Some((_, Step::Address)) => refuses(Some(&error), ADDRESS_REFUSALS),
			Some((_, Step::Code(_))) => refuses(Some(&error), CODE_REFUSALS),
			None => false,
		};

		self.refused.set(Some(error));

		if typed {
			self.verify_focus.request();
		}
	}

	/// Looks for the domain's DNS record.
	fn check(&self, organization: Id<Organization>, domain: Id<OrganizationDomain>) {
		if untrack(|| self.is_busy()) {
			return;
		}

		let this = *self;
		self.refused.set(None);
		self.check.mutate_with(
			DomainOf {
				organization,
				domain,
			},
			MutateCallbacks::new()
				.on_success(move |args: SuccessArgs<DomainInfo, DomainOf, ()>| {
					this.done(args.data.domain);
					// Its DNS record proves it: no Verify is left on its
					// row, so focus goes to the section's title.
					this.title_focus.request();
				})
				.on_error(move |args| this.refused.set(Some(args.error))),
		);
	}
}

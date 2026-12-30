//! The organization page's directory sync, on its General page, for those
//! who may set up single sign-on (`sso:manage`, owners unless the app says
//! otherwise): the SCIM base URL to enter at the company's identity
//! provider, the token it calls with, shown once when it's made, when it
//! last called and how many people it keeps, a new token, and turning it
//! off.

use leptoskit_auth::ActiveOrganization;
use leptoskit_auth::DirectoryInfo;
use leptoskit_auth::DirectoryToken;
use leptoskit_auth::ErrorResponse;
use leptoskit_auth::MANAGE_SSO;
use leptoskit_auth::Organization;
use leptoskit_auth::OrganizationDirectory;
use leptoskit_auth::client::create_directory_token;
use leptoskit_auth::client::organization_directory;
use leptoskit_auth::client::remove_directory;
use leptoskit_db::Id;
use leptoskit_native::Element;
use leptoskit_native::FocusRequest;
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
use leptoskit_reactive::RwSignal;
use leptoskit_reactive::Set;
use leptoskit_reactive::Signal;
use leptoskit_reactive::untrack;

use crate::Element as Part;
use crate::parts::field;
use crate::parts::notice;
use crate::parts::problem;
use crate::parts::row;
use crate::parts::section_focusing;
use crate::parts::unloaded;
use crate::proof::Proof;
use crate::use_appearance;
use crate::use_messages;

/// The change that waits for the person to be sure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Asking {
	/// A new token, which stops the old one.
	NewToken,
	/// Turning it off.
	TurnOff,
}

/// The directory sync section's state.
#[derive(Clone, Copy)]
pub(super) struct DirectoryState {
	proof: Proof,
	directory: QueryHandle<OrganizationDirectory, ErrorResponse>,
	create: MutationHandle<Id<Organization>, DirectoryToken, ErrorResponse>,
	remove: MutationHandle<Id<Organization>, (), ErrorResponse>,
	/// The token just made, until the person says they copied it.
	token: RwSignal<Option<String>>,
	/// The change that asks to be sure.
	asking: RwSignal<Option<Asking>>,
	/// Whether it was just turned off, to say so.
	turned_off: RwSignal<bool>,
	/// Why making a token or turning it off failed.
	problem: RwSignal<Option<ErrorResponse>>,
	/// The button that asked, which takes focus back as the question
	/// closes.
	asked: RwSignal<Option<Asking>>,
	/// Focus: the button that answers, as a question opens; the one that
	/// asked, as it closes; the token, once it's made; the section's
	/// title, once it's copied or turned off.
	answer_focus: FocusRequest,
	back_focus: FocusRequest,
	token_focus: FocusRequest,
	title_focus: FocusRequest,
}

impl DirectoryState {
	/// It loads while `shown` and the session works in an organization
	/// whose single sign-on the person may set up.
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
					.is_some_and(|organization| organization.can(MANAGE_SSO))
		};

		Self {
			proof,
			directory: use_query_with(
				organization_directory(),
				organization,
				QueryObserverOptions::default().with_enabled(managing),
			),
			create: use_mutation(create_directory_token()),
			remove: use_mutation(remove_directory()),
			token: RwSignal::new(None),
			asking: RwSignal::new(None),
			turned_off: RwSignal::new(false),
			problem: RwSignal::new(None),
			asked: RwSignal::new(None),
			answer_focus: FocusRequest::new(),
			back_focus: FocusRequest::new(),
			token_focus: FocusRequest::new(),
			title_focus: FocusRequest::new(),
		}
	}

	/// Forgets the token shown and what was asked, for another
	/// organization.
	pub(super) fn reset(&self) {
		self.token.set(None);
		self.asking.set(None);
		self.turned_off.set(false);
		self.problem.set(None);
		self.create.reset();
	}

	/// The section, for those who may set it up. Nothing where the server
	/// doesn't sync directories.
	pub(super) fn view(&self, organization: &ActiveOrganization) -> Option<Element> {
		if !organization.can(MANAGE_SSO) {
			return None;
		}

		let messages = use_messages();
		let appearance = use_appearance();
		let mut body = Vec::new();

		match (self.directory.data(), self.directory.error()) {
			(None, Some(error)) if error.error == "not_found" => return None,
			(Some(sync), _) => {
				if sync.domains.is_empty() {
					body.push(
						Text(messages.directory_needs_domain()).class(appearance.class(Part::Hint)),
					);
				}

				body.push(field(
					messages.directory_base_url(),
					View()
						.class(appearance.class(Part::Field))
						.child(Text(sync.base_url.clone()).class(appearance.class(Part::Secret)))
						.child(
							Text(messages.directory_base_url_hint())
								.class(appearance.class(Part::Hint)),
						),
				));
				body.extend(self.token());
				body.push(match &sync.directory {
					Some(directory) => self.directory(organization.id, directory),
					None => self.start(organization.id),
				});
			}
			(None, error) => {
				let directory = self.directory;
				body.push(unloaded(error, move || drop(directory.refetch())));
			}
		}

		// Always there, so turning it off is announced as it happens.
		body.insert(
			0,
			notice(
				self.turned_off
					.get()
					.then(|| messages.directory_turned_off()),
			),
		);
		body.extend(problem(self.problem.get()));

		Some(section_focusing(
			messages.directory_title(),
			messages.directory_description(),
			body,
			self.title_focus,
		))
	}

	fn is_busy(&self) -> bool {
		self.create.is_pending() || self.remove.is_pending()
	}

	/// "Make a token", before there's a directory.
	fn start(&self, organization: Id<Organization>) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let this = *self;
		let making = self.create.is_pending();

		View().class(appearance.class(Part::RowActions)).child(
			Button(if making {
				messages.working()
			} else {
				messages.directory_set_up()
			})
			.aria_busy(self.is_busy())
			.on_press(move || this.make_token(organization))
			.class(appearance.class(Part::SecondaryButton)),
		)
	}

	/// The token just made, until the person says they copied it.
	fn token(&self) -> Option<Element> {
		let appearance = use_appearance();
		let messages = use_messages();
		let token = self.token.get()?;
		let shown = self.token;
		let this = *self;

		Some(
			View()
				.class(appearance.class(Part::Form))
				.child(
					// Focus comes here as it's shown, so it's read first.
					Status(messages.directory_token_once())
						.tab_index(-1)
						.focus_on(self.token_focus)
						.class(appearance.class(Part::Notice)),
				)
				.child(field(
					messages.directory_token_label(),
					Text(token).class(appearance.class(Part::Secret)),
				))
				.child(
					View().class(appearance.class(Part::RowActions)).child(
						Button(messages.copied_secret())
							.on_press(move || {
								shown.set(None);
								this.title_focus.request();
							})
							.class(appearance.class(Part::PrimaryButton)),
					),
				),
		)
	}

	/// The directory: its token, when it last synced and how many people
	/// it keeps, with its buttons, or the question before a change.
	fn directory(&self, organization: Id<Organization>, directory: &DirectoryInfo) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let busy = self.is_busy();
		let details = [
			messages.directory_token(
				&directory.token_hint,
				&messages.date(directory.token_created_at),
			),
			messages.directory_last_synced(
				directory
					.last_used_at
					.map(|at| messages.date_time(at))
					.as_deref(),
			),
			messages.directory_people(directory.users, directory.active_users),
		];
		let title = messages.directory_token_title();
		let Some(asking) = self.asking.get() else {
			return row(title, [], details, self.actions(busy));
		};
		let this = *self;

		let (warning, label, working): (String, String, bool) = match asking {
			Asking::NewToken => (
				messages.directory_new_token_warning(),
				messages.directory_new_token(),
				self.create.is_pending(),
			),
			Asking::TurnOff => (
				messages.directory_turn_off_warning(),
				messages.directory_turn_off_label(),
				self.remove.is_pending(),
			),
		};

		let asked = self.asking;

		// The question goes under the token, where there's room for it.
		View()
			.class(appearance.class(Part::Form))
			.child(row(title, [], details, []))
			.child(Alert(warning).class(appearance.class(Part::Alert)))
			.child(
				View()
					.class(appearance.class(Part::RowActions))
					.child(
						Button(if working { messages.working() } else { label })
							.aria_busy(busy)
							.on_press(move || match asking {
								Asking::NewToken => this.make_token(organization),
								Asking::TurnOff => this.turn_off(organization),
							})
							.focus_on(self.answer_focus)
							.class(appearance.class(Part::DangerButton)),
					)
					.child(
						Button(messages.cancel())
							.aria_busy(busy)
							.on_press(move || {
								if untrack(|| this.is_busy()) {
									return;
								}

								asked.set(None);
								this.back_focus.request();
							})
							.class(appearance.class(Part::LinkButton)),
					),
			)
	}

	/// A new token and turning it off, which each ask to be sure first.
	fn actions(&self, busy: bool) -> [Element; 2] {
		let appearance = use_appearance();
		let messages = use_messages();
		let this = *self;
		let ask = move |asking| {
			if untrack(|| this.is_busy()) {
				return;
			}

			this.problem.set(None);
			this.turned_off.set(false);
			this.asked.set(Some(asking));
			this.asking.set(Some(asking));
			this.answer_focus.request();
		};
		let asked = self.asked.get();
		// The button that asked takes focus back as the question closes.
		let back = |button: Element, asking: Asking| {
			if asked == Some(asking) {
				button.focus_on(self.back_focus)
			} else {
				button
			}
		};

		[
			back(
				Button(messages.directory_new_token())
					.aria_label(messages.directory_new_token_label())
					.aria_busy(busy)
					.on_press(move || ask(Asking::NewToken))
					.class(appearance.class(Part::LinkButton)),
				Asking::NewToken,
			),
			back(
				Button(messages.directory_turn_off())
					.aria_label(messages.directory_turn_off_label())
					.aria_busy(busy)
					.on_press(move || ask(Asking::TurnOff))
					.class(appearance.class(Part::LinkButton)),
				Asking::TurnOff,
			),
		]
	}

	/// Makes a token, once the person proves it's them if the server asks,
	/// and shows it.
	fn make_token(&self, organization: Id<Organization>) {
		if untrack(|| self.is_busy()) {
			return;
		}

		let this = *self;
		self.token.set(None);
		self.turned_off.set(false);
		self.problem.set(None);
		self.create.mutate_with(
			organization,
			MutateCallbacks::new()
				.on_success(
					move |made: SuccessArgs<DirectoryToken, Id<Organization>, ()>| {
						this.show_token(made.data);
					},
				)
				.on_error(move |args| {
					if this.proof.refused(&args.error, move || {
						this.make_token(organization);
					}) {
						this.create.reset();
					} else {
						this.problem.set(Some(args.error));
					}
				}),
		);
	}

	/// Shows the token just made, until the person says they copied it.
	pub(super) fn show_token(&self, made: DirectoryToken) {
		self.asking.set(None);
		self.token.set(Some(made.token));
		self.token_focus.request();
	}

	/// Turns it off. Its row goes, so focus goes to the section's title.
	fn turn_off(&self, organization: Id<Organization>) {
		if untrack(|| self.is_busy()) {
			return;
		}

		let this = *self;
		self.problem.set(None);
		self.remove.mutate_with(
			organization,
			MutateCallbacks::new()
				.on_success(move |_| {
					this.asking.set(None);
					this.token.set(None);
					this.turned_off.set(true);
					this.title_focus.request();
				})
				.on_error(move |args| this.problem.set(Some(args.error))),
		);
	}
}

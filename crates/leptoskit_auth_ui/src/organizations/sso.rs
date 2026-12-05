//! The organization page's single sign-on, on its General page, for those
//! who may set it up (`sso:manage`, owners unless the app says otherwise):
//! the redirect URI to register at the company's identity provider, the
//! provider's issuer, client ID and secret, whether its own second step
//! counts, turning it on or off, and removing it.

use leptoskit_auth::ActiveOrganization;
use leptoskit_auth::ErrorResponse;
use leptoskit_auth::MANAGE_SSO;
use leptoskit_auth::Organization;
use leptoskit_auth::OrganizationSso;
use leptoskit_auth::SaveSsoConnection;
use leptoskit_auth::SsoConnectionInfo;
use leptoskit_auth::client::SsoChange;
use leptoskit_auth::client::organization_sso;
use leptoskit_auth::client::remove_organization_sso;
use leptoskit_auth::client::save_organization_sso;
use leptoskit_db::Id;
use leptoskit_native::Element;
use leptoskit_native::Keyboard;
use leptoskit_native::components::Button;
use leptoskit_native::components::PasswordInput;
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
use leptoskit_reactive::Get;
use leptoskit_reactive::GetUntracked;
use leptoskit_reactive::RwSignal;
use leptoskit_reactive::Set;
use leptoskit_reactive::Update;
use leptoskit_reactive::WithUntracked;

use super::menus::Choice;
use super::menus::OpenMenu;
use super::menus::choice_menu;
use crate::Element as Part;
use crate::parts::field;
use crate::parts::on_enter;
use crate::parts::problem;
use crate::parts::row;
use crate::parts::section;
use crate::parts::unloaded;
use crate::proof::Proof;
use crate::use_appearance;
use crate::use_messages;

/// What the form holds while it's open.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Draft {
	name: String,
	issuer: String,
	client_id: String,
	/// A new secret; empty keeps the one saved.
	secret: String,
	trust_idp_mfa: bool,
}

impl Draft {
	/// The form for `connection`, or an empty one.
	fn of(connection: Option<&SsoConnectionInfo>) -> Self {
		connection.map_or_else(Self::default, |connection| Self {
			name: connection.name.clone(),
			issuer: connection.issuer.clone(),
			client_id: connection.client_id.clone().unwrap_or_default(),
			secret: String::new(),
			trust_idp_mfa: connection.trust_idp_mfa,
		})
	}

	fn is_complete(&self) -> bool {
		[&self.name, &self.issuer, &self.client_id]
			.iter()
			.all(|text| !text.trim().is_empty())
	}
}

/// What just changed, to say so.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Done {
	Saved,
	TurnedOn,
	TurnedOff,
	Removed,
}

/// The single sign-on section's state.
#[derive(Clone, Copy)]
pub(super) struct SsoState {
	proof: Proof,
	sso: QueryHandle<OrganizationSso, ErrorResponse>,
	save: MutationHandle<SsoChange, OrganizationSso, ErrorResponse>,
	remove: MutationHandle<Id<Organization>, (), ErrorResponse>,
	/// The form, while it's open.
	editing: RwSignal<Option<Draft>>,
	/// Which menu is open: the form's choice of second step.
	open: OpenMenu,
	/// Whether "Remove" asks to be sure.
	removing: RwSignal<bool>,
	/// What just changed, to say so.
	saved: RwSignal<Option<Done>>,
	/// Why saving, turning it on or off, or removing failed.
	problem: RwSignal<Option<ErrorResponse>>,
}

impl SsoState {
	/// It loads while `shown` and the session works in an organization
	/// whose single sign-on the person may set up.
	pub(super) fn new(
		proof: Proof,
		active: QueryHandle<Option<ActiveOrganization>, ErrorResponse>,
		shown: impl Fn() -> bool + Send + Sync + 'static,
	) -> Self {
		let organization = move || active.data().flatten().map(|organization| organization.id);
		let managing = move || {
			shown()
				&& active
					.data()
					.flatten()
					.is_some_and(|organization| organization.can(MANAGE_SSO))
		};

		Self {
			proof,
			sso: use_query_with(
				organization_sso(),
				organization,
				QueryObserverOptions::default().with_enabled(managing),
			),
			save: use_mutation(save_organization_sso()),
			remove: use_mutation(remove_organization_sso()),
			editing: RwSignal::new(None),
			open: RwSignal::new(None),
			removing: RwSignal::new(false),
			saved: RwSignal::new(None),
			problem: RwSignal::new(None),
		}
	}

	/// Forgets what was typed, for another organization.
	pub(super) fn reset(&self) {
		self.editing.set(None);
		self.open.set(None);
		self.removing.set(false);
		self.saved.set(None);
		self.problem.set(None);
		self.save.reset();
	}

	/// The section, for those who may set it up. Nothing where the server
	/// has no single sign-on (an app without third-party sign-in).
	pub(super) fn view(&self, organization: &ActiveOrganization) -> Option<Element> {
		if !organization.can(MANAGE_SSO) {
			return None;
		}

		let messages = use_messages();
		let appearance = use_appearance();
		let mut body = Vec::new();

		match (self.sso.data(), self.sso.error()) {
			(None, Some(error)) if error.error == "not_found" => return None,
			(Some(sso), _) => {
				if sso.domains.is_empty() {
					body.push(
						Text(messages.sso_needs_domain()).class(appearance.class(Part::Hint)),
					);
				}

				body.push(field(
					messages.sso_redirect_uri(),
					View()
						.class(appearance.class(Part::Field))
						.child(Text(sso.redirect_uri.clone()).class(appearance.class(Part::Secret)))
						.child(
							Text(messages.sso_redirect_uri_hint())
								.class(appearance.class(Part::Hint)),
						),
				));

				match (self.editing.get(), &sso.connection) {
					(Some(draft), connection) => {
						body.push(self.form(organization.id, &draft, connection.as_ref()));
					}
					(None, Some(connection)) => {
						body.push(self.connection(organization.id, connection, &sso.domains));
					}
					(None, None) => body.push(self.start()),
				}
			}
			(None, error) => {
				let sso = self.sso;
				body.push(unloaded(error, move || drop(sso.refetch())));
			}
		}

		body.extend(self.saved.get().map(|done| {
			Status(match done {
				Done::Saved => messages.sso_saved(),
				Done::TurnedOn => messages.sso_turned_on(),
				Done::TurnedOff => messages.sso_turned_off(),
				Done::Removed => messages.sso_removed(),
			})
			.class(appearance.class(Part::Notice))
		}));
		body.extend(problem(self.problem.get()));

		Some(section(
			messages.sso_title(),
			messages.sso_description(),
			body,
		))
	}

	fn is_busy(&self) -> bool {
		self.save.is_pending() || self.remove.is_pending()
	}

	/// "Set up single sign-on", before there's a connection.
	fn start(&self) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let this = *self;

		View().class(appearance.class(Part::RowActions)).child(
			Button(messages.sso_set_up())
				.enabled(!self.is_busy())
				.on_press(move || this.edit(None))
				.class(appearance.class(Part::SecondaryButton)),
		)
	}

	/// The connection: its provider, whether it's on, and its buttons.
	fn connection(
		&self,
		organization: Id<Organization>,
		connection: &SsoConnectionInfo,
		domains: &[String],
	) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let this = *self;
		let busy = self.is_busy();
		let badge = if connection.enabled {
			messages.sso_on_badge()
		} else {
			messages.sso_off_badge()
		};
		let details = [
			Some(connection.issuer.clone()),
			connection
				.client_id
				.as_deref()
				.map(|client_id| messages.sso_client_id(client_id)),
			Some(if connection.trust_idp_mfa {
				messages.sso_trusts_provider_mfa()
			} else {
				messages.sso_asks_own_second_step()
			}),
		]
		.into_iter()
		.flatten()
		.chain((!domains.is_empty()).then(|| messages.sso_domains(&domains.join(", "))));
		let editing = connection.clone();
		let toggled = connection.clone();
		let turn = Button(if connection.enabled {
			messages.sso_turn_off()
		} else {
			messages.sso_turn_on()
		})
		.aria_label(messages.sso_turn_label(!connection.enabled))
		.enabled(!busy)
		.on_press(move || this.turn(organization, &toggled))
		.class(appearance.class(Part::LinkButton));
		let edit = Button(messages.sso_edit())
			.aria_label(messages.sso_edit_label())
			.enabled(!busy)
			.on_press(move || this.edit(Some(&editing)))
			.class(appearance.class(Part::LinkButton));
		let remove = if self.removing.get() {
			let removing = self.remove.is_pending();

			View()
				.class(appearance.class(Part::Field))
				.child(Text(messages.sso_remove_warning()).class(appearance.class(Part::Hint)))
				.child(
					View()
						.class(appearance.class(Part::RowActions))
						.child(
							Button(if removing {
								messages.working()
							} else {
								messages.sso_remove_confirm()
							})
							.enabled(!busy)
							.aria_busy(removing)
							.on_press(move || this.remove(organization))
							.class(appearance.class(Part::DangerButton)),
						)
						.child(
							Button(messages.cancel())
								.enabled(!removing)
								.on_press(move || this.removing.set(false))
								.class(appearance.class(Part::LinkButton)),
						),
				)
		} else {
			Button(messages.remove())
				.aria_label(messages.sso_remove_confirm())
				.enabled(!busy)
				.on_press(move || {
					this.problem.set(None);
					this.removing.set(true);
				})
				.class(appearance.class(Part::LinkButton))
		};

		row(
			connection.name.clone(),
			[badge],
			details,
			[turn, edit, remove],
		)
	}

	/// The form that sets it up or changes it.
	fn form(
		&self,
		organization: Id<Organization>,
		draft: &Draft,
		connection: Option<&SsoConnectionInfo>,
	) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let this = *self;
		let editing = self.editing;
		let busy = self.is_busy();
		let saving = self.save.is_pending();
		let enabled = connection.is_none_or(|connection| connection.enabled);
		let save = move || this.save(organization, enabled);
		let input = |label: String,
		             placeholder: &str,
		             keyboard: Keyboard,
		             value: &str,
		             change: fn(&mut Draft, &str)| {
			field(
				label.clone(),
				TextInput()
					.aria_label(label)
					.aria_required(true)
					.keyboard(keyboard)
					.autocomplete("off")
					.placeholder(placeholder)
					.value(value.to_owned())
					.on_change(move |text| {
						editing.update(|draft| {
							if let Some(draft) = draft {
								change(draft, text);
							}
						});
					})
					.on_key(on_enter(save))
					.class(appearance.class(Part::Input)),
			)
		};
		let secret_label = messages.sso_client_secret();
		let has_secret = connection.is_some_and(|connection| connection.has_secret);
		let secret = field(
			secret_label.clone(),
			View()
				.class(appearance.class(Part::Field))
				.child(
					PasswordInput()
						.aria_label(secret_label)
						.autocomplete("off")
						.value(draft.secret.clone())
						.on_change(move |text| {
							editing.update(|draft| {
								if let Some(draft) = draft {
									text.clone_into(&mut draft.secret);
								}
							});
						})
						.on_key(on_enter(save))
						.class(appearance.class(Part::Input)),
				)
				.child(
					Text(messages.sso_client_secret_hint(has_secret))
						.class(appearance.class(Part::Hint)),
				),
		);
		let choices = [false, true]
			.into_iter()
			.map(|trust| Choice {
				label: messages.sso_second_step(trust),
				value: trust,
				current: trust == draft.trust_idp_mfa,
			})
			.collect();
		let [chooser, menu] = choice_menu(
			"lk-sso-second-step",
			messages.sso_second_step_label(),
			messages.sso_second_step(draft.trust_idp_mfa),
			choices,
			self.open,
			!busy,
			move |trust| {
				editing.update(|draft| {
					if let Some(draft) = draft {
						draft.trust_idp_mfa = trust;
					}
				});
			},
		);

		View()
			.class(appearance.class(Part::Form))
			.child(input(
				messages.sso_name(),
				"Okta",
				Keyboard::Text,
				&draft.name,
				|draft, text| text.clone_into(&mut draft.name),
			))
			.child(input(
				messages.sso_issuer(),
				"https://acme.okta.com",
				Keyboard::Url,
				&draft.issuer,
				|draft, text| text.clone_into(&mut draft.issuer),
			))
			.child(input(
				messages.sso_client_id_label(),
				"",
				Keyboard::Text,
				&draft.client_id,
				|draft, text| text.clone_into(&mut draft.client_id),
			))
			.child(secret)
			.child(field(
				messages.sso_second_step_label(),
				View()
					.class(appearance.class(Part::Field))
					.child(chooser)
					.child(menu)
					.child(
						Text(messages.sso_second_step_hint()).class(appearance.class(Part::Hint)),
					),
			))
			.children(problem(self.save.error()))
			.child(
				View()
					.class(appearance.class(Part::RowActions))
					.child(
						Button(if saving {
							messages.working()
						} else {
							messages.save()
						})
						.aria_label(messages.sso_save_label())
						.enabled(!busy && draft.is_complete())
						.aria_busy(saving)
						.on_press(save)
						.class(appearance.class(Part::PrimaryButton)),
					)
					.child(
						Button(messages.cancel())
							.enabled(!saving)
							.on_press(move || {
								this.editing.set(None);
								this.save.reset();
							})
							.class(appearance.class(Part::LinkButton)),
					),
			)
	}

	/// Opens the form, filled in from `connection`.
	fn edit(&self, connection: Option<&SsoConnectionInfo>) {
		self.saved.set(None);
		self.problem.set(None);
		self.removing.set(false);
		self.save.reset();
		self.editing.set(Some(Draft::of(connection)));
	}

	/// Saves the form, leaving it `enabled` or not, once the person proves
	/// it's them if the server asks.
	fn save(&self, organization: Id<Organization>, enabled: bool) {
		let Some(draft) = self.editing.get_untracked() else {
			return;
		};

		if !draft.is_complete() || self.save.is_pending() {
			return;
		}

		let secret = draft.secret.trim();
		self.send(
			organization,
			SaveSsoConnection {
				name: draft.name.trim().to_owned(),
				issuer: draft.issuer.trim().to_owned(),
				client_id: draft.client_id.trim().to_owned(),
				client_secret: (!secret.is_empty()).then(|| secret.to_owned()),
				enabled,
				trust_idp_mfa: draft.trust_idp_mfa,
				..SaveSsoConnection::default()
			},
		);
	}

	/// Turns it on or off, keeping the rest.
	fn turn(&self, organization: Id<Organization>, connection: &SsoConnectionInfo) {
		self.removing.set(false);
		self.send(
			organization,
			// What's left out, such as a SAML connection's certificates, is
			// kept.
			SaveSsoConnection {
				name: connection.name.clone(),
				protocol: connection.protocol,
				issuer: connection.issuer.clone(),
				client_id: connection.client_id.clone().unwrap_or_default(),
				client_secret: None,
				enabled: !connection.enabled,
				trust_idp_mfa: connection.trust_idp_mfa,
				..SaveSsoConnection::default()
			},
		);
	}

	fn send(&self, organization: Id<Organization>, save: SaveSsoConnection) {
		let this = *self;
		let again = save.clone();
		let done = if self.editing.with_untracked(Option::is_some) {
			Done::Saved
		} else if save.enabled {
			Done::TurnedOn
		} else {
			Done::TurnedOff
		};
		self.saved.set(None);
		self.problem.set(None);
		self.save.mutate_with(
			SsoChange { organization, save },
			MutateCallbacks::new()
				.on_success(move |_| {
					this.editing.set(None);
					this.saved.set(Some(done));
				})
				.on_error(move |args| {
					let again = again.clone();

					if this.proof.refused(&args.error, move || {
						this.send(organization, again.clone());
					}) {
						this.save.reset();
					} else if this.editing.with_untracked(Option::is_none) {
						this.problem.set(Some(args.error));
					}
				}),
		);
	}

	/// Removes it.
	fn remove(&self, organization: Id<Organization>) {
		if self.remove.is_pending() {
			return;
		}

		let this = *self;
		self.problem.set(None);
		self.remove.mutate_with(
			organization,
			MutateCallbacks::new()
				.on_success(move |_| {
					this.removing.set(false);
					this.saved.set(Some(Done::Removed));
				})
				.on_error(move |args| this.problem.set(Some(args.error))),
		);
	}
}

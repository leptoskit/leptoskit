//! The organization page's single sign-on, on its General page, for those
//! who may set it up (`sso:manage`, owners unless the app says otherwise).
//! Over OpenID Connect: the redirect URI to register at the company's
//! identity provider, and the provider's issuer, client ID and secret. Over
//! SAML, where the server has it: the app's entity ID and ACS URL to enter
//! there, and the provider's metadata, or its issuer, SSO URL and signing
//! certificate, whose fingerprints and expiry it then lists. Either way,
//! whether the provider's second step counts, a test sign-in and how the
//! last one went, turning it on or off, and removing it.

use leptoskit_auth::ActiveOrganization;
use leptoskit_auth::ErrorResponse;
use leptoskit_auth::MANAGE_SSO;
use leptoskit_auth::Organization;
use leptoskit_auth::OrganizationSso;
use leptoskit_auth::SamlBinding;
use leptoskit_auth::SamlServiceProvider;
use leptoskit_auth::SaveSsoConnection;
use leptoskit_auth::SsoConnectionInfo;
use leptoskit_auth::SsoProtocol;
use leptoskit_auth::client::SsoChange;
use leptoskit_auth::client::organization_sso;
use leptoskit_auth::client::remove_organization_sso;
use leptoskit_auth::client::save_organization_sso;
use leptoskit_auth::client::test_organization_sso;
use leptoskit_db::Id;
use leptoskit_native::Element;
use leptoskit_native::FocusRequest;
use leptoskit_native::Keyboard;
use leptoskit_native::SubmitLabel;
use leptoskit_native::components::Alert;
use leptoskit_native::components::Button;
use leptoskit_native::components::PasswordInput;
use leptoskit_native::components::Status;
use leptoskit_native::components::Text;
use leptoskit_native::components::TextArea;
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
use leptoskit_reactive::Signal;
use leptoskit_reactive::Update;
use leptoskit_reactive::WithUntracked;
use leptoskit_reactive::untrack;

use super::menus::Choice;
use super::menus::OpenMenu;
use super::menus::choice_menu;
use crate::Element as Part;
use crate::parts::field;
use crate::parts::notice;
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
	protocol: SsoProtocol,
	name: String,
	/// OpenID Connect's issuer URL, or a SAML provider's entity ID.
	issuer: String,
	client_id: String,
	/// A new secret; empty keeps the one saved.
	secret: String,
	/// SAML: the provider's metadata, its URL or XML. Filled in, it's sent
	/// alone, and sets the issuer, SSO URL, and certificates.
	metadata: String,
	/// SAML: where the provider takes sign-in requests.
	sso_url: String,
	/// SAML: how it takes them there.
	binding: SamlBinding,
	/// SAML: new certificates, as PEM; empty keeps those saved.
	certificates: String,
	/// Whether certificates are saved, which leaving them empty keeps.
	has_certificates: bool,
	trust_idp_mfa: bool,
}

impl Draft {
	/// The form for `connection`, or an empty one.
	fn of(connection: Option<&SsoConnectionInfo>) -> Self {
		connection.map_or_else(Self::default, |connection| Self {
			protocol: connection.protocol,
			name: connection.name.clone(),
			issuer: connection.issuer.clone(),
			client_id: connection.client_id.clone().unwrap_or_default(),
			sso_url: connection.sso_url.clone().unwrap_or_default(),
			binding: connection.sso_binding,
			has_certificates: !connection.certificates.is_empty(),
			trust_idp_mfa: connection.trust_idp_mfa,
			..Self::default()
		})
	}

	/// The form switched to `protocol`: filled in from `saved` when that's
	/// the one it speaks, and otherwise empty but for the name and the
	/// second step.
	fn speaking(&self, protocol: SsoProtocol, saved: &Self) -> Self {
		let rest = if saved.protocol == protocol {
			saved.clone()
		} else {
			Self {
				protocol,
				..Self::default()
			}
		};

		Self {
			name: self.name.clone(),
			trust_idp_mfa: self.trust_idp_mfa,
			..rest
		}
	}

	fn is_complete(&self) -> bool {
		let filled = |text: &String| !text.trim().is_empty();

		filled(&self.name)
			&& match self.protocol {
				SsoProtocol::Oidc => filled(&self.issuer) && filled(&self.client_id),
				SsoProtocol::Saml => {
					filled(&self.metadata)
						|| (filled(&self.issuer)
							&& filled(&self.sso_url)
							&& (self.has_certificates || filled(&self.certificates)))
				}
			}
	}

	/// What saving it sends, leaving it `enabled` or not.
	fn to_save(&self, enabled: bool) -> SaveSsoConnection {
		let given = |text: &str| {
			let text = text.trim();
			(!text.is_empty()).then(|| text.to_owned())
		};
		let base = SaveSsoConnection {
			name: self.name.trim().to_owned(),
			protocol: self.protocol,
			enabled,
			trust_idp_mfa: self.trust_idp_mfa,
			..SaveSsoConnection::default()
		};

		match self.protocol {
			SsoProtocol::Oidc => SaveSsoConnection {
				issuer: self.issuer.trim().to_owned(),
				client_id: self.client_id.trim().to_owned(),
				client_secret: given(&self.secret),
				..base
			},
			// The metadata sets the rest, so it goes alone.
			SsoProtocol::Saml => match given(&self.metadata) {
				Some(metadata) => SaveSsoConnection {
					metadata: Some(metadata),
					..base
				},
				None => SaveSsoConnection {
					issuer: self.issuer.trim().to_owned(),
					sso_url: given(&self.sso_url),
					sso_binding: Some(self.binding),
					certificates: given(&self.certificates),
					..base
				},
			},
		}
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
	/// Starts a test sign-in, which leaves the page.
	test: MutationHandle<Id<Organization>, (), ErrorResponse>,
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
	/// Focus: the form's name field as it opens; Set up or Edit as it
	/// closes; the button that removes as Remove asks; Remove as that
	/// closes; Turn on or off once it's turned.
	form_focus: FocusRequest,
	edit_opener: FocusRequest,
	remove_focus: FocusRequest,
	remove_opener: FocusRequest,
	turn_focus: FocusRequest,
}

impl SsoState {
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
			sso: use_query_with(
				organization_sso(),
				organization,
				QueryObserverOptions::default().with_enabled(managing),
			),
			save: use_mutation(save_organization_sso()),
			remove: use_mutation(remove_organization_sso()),
			test: use_mutation(test_organization_sso()),
			editing: RwSignal::new(None),
			open: OpenMenu::new(),
			removing: RwSignal::new(false),
			saved: RwSignal::new(None),
			problem: RwSignal::new(None),
			form_focus: FocusRequest::new(),
			edit_opener: FocusRequest::new(),
			remove_focus: FocusRequest::new(),
			remove_opener: FocusRequest::new(),
			turn_focus: FocusRequest::new(),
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

				let editing = self.editing.get();
				let protocol = editing.as_ref().map_or_else(
					|| {
						sso.connection
							.as_ref()
							.map_or(SsoProtocol::Oidc, |connection| connection.protocol)
					},
					|draft| draft.protocol,
				);

				match (protocol, &sso.saml) {
					(SsoProtocol::Saml, Some(saml)) => body.extend(service_provider(saml)),
					_ => body.push(field(
						messages.sso_redirect_uri(),
						View()
							.class(appearance.class(Part::Field))
							.child(
								Text(sso.redirect_uri.clone())
									.class(appearance.class(Part::Secret)),
							)
							.child(
								Text(messages.sso_redirect_uri_hint())
									.class(appearance.class(Part::Hint)),
							),
					)),
				}

				match (editing, &sso.connection) {
					(Some(draft), connection) => {
						body.push(self.form(
							organization.id,
							&draft,
							connection.as_ref(),
							sso.saml.is_some(),
						));
					}
					(None, Some(connection)) => {
						body.push(self.connection(organization.id, connection, &sso.domains));
						body.extend(last_test(connection));
					}
					(None, None) => body.push(self.start()),
				}
			}
			(None, error) => {
				let sso = self.sso;
				body.push(unloaded(error, move || drop(sso.refetch())));
			}
		}

		// Always there, so what changed is announced as it comes.
		body.insert(
			0,
			notice(self.saved.get().map(|done| match done {
				Done::Saved => messages.sso_saved(),
				Done::TurnedOn => messages.sso_turned_on(),
				Done::TurnedOff => messages.sso_turned_off(),
				Done::Removed => messages.sso_removed(),
			})),
		);
		body.extend(problem(self.problem.get()));

		Some(section(
			messages.sso_title(),
			messages.sso_description(),
			body,
		))
	}

	fn is_busy(&self) -> bool {
		self.save.is_pending() || self.remove.is_pending() || self.test.is_pending()
	}

	/// "Set up single sign-on", before there's a connection.
	fn start(&self) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let this = *self;

		View().class(appearance.class(Part::RowActions)).child(
			Button(messages.sso_set_up())
				.aria_busy(self.is_busy())
				.on_press(move || this.edit(None))
				.focus_on(self.edit_opener)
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

		let certificates = connection.certificates.iter().map(|certificate| {
			messages.sso_certificate(
				&certificate.subject,
				&certificate.sha256,
				&messages.sso_certificate_expiry(
					&messages.date(certificate.expires_at),
					certificate.expired,
					certificate.expires_soon,
				),
			)
		});
		let details = [
			Some(connection.issuer.clone()),
			match connection.protocol {
				SsoProtocol::Oidc => connection
					.client_id
					.as_deref()
					.map(|client_id| messages.sso_client_id(client_id)),
				SsoProtocol::Saml => Some(messages.sso_protocol(SsoProtocol::Saml)),
			},
			(connection.protocol == SsoProtocol::Saml
				&& connection.sso_binding == SamlBinding::Post)
				.then(|| messages.sso_requests_posted()),
			Some(if connection.trust_idp_mfa {
				messages.sso_trusts_provider_mfa()
			} else {
				messages.sso_asks_own_second_step()
			}),
		]
		.into_iter()
		.flatten()
		.chain(certificates)
		.chain((!domains.is_empty()).then(|| messages.sso_domains(&domains.join(", "))));
		let editing = connection.clone();
		let toggled = connection.clone();
		let testing = self.test.is_pending();
		let test = Button(if testing {
			messages.working()
		} else {
			messages.sso_test()
		})
		.aria_label(messages.sso_test_label())
		.aria_busy(busy)
		.on_press(move || this.test(organization))
		.class(appearance.class(Part::LinkButton));
		let turn = Button(if connection.enabled {
			messages.sso_turn_off()
		} else {
			messages.sso_turn_on()
		})
		.aria_label(messages.sso_turn_label(!connection.enabled))
		.aria_busy(busy)
		.on_press(move || this.turn(organization, &toggled))
		.focus_on(self.turn_focus)
		.class(appearance.class(Part::LinkButton));
		let edit = Button(messages.sso_edit())
			.aria_label(messages.sso_edit_label())
			.aria_busy(busy)
			.on_press(move || this.edit(Some(&editing)))
			.focus_on(self.edit_opener)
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
							.aria_busy(busy)
							.on_press(move || this.remove(organization))
							.focus_on(self.remove_focus)
							.class(appearance.class(Part::DangerButton)),
						)
						.child(
							Button(messages.cancel())
								.aria_busy(removing)
								.on_press(move || {
									if untrack(|| this.is_busy()) {
										return;
									}

									this.removing.set(false);
									this.remove_opener.request();
								})
								.class(appearance.class(Part::LinkButton)),
						),
				)
		} else {
			Button(messages.remove())
				.aria_label(messages.sso_remove_confirm())
				.aria_busy(busy)
				.on_press(move || {
					if untrack(|| this.is_busy()) {
						return;
					}

					this.problem.set(None);
					this.saved.set(None);
					this.removing.set(true);
					this.remove_focus.request();
				})
				.focus_on(self.remove_opener)
				.class(appearance.class(Part::LinkButton))
		};

		row(
			connection.name.clone(),
			[badge],
			details,
			[test, turn, edit, remove],
		)
	}

	/// The form that sets it up or changes it. `saml` says whether the
	/// server takes SAML connections, which offers the choice of protocol.
	fn form(
		&self,
		organization: Id<Organization>,
		draft: &Draft,
		connection: Option<&SsoConnectionInfo>,
		saml: bool,
	) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let this = *self;
		let busy = self.is_busy();
		let saving = self.save.is_pending();
		let form = Form {
			state: *self,
			organization,
			enabled: connection.is_none_or(|connection| connection.enabled),
		};
		let mut fields = Vec::new();

		if saml {
			fields.push(self.protocol_field(draft, connection));
		}

		fields.push(form.line_focusing(
			messages.sso_name(),
			"Okta",
			Keyboard::Text,
			&draft.name,
			|draft, text| text.clone_into(&mut draft.name),
			self.form_focus,
		));

		match draft.protocol {
			SsoProtocol::Oidc => fields.extend(form.oidc_fields(draft, connection)),
			SsoProtocol::Saml => {
				let [metadata, issuer, sso_url, certificates] = form.saml_fields(draft);
				fields.extend([
					metadata,
					issuer,
					sso_url,
					self.binding_field(draft),
					certificates,
				]);
			}
		}

		fields.push(self.second_step_field(draft));

		View()
			.class(appearance.class(Part::Form))
			.children(fields)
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
						.enabled(draft.is_complete())
						.aria_busy(busy)
						.on_press(move || form.save())
						.class(appearance.class(Part::PrimaryButton)),
					)
					.child(
						Button(messages.cancel())
							.aria_busy(saving)
							.on_press(move || {
								if untrack(|| this.is_busy()) {
									return;
								}

								this.editing.set(None);
								this.save.reset();
								this.edit_opener.request();
							})
							.class(appearance.class(Part::LinkButton)),
					),
			)
	}

	/// The choice of protocol: switching fills the form in from
	/// `connection` when it speaks that one, and empties it otherwise.
	fn protocol_field(&self, draft: &Draft, connection: Option<&SsoConnectionInfo>) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let editing = self.editing;
		let saved = Draft::of(connection);
		let choices = [SsoProtocol::Oidc, SsoProtocol::Saml]
			.into_iter()
			.map(|protocol| Choice {
				label: messages.sso_protocol(protocol),
				value: protocol,
				current: protocol == draft.protocol,
			})
			.collect();
		let [chooser, menu] = choice_menu(
			"lk-sso-protocol",
			messages.sso_protocol_label(),
			messages.sso_protocol(draft.protocol),
			choices,
			self.open,
			true,
			self.is_busy(),
			move |protocol| {
				editing.update(|draft| {
					if let Some(draft) = draft {
						*draft = draft.speaking(protocol, &saved);
					}
				});
			},
		);

		field(
			messages.sso_protocol_label(),
			View()
				.class(appearance.class(Part::Field))
				.child(chooser)
				.child(menu),
		)
	}

	/// Whether the provider's own second step counts.
	fn second_step_field(&self, draft: &Draft) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let editing = self.editing;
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
			true,
			self.is_busy(),
			move |trust| {
				editing.update(|draft| {
					if let Some(draft) = draft {
						draft.trust_idp_mfa = trust;
					}
				});
			},
		);

		field(
			messages.sso_second_step_label(),
			View()
				.class(appearance.class(Part::Field))
				.child(chooser)
				.child(menu)
				.child(Text(messages.sso_second_step_hint()).class(appearance.class(Part::Hint))),
		)
	}

	/// How a SAML provider takes sign-in requests.
	fn binding_field(&self, draft: &Draft) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let editing = self.editing;
		let choices = [SamlBinding::Redirect, SamlBinding::Post]
			.into_iter()
			.map(|binding| Choice {
				label: messages.sso_binding(binding),
				value: binding,
				current: binding == draft.binding,
			})
			.collect();
		let [chooser, menu] = choice_menu(
			"lk-sso-binding",
			messages.sso_binding_label(),
			messages.sso_binding(draft.binding),
			choices,
			self.open,
			true,
			self.is_busy(),
			move |binding| {
				editing.update(|draft| {
					if let Some(draft) = draft {
						draft.binding = binding;
					}
				});
			},
		);

		field(
			messages.sso_binding_label(),
			View()
				.class(appearance.class(Part::Field))
				.child(chooser)
				.child(menu)
				.child(Text(messages.sso_binding_hint()).class(appearance.class(Part::Hint))),
		)
	}

	/// Opens the form, filled in from `connection`, with focus on its
	/// name.
	fn edit(&self, connection: Option<&SsoConnectionInfo>) {
		if untrack(|| self.is_busy()) {
			return;
		}

		self.saved.set(None);
		self.problem.set(None);
		self.removing.set(false);
		self.save.reset();
		self.editing.set(Some(Draft::of(connection)));
		self.form_focus.request();
	}

	/// Saves the form, leaving it `enabled` or not, once the person proves
	/// it's them if the server asks.
	fn save(&self, organization: Id<Organization>, enabled: bool) {
		let Some(draft) = self.editing.get_untracked() else {
			return;
		};

		if !draft.is_complete() || untrack(|| self.is_busy()) {
			return;
		}

		self.send(organization, draft.to_save(enabled));
	}

	/// Turns it on or off, keeping the rest.
	fn turn(&self, organization: Id<Organization>, connection: &SsoConnectionInfo) {
		if untrack(|| self.is_busy()) {
			return;
		}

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
					// The form goes, back to Edit; a turn keeps its button,
					// now saying the other way.
					if done == Done::Saved {
						this.edit_opener.request();
					} else {
						this.turn_focus.request();
					}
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
	/// Goes to the identity provider for a test sign-in, which comes back
	/// to this page.
	fn test(&self, organization: Id<Organization>) {
		if untrack(|| self.is_busy()) {
			return;
		}

		let this = *self;
		self.saved.set(None);
		self.problem.set(None);
		self.test.mutate_with(
			organization,
			MutateCallbacks::new().on_error(move |args| this.problem.set(Some(args.error))),
		);
	}

	/// Removes it. Its row goes, so focus goes to Set up single sign-on.
	fn remove(&self, organization: Id<Organization>) {
		if untrack(|| self.is_busy()) {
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
					this.edit_opener.request();
				})
				.on_error(move |args| this.problem.set(Some(args.error))),
		);
	}
}

/// The open form, for its fields.
#[derive(Clone, Copy)]
struct Form {
	state: SsoState,
	organization: Id<Organization>,
	/// Whether saving leaves it on.
	enabled: bool,
}

impl Form {
	fn save(self) {
		self.state.save(self.organization, self.enabled);
	}

	/// Writes `text` into the draft with `set`.
	fn change(self, set: fn(&mut Draft, &str), text: &str) {
		self.state.editing.update(|draft| {
			if let Some(draft) = draft {
				set(draft, text);
			}
		});
	}

	/// [`Form::line`], required, whose field takes `focus` when it's asked
	/// for: the form's first, as it opens.
	fn line_focusing(
		self,
		label: String,
		placeholder: &str,
		keyboard: Keyboard,
		value: &str,
		set: fn(&mut Draft, &str),
		focus: FocusRequest,
	) -> Element {
		let appearance = use_appearance();

		field(
			label.clone(),
			TextInput()
				.aria_label(label)
				.aria_required(true)
				.keyboard(keyboard)
				.autocomplete("off")
				.placeholder(placeholder)
				.value(value.to_owned())
				.on_change(move |text| self.change(set, text))
				.submit_label(SubmitLabel::Go)
				.on_key(on_enter(move || self.save()))
				.focus_on(focus)
				.class(appearance.class(Part::Input)),
		)
	}

	/// A one-line field, which `set` writes into the draft. Enter saves.
	fn line(
		self,
		label: String,
		placeholder: &str,
		keyboard: Keyboard,
		value: &str,
		required: bool,
		set: fn(&mut Draft, &str),
	) -> Element {
		let appearance = use_appearance();

		field(
			label.clone(),
			TextInput()
				.aria_label(label)
				.aria_required(required)
				.keyboard(keyboard)
				.autocomplete("off")
				.placeholder(placeholder)
				.value(value.to_owned())
				.on_change(move |text| self.change(set, text))
				.submit_label(SubmitLabel::Go)
				.on_key(on_enter(move || self.save()))
				.class(appearance.class(Part::Input)),
		)
	}

	/// A field of several lines, with `hint` under it. Enter adds a line
	/// here, rather than saving.
	fn lines(
		self,
		label: String,
		placeholder: &str,
		value: &str,
		hint: String,
		set: fn(&mut Draft, &str),
	) -> Element {
		let appearance = use_appearance();

		field(
			label.clone(),
			View()
				.class(appearance.class(Part::Field))
				.child(
					TextArea()
						.aria_label(label)
						.autocomplete("off")
						.autocorrect(false)
						.placeholder(placeholder)
						.value(value.to_owned())
						.on_change(move |text| self.change(set, text))
						.class(appearance.class(Part::Input)),
				)
				.child(Text(hint).class(appearance.class(Part::Hint))),
		)
	}

	/// OpenID Connect's: the issuer, the client ID, and its secret.
	fn oidc_fields(self, draft: &Draft, connection: Option<&SsoConnectionInfo>) -> [Element; 3] {
		let appearance = use_appearance();
		let messages = use_messages();
		let secret_label = messages.sso_client_secret();
		let has_secret = connection.is_some_and(|connection| {
			connection.protocol == SsoProtocol::Oidc && connection.has_secret
		});

		[
			self.line(
				messages.sso_issuer(),
				"https://acme.okta.com",
				Keyboard::Url,
				&draft.issuer,
				true,
				|draft, text| text.clone_into(&mut draft.issuer),
			),
			self.line(
				messages.sso_client_id_label(),
				"",
				Keyboard::Text,
				&draft.client_id,
				true,
				|draft, text| text.clone_into(&mut draft.client_id),
			),
			field(
				secret_label.clone(),
				View()
					.class(appearance.class(Part::Field))
					.child(
						PasswordInput()
							.aria_label(secret_label)
							.autocomplete("off")
							.value(draft.secret.clone())
							.on_change(move |text| {
								self.change(|draft, text| text.clone_into(&mut draft.secret), text);
							})
							.submit_label(SubmitLabel::Go)
							.on_key(on_enter(move || self.save()))
							.class(appearance.class(Part::Input)),
					)
					.child(
						Text(messages.sso_client_secret_hint(has_secret))
							.class(appearance.class(Part::Hint)),
					),
			),
		]
	}

	/// SAML's: the provider's metadata, or its issuer, SSO URL, and
	/// signing certificate.
	fn saml_fields(self, draft: &Draft) -> [Element; 4] {
		let messages = use_messages();

		[
			self.lines(
				messages.sso_metadata(),
				"https://acme.okta.com/app/exk1/sso/saml/metadata",
				&draft.metadata,
				messages.sso_metadata_hint(),
				|draft, text| text.clone_into(&mut draft.metadata),
			),
			self.line(
				messages.sso_saml_issuer(),
				"http://www.okta.com/exk1",
				Keyboard::Url,
				&draft.issuer,
				// The metadata may give it instead.
				false,
				|draft, text| text.clone_into(&mut draft.issuer),
			),
			self.line(
				messages.sso_saml_url(),
				"https://acme.okta.com/app/exk1/sso/saml",
				Keyboard::Url,
				&draft.sso_url,
				false,
				|draft, text| text.clone_into(&mut draft.sso_url),
			),
			self.lines(
				messages.sso_certificates(),
				"-----BEGIN CERTIFICATE-----",
				&draft.certificates,
				messages.sso_certificates_hint(draft.has_certificates),
				|draft, text| text.clone_into(&mut draft.certificates),
			),
		]
	}
}

/// What to enter at a SAML identity provider: the app's entity ID, which
/// is also where its metadata is, and its ACS URL.
/// How the last test sign-in went: what the provider said, or why it
/// failed. Before one, while it's off, a hint to test it first.
fn last_test(connection: &SsoConnectionInfo) -> Option<Element> {
	let appearance = use_appearance();
	let messages = use_messages();

	let Some(test) = &connection.last_test else {
		return (!connection.enabled).then(|| {
			Text(messages.sso_test_first(&connection.name)).class(appearance.class(Part::Hint))
		});
	};
	let date = messages.date(test.tested_at);

	if let Some(why) = &test.error {
		return Some(
			Alert(messages.sso_test_failed(&date, why.trim_end_matches('.')))
				.class(appearance.class(Part::Alert)),
		);
	}

	let email = test.email.as_ref().map(|email| email.as_str());
	let unverified = email
		.filter(|_| !test.domain_verified)
		.and_then(|email| email.rsplit_once('@'))
		.map(|(_, domain)| messages.sso_test_unverified(domain));
	let lines = [Some(messages.sso_test_worked(&date, email)), unverified]
		.into_iter()
		.chain([
			test.mfa.then(|| messages.sso_test_mfa()),
			(!test.claims.is_empty()).then(|| messages.sso_test_claims(&test.claims.join(", "))),
		])
		.flatten();

	Some(Status(lines.collect::<Vec<_>>().join(" ")).class(appearance.class(Part::Notice)))
}

fn service_provider(saml: &SamlServiceProvider) -> [Element; 2] {
	let appearance = use_appearance();
	let messages = use_messages();

	[
		field(
			messages.sso_entity_id(),
			View()
				.class(appearance.class(Part::Field))
				.child(Text(saml.entity_id.clone()).class(appearance.class(Part::Secret))),
		),
		field(
			messages.sso_acs_url(),
			View()
				.class(appearance.class(Part::Field))
				.child(Text(saml.acs_url.clone()).class(appearance.class(Part::Secret)))
				.child(Text(messages.sso_saml_hint()).class(appearance.class(Part::Hint))),
		),
	]
}

#[cfg(test)]
mod tests {
	use leptoskit_auth::SamlBinding;
	use leptoskit_auth::SsoProtocol;

	use super::Draft;

	#[test]
	fn saml_metadata_goes_alone_and_sets_the_rest() {
		let draft = Draft {
			protocol: SsoProtocol::Saml,
			name: " Okta ".into(),
			metadata: " https://acme.okta.com/metadata ".into(),
			issuer: "http://www.okta.com/old".into(),
			sso_url: "https://acme.okta.com/old".into(),
			binding: SamlBinding::Post,
			has_certificates: true,
			trust_idp_mfa: true,
			..Draft::default()
		};
		let save = draft.to_save(true);

		assert_eq!(save.protocol, SsoProtocol::Saml);
		assert_eq!(save.name, "Okta");
		assert_eq!(
			save.metadata.as_deref(),
			Some("https://acme.okta.com/metadata")
		);
		assert_eq!(save.issuer, "", "the metadata's issuer wins");
		assert_eq!(save.sso_url, None);
		assert_eq!(save.sso_binding, None, "the metadata says how");
		assert_eq!(save.certificates, None);
		assert!(save.enabled && save.trust_idp_mfa);
	}

	#[test]
	fn without_metadata_saml_sends_its_fields_and_keeps_the_certificates() {
		let draft = Draft {
			protocol: SsoProtocol::Saml,
			name: "Okta".into(),
			issuer: " http://www.okta.com/exk1 ".into(),
			sso_url: "https://acme.okta.com/sso".into(),
			binding: SamlBinding::Post,
			has_certificates: true,
			..Draft::default()
		};

		assert!(draft.is_complete());

		let save = draft.to_save(false);
		assert_eq!(save.metadata, None);
		assert_eq!(save.issuer, "http://www.okta.com/exk1");
		assert_eq!(save.sso_url.as_deref(), Some("https://acme.okta.com/sso"));
		assert_eq!(save.sso_binding, Some(SamlBinding::Post));
		assert_eq!(save.certificates, None, "the saved ones are kept");
		assert!(!save.enabled);
		assert!(
			!Draft {
				has_certificates: false,
				..draft
			}
			.is_complete(),
			"a new connection needs a certificate"
		);
	}

	#[test]
	fn openid_connect_sends_its_client_and_no_saml() {
		let draft = Draft {
			name: "Okta".into(),
			issuer: "https://acme.okta.com".into(),
			client_id: "0oa1".into(),
			secret: " ".into(),
			metadata: "left from SAML".into(),
			..Draft::default()
		};
		let save = draft.to_save(true);

		assert_eq!(save.protocol, SsoProtocol::Oidc);
		assert_eq!(save.client_id, "0oa1");
		assert_eq!(
			save.client_secret, None,
			"an empty secret keeps the saved one"
		);
		assert_eq!(save.metadata, None);
	}
}

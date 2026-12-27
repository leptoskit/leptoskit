//! "Developers", with the `idp` feature and the server's developer portal
//! on: the apps the person registered to sign people in with their account
//! here, a new secret shown once, and the form that registers another.

use leptoskit_auth::ErrorResponse;
use leptoskit_idp::ClientAuth;
use leptoskit_idp::ClientInfo;
use leptoskit_idp::NewApp;
use leptoskit_idp::RegisteredApp;
use leptoskit_idp::client::delete_app;
use leptoskit_idp::client::my_apps;
use leptoskit_idp::client::register_app;
use leptoskit_idp::client::rotate_app_secret;
use leptoskit_idp::default_grant_types;
use leptoskit_native::Element;
use leptoskit_native::FocusRequest;
use leptoskit_native::SubmitLabel;
use leptoskit_native::components::Alert;
use leptoskit_native::components::Button;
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
use leptoskit_reactive::untrack;

use crate::Element as Part;
use crate::parts::field;
use crate::parts::notice;
use crate::parts::on_enter;
use crate::parts::problem;
use crate::parts::row;
use crate::parts::section;
use crate::parts::section_focusing;
use crate::parts::unloaded;
use crate::use_appearance;
use crate::use_messages;

/// A change to one of the person's apps that can't be taken back, waiting
/// for them to confirm it, by client ID.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Asking {
	/// A new secret: the old one stops working at once.
	NewSecret(String),
	/// Deleting it: everyone signed in with it is signed out.
	Delete(String),
}

/// What's wrong with the form, found before anything is sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Problem {
	NameMissing,
	RedirectMissing,
}

/// The developers page's state.
#[derive(Clone, Copy)]
pub(crate) struct DevelopersState {
	name: RwSignal<String>,
	redirect_uri: RwSignal<String>,
	scopes: RwSignal<String>,
	problem: RwSignal<Option<Problem>>,
	asking: RwSignal<Option<Asking>>,
	/// An app with the secret just made for it, shown once.
	made: RwSignal<Option<RegisteredApp>>,
	failed: RwSignal<Option<ErrorResponse>>,
	/// Whether the page has been shown, so an app without the portal never
	/// asks for it.
	opened: RwSignal<bool>,
	list: QueryHandle<Vec<ClientInfo>, ErrorResponse>,
	register: MutationHandle<NewApp, RegisteredApp, ErrorResponse>,
	rotate: MutationHandle<String, RegisteredApp, ErrorResponse>,
	delete: MutationHandle<String, bool, ErrorResponse>,
	/// The question's button as it opens; the button that opened it, as
	/// it closes (`asked`); the new secret as it shows; the apps' title
	/// once an app goes.
	ask_focus: FocusRequest,
	asked: RwSignal<Option<Asking>>,
	back_focus: FocusRequest,
	secret_focus: FocusRequest,
	title_focus: FocusRequest,
	/// The app just deleted, by name, said in the notice.
	deleted: RwSignal<Option<String>>,
}

impl DevelopersState {
	pub(crate) fn new(enabled: impl Fn() -> bool + Send + Sync + 'static) -> Self {
		let opened = RwSignal::new(false);

		Self {
			name: RwSignal::new(String::new()),
			redirect_uri: RwSignal::new(String::new()),
			scopes: RwSignal::new(String::new()),
			problem: RwSignal::new(None),
			asking: RwSignal::new(None),
			made: RwSignal::new(None),
			failed: RwSignal::new(None),
			opened,
			list: use_query_with(
				my_apps(),
				|| (),
				QueryObserverOptions::default().with_enabled(move || opened.get() && enabled()),
			),
			register: use_mutation(register_app()),
			rotate: use_mutation(rotate_app_secret()),
			delete: use_mutation(delete_app()),
			ask_focus: FocusRequest::new(),
			asked: RwSignal::new(None),
			back_focus: FocusRequest::new(),
			secret_focus: FocusRequest::new(),
			title_focus: FocusRequest::new(),
			deleted: RwSignal::new(None),
		}
	}

	/// The page's sections: the person's apps, then the form.
	pub(crate) fn view(&self) -> Vec<Element> {
		if !self.opened.get_untracked() {
			self.opened.set(true);
		}

		vec![self.apps(), self.form()]
	}

	/// The person's apps, with a secret just made above them.
	fn apps(&self) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let mut body = Vec::new();
		body.extend(self.made.get().and_then(|made| self.secret(&made)));

		if let Some(apps) = self.list.data() {
			// Always there and before the apps, so it keeps its place
			// however many there are, and an app deleted is announced.
			body.push(notice(
				self.deleted
					.get()
					.map(|name| messages.developer_app_deleted(&name)),
			));

			if apps.is_empty() {
				body.push(
					Status(messages.no_developer_apps()).class(appearance.class(Part::Empty)),
				);
			}

			let busy = self.rotate.is_pending() || self.delete.is_pending();
			body.extend(apps.iter().map(|app| self.row(app, busy)));
			body.extend(problem(self.failed.get()));
		} else {
			let list = self.list;
			body.push(unloaded(self.list.error(), move || drop(list.refetch())));
		}

		section_focusing(
			messages.developer_apps_title(),
			messages.developer_apps_description(),
			body,
			self.title_focus,
		)
	}

	/// An app's client ID and its new secret, until the person says they
	/// copied it.
	fn secret(&self, made: &RegisteredApp) -> Option<Element> {
		let appearance = use_appearance();
		let messages = use_messages();
		let secret = made.secret.clone()?;
		let shown = self.made;

		Some(
			View()
				.class(appearance.class(Part::Form))
				// It takes focus as it shows, so its words are read first.
				.child(
					Status(messages.app_secret_once(&made.app.name))
						.class(appearance.class(Part::Notice))
						.tab_index(-1)
						.focus_on(self.secret_focus),
				)
				.child(field(
					messages.client_id_label(),
					Text(made.app.client_id.clone()).class(appearance.class(Part::Secret)),
				))
				.child(field(
					messages.client_secret_label(),
					Text(secret).class(appearance.class(Part::Secret)),
				))
				.child(
					View().class(appearance.class(Part::RowActions)).child(
						Button(messages.copied_secret())
							.on_press({
								let title = self.title_focus;
								move || {
									shown.set(None);
									title.request();
								}
							})
							.class(appearance.class(Part::PrimaryButton)),
					),
				),
		)
	}

	/// One app: its name, client ID, where it sends people back to, and
	/// what it may ask for, with its buttons, or the question before a
	/// change that can't be taken back.
	fn row(&self, app: &ClientInfo, busy: bool) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let details = [messages.client_id_detail(&app.client_id)]
			.into_iter()
			.chain(
				app.redirect_uris
					.iter()
					.map(|uri| messages.app_redirects_to(uri)),
			)
			.chain(
				(!app.scopes.is_empty()).then(|| messages.app_may_ask_for(&app.scopes.join(" "))),
			);
		let this = *self;
		let id = app.client_id.clone();
		let (warning, label, go): (String, String, Box<dyn Fn() + Send + Sync>) =
			match self.asking.get() {
				Some(Asking::NewSecret(asked)) if asked == app.client_id => (
					messages.confirm_new_secret(&app.name),
					messages.new_secret(),
					Box::new(move || this.make_secret(id.clone())),
				),
				Some(Asking::Delete(asked)) if asked == app.client_id => (
					messages.confirm_delete_app(&app.name),
					messages.delete_app(),
					Box::new(move || this.remove(id.clone())),
				),
				_ => return row(app.name.clone(), [], details, self.actions(app, busy)),
			};

		// The question goes under the app, where there's room for it; its
		// button takes focus, and Cancel gives it back to the button that
		// asked. Both stay pressable while it runs, so focus stays put.
		View()
			.class(appearance.class(Part::Form))
			.child(row(app.name.clone(), [], details, []))
			.child(Alert(warning).class(appearance.class(Part::Alert)))
			.child(
				View()
					.class(appearance.class(Part::RowActions))
					.child(
						Button(label)
							.aria_busy(busy)
							.focus_on(self.ask_focus)
							.on_press(go)
							.class(appearance.class(Part::DangerButton)),
					)
					.child(
						Button(messages.cancel())
							.aria_busy(busy)
							.on_press(move || this.stop_asking())
							.class(appearance.class(Part::LinkButton)),
					),
			)
	}

	/// An app's buttons: a new secret, for an app that has one, and delete.
	fn actions(&self, app: &ClientInfo, busy: bool) -> Vec<Element> {
		let appearance = use_appearance();
		let messages = use_messages();
		let id = app.client_id.clone();
		let secret_id = id.clone();
		let has_secret = matches!(
			app.auth_method,
			ClientAuth::SecretBasic | ClientAuth::SecretPost
		);
		let this = *self;
		let asked = self.asked.get();
		// The button that asked takes focus back as the question closes.
		let back = |button: Element, question: &Asking| {
			if asked.as_ref() == Some(question) {
				button.focus_on(self.back_focus)
			} else {
				button
			}
		};
		let rotate = has_secret.then(|| {
			let question = Asking::NewSecret(secret_id.clone());
			back(
				Button(messages.new_secret())
					.aria_label(messages.new_secret_label(&app.name))
					.aria_busy(busy)
					.on_press({
						let question = question.clone();
						move || this.ask(question.clone())
					})
					.class(appearance.class(Part::LinkButton)),
				&question,
			)
		});
		let question = Asking::Delete(id.clone());
		let delete = back(
			Button(messages.delete_app())
				.aria_label(messages.delete_app_label(&app.name))
				.aria_busy(busy)
				.on_press({
					let question = question.clone();
					move || this.ask(question.clone())
				})
				.class(appearance.class(Part::LinkButton)),
			&question,
		);

		rotate.into_iter().chain([delete]).collect()
	}

	/// The form that registers an app.
	fn form(&self) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let this = *self;
		let registering = self.register.is_pending();
		let input = |label: String, placeholder: &str, value: RwSignal<String>, required: bool| {
			field(
				label.clone(),
				TextInput()
					.aria_label(label)
					.aria_required(required)
					.placeholder(placeholder.to_owned())
					.value(value.get_untracked())
					.on_change(move |text| value.set(text.to_owned()))
					.submit_label(SubmitLabel::Go)
					.on_key(on_enter(move || this.submit(ClientAuth::SecretBasic)))
					.class(appearance.class(Part::Input)),
			)
		};
		let typed = self.problem.get().map(|problem| {
			Alert(match problem {
				Problem::NameMissing => messages.app_name_missing(),
				Problem::RedirectMissing => messages.redirect_uri_missing(),
			})
			.class(appearance.class(Part::Alert))
		});

		section(
			messages.register_app_title(),
			messages.register_app_description(),
			[View()
				.class(appearance.class(Part::Form))
				.child(input(messages.app_name_label(), "Notes", self.name, true))
				.child(input(
					messages.redirect_uri_label(),
					"https://notes.example/auth/callback",
					self.redirect_uri,
					true,
				))
				.child(input(
					messages.app_scopes_label(),
					"openid profile email",
					self.scopes,
					false,
				))
				.child(Text(messages.register_app_hint()).class(appearance.class(Part::Hint)))
				.children(typed)
				.children(problem(self.register.error()))
				.child(
					View()
						.class(appearance.class(Part::RowActions))
						.child(
							Button(if registering {
								messages.working()
							} else {
								messages.register_with_secret()
							})
							.aria_busy(registering)
							.on_press(move || this.submit(ClientAuth::SecretBasic))
							.class(appearance.class(Part::PrimaryButton)),
						)
						.child(
							Button(messages.register_without_secret())
								.aria_busy(registering)
								.on_press(move || this.submit(ClientAuth::None))
								.class(appearance.class(Part::SecondaryButton)),
						),
				)],
		)
	}

	/// Registers the app the form describes, checking it has a name and an
	/// address to come back to first.
	fn submit(&self, auth_method: ClientAuth) {
		if self.register.is_pending() {
			return;
		}

		let name = self.name.get_untracked().trim().to_owned();
		let redirect_uri = self.redirect_uri.get_untracked().trim().to_owned();

		if name.is_empty() {
			self.problem.set(Some(Problem::NameMissing));

			return;
		}

		if redirect_uri.is_empty() {
			self.problem.set(Some(Problem::RedirectMissing));

			return;
		}

		let this = *self;
		self.problem.set(None);
		self.made.set(None);
		self.register.mutate_with(
			NewApp {
				name,
				redirect_uris: vec![redirect_uri],
				post_logout_redirect_uris: Vec::new(),
				scopes: self
					.scopes
					.get_untracked()
					.split_whitespace()
					.map(str::to_owned)
					.collect(),
				auth_method,
				grant_types: default_grant_types(),
				jwks: None,
			},
			MutateCallbacks::new().on_success(
				move |registered: SuccessArgs<RegisteredApp, NewApp, ()>| {
					this.name.set(String::new());
					this.redirect_uri.set(String::new());
					this.scopes.set(String::new());
					this.made.set(Some(registered.data));
					this.secret_focus.request();
				},
			),
		);
	}

	/// Shows `made`'s secret, as registering it would.
	#[cfg(test)]
	pub(super) fn show_secret(&self, made: RegisteredApp) {
		self.made.set(Some(made));
	}

	/// Asks before a change that can't be taken back, focus going to the
	/// question's button.
	fn ask(&self, question: Asking) {
		if untrack(|| self.rotate.is_pending() || self.delete.is_pending()) {
			return;
		}

		self.deleted.set(None);
		self.asked.set(Some(question.clone()));
		self.asking.set(Some(question));
		self.ask_focus.request();
	}

	/// Closes the question, focus going back to the button that asked.
	fn stop_asking(&self) {
		if untrack(|| self.rotate.is_pending() || self.delete.is_pending()) {
			return;
		}

		self.asking.set(None);
		self.back_focus.request();
	}

	fn make_secret(&self, client_id: String) {
		if untrack(|| self.rotate.is_pending() || self.delete.is_pending()) {
			return;
		}

		let this = *self;
		self.failed.set(None);
		self.made.set(None);
		self.rotate.mutate_with(
			client_id,
			MutateCallbacks::new()
				.on_success(move |made: SuccessArgs<RegisteredApp, String, ()>| {
					this.asking.set(None);
					this.made.set(Some(made.data));
					this.secret_focus.request();
				})
				.on_error(move |args| this.failed.set(Some(args.error))),
		);
	}

	/// Deletes an app. Its row goes, so focus moves to the section's
	/// title, and the notice says it's done.
	fn remove(&self, client_id: String) {
		if untrack(|| self.rotate.is_pending() || self.delete.is_pending()) {
			return;
		}

		let this = *self;
		self.failed.set(None);
		let name = self
			.list
			.data()
			.and_then(|apps| apps.into_iter().find(|app| app.client_id == client_id))
			.map(|app| app.name);
		self.delete.mutate_with(
			client_id,
			MutateCallbacks::new()
				.on_success(move |_| {
					this.asking.set(None);
					this.deleted.set(name.clone());
					this.title_focus.request();
				})
				.on_error(move |args| this.failed.set(Some(args.error))),
		);
	}
}

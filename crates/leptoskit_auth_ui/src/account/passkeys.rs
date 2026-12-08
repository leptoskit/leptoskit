//! "Passkeys": the account's passkeys, named, with when each was added and
//! last used, and adding, renaming, or removing one.

use leptoskit_auth::ErrorResponse;
use leptoskit_auth::Passkey;
use leptoskit_auth::PasskeyInfo;
use leptoskit_auth::RenamePasskey;
use leptoskit_auth::client::PasskeyAdded;
use leptoskit_auth::client::add_passkey;
use leptoskit_auth::client::passkeys;
use leptoskit_auth::client::remove_passkey;
use leptoskit_auth::client::rename_passkey;
use leptoskit_db::Id;
use leptoskit_native::SubmitLabel;
use leptoskit_native::Element;
use leptoskit_native::components::Button;
use leptoskit_native::components::Status;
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

/// The passkeys section's state.
#[derive(Clone, Copy)]
pub(crate) struct PasskeysState {
	proof: Proof,
	list: QueryHandle<Vec<PasskeyInfo>, ErrorResponse>,
	add: MutationHandle<Option<String>, PasskeyAdded, ErrorResponse>,
	rename: MutationHandle<RenamePasskey, (), ErrorResponse>,
	remove: MutationHandle<Id<Passkey>, (), ErrorResponse>,
	/// The passkey being renamed.
	renaming: RwSignal<Option<Id<Passkey>>>,
	name: RwSignal<String>,
	/// Backup codes a first second factor brought, to show once.
	codes: RwSignal<Option<Vec<String>>>,
	problem: RwSignal<Option<ErrorResponse>>,
}

impl PasskeysState {
	pub(crate) fn new(
		proof: Proof,
		codes: RwSignal<Option<Vec<String>>>,
		enabled: impl Fn() -> bool + Send + Sync + 'static,
	) -> Self {
		Self {
			proof,
			list: use_query_with(
				passkeys(),
				|| (),
				QueryObserverOptions::default().with_enabled(enabled),
			),
			add: use_mutation(add_passkey()),
			rename: use_mutation(rename_passkey()),
			remove: use_mutation(remove_passkey()),
			renaming: RwSignal::new(None),
			name: RwSignal::new(String::new()),
			codes,
			problem: RwSignal::new(None),
		}
	}

	pub(crate) fn view(&self) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let this = *self;
		let busy = self.add.is_pending() || self.rename.is_pending() || self.remove.is_pending();
		let mut body = Vec::new();

		if let Some(list) = self.list.data() {
			if list.is_empty() {
				body.push(Status(messages.no_passkeys()).class(appearance.class(Part::Empty)));
			}
			let renaming = self.renaming.get();
			body.extend(list.iter().map(|passkey| {
				if renaming == Some(passkey.id) {
					self.renaming(passkey)
				} else {
					self.row(passkey, busy)
				}
			}));
		} else {
			let list = self.list;
			body.push(unloaded(self.list.error(), move || drop(list.refetch())));
		}

		let adding = self.add.is_pending();
		body.extend(problem(self.problem.get()));
		body.push(
			Button(if adding {
				messages.waiting_for_passkey()
			} else {
				messages.add_passkey()
			})
			.enabled(!busy)
			.aria_busy(adding)
			.on_press(move || this.add())
			.class(appearance.class(Part::SecondaryButton)),
		);

		section(
			messages.passkeys_title(),
			messages.passkeys_description(),
			body,
		)
	}

	/// One passkey: its name, when it was added and last used, whether it's
	/// synced, whether the password manager saved it on its own, and
	/// renaming or removing it.
	fn row(&self, passkey: &PasskeyInfo, busy: bool) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let this = *self;
		let id = passkey.id;
		let name = passkey.name.clone();
		let used = passkey.last_used_at.map(|at| messages.date(at));
		let details = [
			messages.passkey_times(&messages.date(passkey.created_at), used.as_deref()),
			messages.passkey_synced(passkey.backed_up),
		]
		.into_iter()
		.chain(
			passkey
				.automatic
				.then(|| messages.passkey_saved_automatically()),
		);

		row(
			passkey.name.clone(),
			[],
			details,
			[
				Button(messages.rename())
					.aria_label(messages.rename_passkey_label(&passkey.name))
					.enabled(!busy)
					.on_press(move || this.start_renaming(id, &name))
					.class(appearance.class(Part::LinkButton)),
				Button(messages.remove())
					.aria_label(messages.remove_passkey_label(&passkey.name))
					.enabled(!busy)
					.on_press(move || this.remove(id))
					.class(appearance.class(Part::LinkButton)),
			],
		)
	}

	/// A passkey's name, as it's being changed.
	fn renaming(&self, passkey: &PasskeyInfo) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let this = *self;
		let name = self.name;
		let label = messages.passkey_name_label();
		let saving = self.rename.is_pending();
		let id = passkey.id;

		View()
			.class(appearance.class(Part::Form))
			.child(field(
				label.clone(),
				TextInput()
					.aria_label(label)
					.aria_required(true)
					.autocomplete("off")
					.value(name.get_untracked())
					.on_change(move |text| name.set(text.to_owned()))
					.submit_label(SubmitLabel::Go)
					.on_key(on_enter(move || this.save_name(id)))
					.class(appearance.class(Part::Input)),
			))
			.child(
				View()
					.class(appearance.class(Part::RowActions))
					.child(
						Button(if saving {
							messages.working()
						} else {
							messages.save()
						})
						.enabled(!saving && name.with(|name| !name.trim().is_empty()))
						.aria_busy(saving)
						.on_press(move || this.save_name(id))
						.class(appearance.class(Part::PrimaryButton)),
					)
					.child(
						Button(messages.cancel())
							.on_press(move || this.renaming.set(None))
							.class(appearance.class(Part::LinkButton)),
					),
			)
	}

	/// Adds a passkey, named after the device unless the person renames it.
	fn add(&self) {
		if self.add.is_pending() {
			return;
		}
		let this = *self;
		self.problem.set(None);
		self.add.mutate_with(
			None,
			MutateCallbacks::new()
				.on_success(move |args: SuccessArgs<PasskeyAdded, Option<String>, ()>| {
					if let Some(codes) = &args.data.recovery_codes {
						this.codes.set(Some(codes.codes.clone()));
					}
				})
				.on_error(move |args| this.failed(args.error, move || this.add())),
		);
	}

	fn start_renaming(&self, id: Id<Passkey>, name: &str) {
		self.problem.set(None);
		self.name.set(name.to_owned());
		self.renaming.set(Some(id));
	}

	fn save_name(&self, id: Id<Passkey>) {
		let name = self.name.get_untracked().trim().to_owned();
		if name.is_empty() || self.rename.is_pending() {
			return;
		}
		let this = *self;
		self.problem.set(None);
		self.rename.mutate_with(
			RenamePasskey { id, name },
			MutateCallbacks::new()
				.on_success(move |_| this.renaming.set(None))
				.on_error(move |args| this.failed(args.error, move || this.save_name(id))),
		);
	}

	fn remove(&self, id: Id<Passkey>) {
		let this = *self;
		self.problem.set(None);
		self.remove.mutate_with(
			id,
			MutateCallbacks::new()
				.on_error(move |args| this.failed(args.error, move || this.remove(id))),
		);
	}

	/// Asks for proof when the server wants it; says nothing when the person
	/// closed the passkey prompt; otherwise says what went wrong.
	fn failed(&self, error: ErrorResponse, retry: impl Fn() + Send + Sync + 'static) {
		if error.error != "cancelled" && !self.proof.refused(&error, retry) {
			self.problem.set(Some(error));
		}
	}
}

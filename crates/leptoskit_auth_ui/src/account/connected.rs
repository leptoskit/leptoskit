//! "Connected accounts": the providers the person signs in with, such as
//! Google or GitHub, connecting another, and disconnecting one.

use leptoskit_auth::ErrorResponse;
use leptoskit_auth::Identity;
use leptoskit_auth::IdentityInfo;
use leptoskit_auth::ProviderInfo;
use leptoskit_auth::ProviderOutcome;
use leptoskit_auth::StartProvider;
use leptoskit_auth::client::identities;
use leptoskit_auth::client::link_provider;
use leptoskit_auth::client::provider_outcome;
use leptoskit_auth::client::providers;
use leptoskit_auth::client::unlink_identity;
use leptoskit_db::Id;
use leptoskit_native::Element;
use leptoskit_native::components::Alert;
use leptoskit_native::components::Button;
use leptoskit_native::components::Status;
use leptoskit_native::components::View;
use leptoskit_query::MutateCallbacks;
use leptoskit_query::MutationHandle;
use leptoskit_query::QueryHandle;
use leptoskit_query::QueryObserverOptions;
use leptoskit_query::use_mutation;
use leptoskit_query::use_query_with;
use leptoskit_reactive::Get;
use leptoskit_reactive::RwSignal;
use leptoskit_reactive::Set;

use super::emails::EmailsState;
use crate::Element as Part;
use crate::parts::notice;
use crate::parts::problem;
use crate::parts::row;
use crate::parts::section;
use crate::parts::unloaded;
use crate::proof::Proof;
use crate::use_appearance;
use crate::use_messages;

/// The connected accounts section's state.
#[derive(Clone, Copy)]
pub(crate) struct ConnectedState {
	proof: Proof,
	emails: EmailsState,
	list: QueryHandle<Vec<IdentityInfo>, ErrorResponse>,
	providers: QueryHandle<Vec<ProviderInfo>, ErrorResponse>,
	link: MutationHandle<StartProvider, (), ErrorResponse>,
	unlink: MutationHandle<Id<Identity>, (), ErrorResponse>,
	/// How the last connection ended, when the person just came back from
	/// the provider.
	pub(super) outcome: RwSignal<Option<ProviderOutcome>>,
	problem: RwSignal<Option<ErrorResponse>>,
}

impl ConnectedState {
	pub(crate) fn new(
		proof: Proof,
		emails: &EmailsState,
		enabled: impl Fn() -> bool + Clone + Send + Sync + 'static,
	) -> Self {
		Self {
			proof,
			emails: *emails,
			list: use_query_with(
				identities(),
				|| (),
				QueryObserverOptions::default().with_enabled(enabled.clone()),
			),
			providers: use_query_with(
				providers(),
				|| (),
				QueryObserverOptions::default().with_enabled(enabled),
			),
			link: use_mutation(link_provider()),
			unlink: use_mutation(unlink_identity()),
			// In the browser, the page came back from the provider with the
			// outcome in its query.
			outcome: RwSignal::new(provider_outcome()),
			problem: RwSignal::new(None),
		}
	}

	/// The section, when the server offers any provider or the person has
	/// one connected.
	pub(crate) fn view(&self) -> Option<Element> {
		let appearance = use_appearance();
		let messages = use_messages();
		let this = *self;
		let busy = self.link.is_pending() || self.unlink.is_pending();
		let mut body = Vec::new();

		let Some(connected) = self.list.data() else {
			let list = self.list;
			body.push(unloaded(self.list.error(), move || drop(list.refetch())));
			return Some(section(
				messages.connected_title(),
				messages.connected_description(),
				body,
			));
		};
		let offered = self.providers.data().unwrap_or_default();

		if connected.is_empty() && offered.is_empty() {
			return None;
		}

		if connected.is_empty() {
			body.push(Status(messages.no_connected()).class(appearance.class(Part::Empty)));
		}

		body.extend(connected.iter().map(|identity| self.row(identity, busy)));
		body.extend(self.outcome());
		body.extend(problem(self.problem.get()));

		let connectable: Vec<Element> = offered
			.iter()
			.filter(|provider| {
				!connected
					.iter()
					.any(|identity| identity.provider == provider.id)
			})
			.map(|provider| {
				let id = provider.id.clone();
				Button(messages.connect_provider(&provider.name))
					.enabled(!busy)
					.aria_busy(self.link.is_pending())
					.on_press(move || this.connect(id.clone()))
					.class(appearance.class(Part::SecondaryButton))
			})
			.collect();

		if !connectable.is_empty() {
			body.push(
				View()
					.class(appearance.class(Part::RowActions))
					.children(connectable),
			);
		}

		Some(section(
			messages.connected_title(),
			messages.connected_description(),
			body,
		))
	}

	/// One connected account: the provider, who the person is there, and
	/// when it was connected; disconnecting it; and adding the address it
	/// gave when the provider doesn't vouch for it.
	fn row(&self, identity: &IdentityInfo, busy: bool) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let this = *self;
		let id = identity.id;
		let who = identity.name.as_deref().or(identity.email.as_deref());
		let detail = messages.identity_detail(who, &messages.date(identity.created_at));
		let mut actions = Vec::new();

		if let Some(email) = identity.email.clone().filter(|_| !identity.email_confirmed) {
			let emails = self.emails;
			actions.push(
				Button(messages.add_provider_email(&email))
					.enabled(!busy)
					.on_press(move || emails.add_address(&email))
					.class(appearance.class(Part::LinkButton)),
			);
		}

		actions.push(
			Button(messages.disconnect())
				.aria_label(messages.disconnect_label(&identity.provider_name))
				.enabled(!busy)
				.on_press(move || this.disconnect(id))
				.class(appearance.class(Part::LinkButton)),
		);

		row(identity.provider_name.clone(), [], [detail], actions)
	}

	/// How connecting ended, when it just did.
	fn outcome(&self) -> Option<Element> {
		let appearance = use_appearance();
		let messages = use_messages();

		// A confirmation goes in the always-there notice, so it's announced;
		// a merge shows its offer, and the rest end a sign-in, not a
		// connection.
		match self.outcome.get() {
			Some(ProviderOutcome::Linked) => Some(notice(Some(messages.provider_linked()))),
			Some(ProviderOutcome::AlreadyLinked) => {
				Some(notice(Some(messages.provider_already_linked())))
			}
			Some(ProviderOutcome::Failed(code)) => {
				Some(Alert(messages.provider_failed(&code)).class(appearance.class(Part::Alert)))
			}
			_ => Some(notice(None)),
		}
	}

	/// Goes to the provider to connect it. A browser leaves the page and
	/// comes back to it; a native app resolves once the system browser
	/// closes.
	fn connect(&self, provider: String) {
		if self.link.is_pending() {
			return;
		}
		let this = *self;
		self.outcome.set(None);
		self.problem.set(None);
		self.link.mutate_with(
			StartProvider {
				provider: provider.clone(),
				redirect_to: None,
				prompt: None,
			},
			MutateCallbacks::new()
				.on_success(move |_| this.outcome.set(provider_outcome()))
				.on_error(move |args| {
					let provider = provider.clone();
					this.failed(args.error, move || this.connect(provider.clone()));
				}),
		);
	}

	fn disconnect(&self, id: Id<Identity>) {
		let this = *self;
		self.outcome.set(None);
		self.problem.set(None);
		self.unlink.mutate_with(
			id,
			MutateCallbacks::new()
				.on_error(move |args| this.failed(args.error, move || this.disconnect(id))),
		);
	}

	fn failed(&self, error: ErrorResponse, retry: impl Fn() + Send + Sync + 'static) {
		if error.error != "cancelled" && !self.proof.refused(&error, retry) {
			self.problem.set(Some(error));
		}
	}
}

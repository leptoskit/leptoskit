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
use leptoskit_native::FocusRequest;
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
use leptoskit_reactive::Effect;
use leptoskit_reactive::Set;
use leptoskit_reactive::untrack;

use super::emails::EmailsState;
use crate::Element as Part;
use crate::parts::notice;
use crate::parts::problem;
use crate::parts::row;
use crate::parts::section_focusing;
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
	/// The provider just disconnected, by name, said in the notice.
	disconnected: RwSignal<Option<String>>,
	/// The section's title, which takes focus once a row goes.
	title_focus: FocusRequest,
}

impl ConnectedState {
	pub(crate) fn new(
		proof: Proof,
		emails: &EmailsState,
		enabled: impl Fn() -> bool + Clone + Send + Sync + 'static,
	) -> Self {
		let list = use_query_with(
			identities(),
			|| (),
			QueryObserverOptions::default().with_enabled(enabled.clone()),
		);
		// In the browser, the page came back from the provider with the
		// outcome in its query. It's said a moment after the section is
		// drawn, with its notice there and empty, so the words arrive in a
		// status that was already there and are announced. Without a timer,
		// it's said at once.
		let outcome = RwSignal::new(None);
		if let Some(arrived) = provider_outcome() {
			Effect::new(move |said: Option<bool>| {
				if said == Some(true) {
					return true;
				}
				let drawn = list.data().is_some();
				if drawn {
					let arrived = arrived.clone();
					leptoskit_reactive::spawn_local(async move {
						let _ = leptoskit_query::try_sleep(std::time::Duration::from_millis(250)).await;
						let _ = outcome.try_set(Some(arrived));
					});
				}
				drawn
			});
		}

		Self {
			proof,
			emails: *emails,
			list,
			providers: use_query_with(
				providers(),
				|| (),
				QueryObserverOptions::default().with_enabled(enabled),
			),
			link: use_mutation(link_provider()),
			unlink: use_mutation(unlink_identity()),
			outcome,
			problem: RwSignal::new(None),
			disconnected: RwSignal::new(None),
			title_focus: FocusRequest::new(),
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
			return Some(section_focusing(
				messages.connected_title(),
				messages.connected_description(),
				body,
				self.title_focus,
			));
		};
		let offered = self.providers.data().unwrap_or_default();

		if connected.is_empty() && offered.is_empty() {
			return None;
		}

		// First, so it keeps its place however many accounts there are.
		body.extend(self.outcome());
		if connected.is_empty() {
			body.push(Status(messages.no_connected()).class(appearance.class(Part::Empty)));
		}

		body.extend(connected.iter().map(|identity| self.row(identity, busy)));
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
				// Pressable while busy, so focus stays on it; the press is
				// ignored then.
				Button(messages.connect_provider(&provider.name))
					.aria_busy(busy)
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

		Some(section_focusing(
			messages.connected_title(),
			messages.connected_description(),
			body,
			self.title_focus,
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
					.aria_busy(busy)
					.on_press(move || emails.add_address(&email))
					.class(appearance.class(Part::LinkButton)),
			);
		}

		let name = identity.provider_name.clone();
		actions.push(
			Button(messages.disconnect())
				.aria_label(messages.disconnect_label(&identity.provider_name))
				.aria_busy(busy)
				.on_press(move || this.disconnect(id, name.clone()))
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
			_ => Some(notice(
				self.disconnected
					.get()
					.map(|name| messages.provider_disconnected(&name)),
			)),
		}
	}

	/// Goes to the provider to connect it. A browser leaves the page and
	/// comes back to it; a native app resolves once the system browser
	/// closes.
	fn connect(&self, provider: String) {
		if untrack(|| self.link.is_pending() || self.unlink.is_pending()) {
			return;
		}
		let this = *self;
		self.outcome.set(None);
		self.disconnected.set(None);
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

	/// Disconnects a provider. Its row goes, so focus moves to the
	/// section's title, and the notice says it's done.
	fn disconnect(&self, id: Id<Identity>, name: String) {
		if untrack(|| self.link.is_pending() || self.unlink.is_pending()) {
			return;
		}
		let this = *self;
		self.outcome.set(None);
		self.disconnected.set(None);
		self.problem.set(None);
		let gone = name.clone();
		self.unlink.mutate_with(
			id,
			MutateCallbacks::new()
				.on_success(move |_| {
					this.disconnected.set(Some(gone.clone()));
					this.title_focus.request();
				})
				.on_error(move |args| {
					let name = name.clone();
					this.failed(args.error, move || this.disconnect(id, name.clone()));
				}),
		);
	}

	fn failed(&self, error: ErrorResponse, retry: impl Fn() + Send + Sync + 'static) {
		if error.error != "cancelled" && !self.proof.refused(&error, retry) {
			self.problem.set(Some(error));
		}
	}
}

//! "Connected apps", with the `idp` feature: every app the person let use
//! their account, what it may do, and when it last did, so they can
//! disconnect any they no longer use.

use leptoskit_auth::ErrorResponse;
use leptoskit_idp::ConnectedApp;
use leptoskit_idp::client::connected_apps;
use leptoskit_idp::client::disconnect_app;
use leptoskit_native::Element;
use leptoskit_native::FocusRequest;
use leptoskit_native::components::Button;
use leptoskit_native::components::Status;
use leptoskit_query::MutateCallbacks;
use leptoskit_query::MutationHandle;
use leptoskit_query::QueryHandle;
use leptoskit_query::QueryObserverOptions;
use leptoskit_query::use_mutation;
use leptoskit_query::use_query_with;
use leptoskit_reactive::Get;
use leptoskit_reactive::RwSignal;
use leptoskit_reactive::Set;
use leptoskit_reactive::untrack;

use crate::Element as Part;
use crate::parts::notice;
use crate::parts::problem;
use crate::parts::row;
use crate::parts::section_focusing;
use crate::parts::unloaded;
use crate::use_appearance;
use crate::use_messages;

/// The connected apps section's state.
#[derive(Clone, Copy)]
pub(crate) struct AppsState {
	list: QueryHandle<Vec<ConnectedApp>, ErrorResponse>,
	disconnect: MutationHandle<String, bool, ErrorResponse>,
	problem: RwSignal<Option<ErrorResponse>>,
	/// The app just disconnected, by name, said in the notice.
	disconnected: RwSignal<Option<String>>,
	/// The section's title, which takes focus once a row goes.
	title_focus: FocusRequest,
}

impl AppsState {
	pub(crate) fn new(enabled: impl Fn() -> bool + Send + Sync + 'static) -> Self {
		Self {
			list: use_query_with(
				connected_apps(),
				|| (),
				QueryObserverOptions::default().with_enabled(enabled),
			),
			disconnect: use_mutation(disconnect_app()),
			problem: RwSignal::new(None),
			disconnected: RwSignal::new(None),
			title_focus: FocusRequest::new(),
		}
	}

	pub(crate) fn view(&self) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let mut body = Vec::new();

		if let Some(apps) = self.list.data() {
			// Always there and first, so it keeps its place however many
			// apps there are, and an app disconnected is announced.
			body.push(notice(
				self.disconnected
					.get()
					.map(|name| messages.app_disconnected(&name)),
			));

			if apps.is_empty() {
				body.push(
					Status(messages.no_connected_apps()).class(appearance.class(Part::Empty)),
				);
			}

			let busy = self.disconnect.is_pending();
			body.extend(apps.iter().map(|app| self.row(app, busy)));
			body.extend(problem(self.problem.get()));
		} else {
			let list = self.list;
			body.push(unloaded(self.list.error(), move || drop(list.refetch())));
		}

		section_focusing(
			messages.connected_apps_title(),
			messages.connected_apps_description(),
			body,
			self.title_focus,
		)
	}

	/// One app: its name, the host it's served from when it names itself
	/// by a URL, what it may do, when it was last used, and its button.
	fn row(&self, app: &ConnectedApp, busy: bool) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let permissions: Vec<String> = app
			.scopes
			.iter()
			.map(|scope| {
				if scope.description.is_empty() {
					scope.name.clone()
				} else {
					scope.description.clone()
				}
			})
			.collect();

		let used = match app.last_used_at {
			Some(used) => messages.connected_app_used(&messages.date(used)),
			None => messages.connected_app_since(&messages.date(app.connected_at)),
		};

		let details = app
			.app
			.site
			.as_deref()
			.map(|site| messages.app_from(site))
			.into_iter()
			.chain(
				(!permissions.is_empty()).then(|| messages.connected_app_permissions(&permissions)),
			)
			.chain([used]);

		let this = *self;
		let client_id = app.app.client_id.clone();
		let name = app.app.name.clone();
		// Pressable while busy, so focus stays on it; the press is ignored
		// then.
		let disconnect = Button(messages.disconnect())
			.aria_label(messages.disconnect_label(&app.app.name))
			.aria_busy(busy)
			.on_press(move || this.disconnect(client_id.clone(), name.clone()))
			.class(appearance.class(Part::LinkButton));

		row(app.app.name.clone(), [], details, [disconnect])
	}

	/// Disconnects an app. Its row goes, so focus moves to the section's
	/// title, and the notice says it's done.
	fn disconnect(&self, client_id: String, name: String) {
		if untrack(|| self.disconnect.is_pending()) {
			return;
		}

		let this = *self;
		self.problem.set(None);
		self.disconnected.set(None);
		self.disconnect.mutate_with(
			client_id,
			MutateCallbacks::new()
				.on_success(move |_| {
					this.disconnected.set(Some(name.clone()));
					this.title_focus.request();
				})
				.on_error(move |args| this.problem.set(Some(args.error))),
		);
	}
}

//! "Connected apps", with the `idp` feature: every app the person let use
//! their account, what it may do, and when it last did, so they can
//! disconnect any they no longer use.

use leptoskit_auth::ErrorResponse;
use leptoskit_idp::ConnectedApp;
use leptoskit_idp::client::connected_apps;
use leptoskit_idp::client::disconnect_app;
use leptoskit_native::Element;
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

use crate::Element as Part;
use crate::parts::problem;
use crate::parts::row;
use crate::parts::section;
use crate::parts::unloaded;
use crate::use_appearance;
use crate::use_messages;

/// The connected apps section's state.
#[derive(Clone, Copy)]
pub(crate) struct AppsState {
	list: QueryHandle<Vec<ConnectedApp>, ErrorResponse>,
	disconnect: MutationHandle<String, bool, ErrorResponse>,
	problem: RwSignal<Option<ErrorResponse>>,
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
		}
	}

	pub(crate) fn view(&self) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let mut body = Vec::new();

		if let Some(apps) = self.list.data() {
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

		section(
			messages.connected_apps_title(),
			messages.connected_apps_description(),
			body,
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
		let disconnect = Button(messages.disconnect())
			.aria_label(messages.disconnect_label(&app.app.name))
			.enabled(!busy)
			.on_press(move || this.disconnect(client_id.clone()))
			.class(appearance.class(Part::LinkButton));

		row(app.app.name.clone(), [], details, [disconnect])
	}

	fn disconnect(&self, client_id: String) {
		let problem = self.problem;
		problem.set(None);
		self.disconnect.mutate_with(
			client_id,
			MutateCallbacks::new().on_error(move |args| problem.set(Some(args.error))),
		);
	}
}

//! `<ConnectedAiApps />` unified management screen showing both OAuth 2.1
//! connected AI apps (`leptoskit_idp`) and active Personal Access Tokens
//! (`pat_...`) with access-level badges and one-click Disconnect / Revoke.

use leptoskit_auth::ErrorResponse;
use leptoskit_idp::ConnectedApp;
use leptoskit_idp::client::disconnect_app;
use leptoskit_idp::client::use_connected_apps;
use leptoskit_mcp::AccessLevels;
use leptoskit_mcp::LevelDescriptor;
use leptoskit_mcp::LevelSet;
use leptoskit_mcp::tables::PersonalAccessTokenSummary;
use leptoskit_native::Element;
use leptoskit_native::IntoView;
use leptoskit_native::components::Alert;
use leptoskit_native::components::Button;
use leptoskit_native::components::Status;
use leptoskit_native::components::Text;
use leptoskit_native::components::View;
use leptoskit_query::MutateCallbacks;
use leptoskit_query::MutationHandle;
use leptoskit_query::QueryHandle;
use leptoskit_query::use_mutation;
use leptoskit_reactive::Get;
use leptoskit_reactive::RwSignal;
use leptoskit_reactive::Set;
use leptoskit_reactive::provide_context;
use leptoskit_reactive::use_context;

use crate::client::revoke_personal_access_token;
use crate::client::use_personal_access_tokens;

#[derive(Clone, Copy)]
struct ConnectedAppsState {
	apps: QueryHandle<Vec<ConnectedApp>, ErrorResponse>,
	pats: QueryHandle<Vec<PersonalAccessTokenSummary>, ErrorResponse>,
	disconnect: MutationHandle<String, bool, ErrorResponse>,
	revoke_pat: MutationHandle<String, bool, ErrorResponse>,
	problem: RwSignal<Option<ErrorResponse>>,
}

impl ConnectedAppsState {
	fn get_or_init() -> Self {
		use_context::<Self>().unwrap_or_else(|| {
			let state = Self {
				apps: use_connected_apps(),
				pats: use_personal_access_tokens(),
				disconnect: use_mutation(disconnect_app()),
				revoke_pat: use_mutation(revoke_personal_access_token()),
				problem: RwSignal::new(None),
			};
			provide_context(state);
			state
		})
	}
}

/// Unified view listing every OAuth-connected AI assistant and every active
/// Personal Access Token with human-readable access-level badges and instant
/// Disconnect / Revoke buttons.
#[derive(Clone, Default)]
pub struct ConnectedAiApps {
	title: Option<String>,
	levels: Vec<LevelDescriptor>,
	show_pats: bool,
}

impl ConnectedAiApps {
	/// Creates a unified connected AI apps + Personal Access Tokens panel.
	#[must_use]
	pub fn new() -> Self {
		Self {
			title: None,
			levels: Vec::new(),
			show_pats: true,
		}
	}

	/// Overrides the section heading (defaults to `"Connected AI Apps"`).
	#[must_use]
	pub fn title(mut self, title: impl Into<String>) -> Self {
		self.title = Some(title.into());
		self
	}

	/// Supplies an `mcp::levels!` enum so raw scopes render as friendly
	/// access-level badges (e.g. `"Suggest changes"` instead of
	/// `"budget:propose"`).
	#[must_use]
	pub fn levels<L: AccessLevels>(mut self) -> Self {
		self.levels = LevelSet::from_enum::<L>().levels().to_vec();
		self
	}

	/// Supplies pre-built [`LevelDescriptor`] items for access-level badge
	/// mapping.
	#[must_use]
	pub fn level_descriptors(mut self, levels: Vec<LevelDescriptor>) -> Self {
		self.levels = levels;
		self
	}

	/// Hides the Personal Access Tokens section when PATs are disabled.
	#[must_use]
	pub const fn show_pats(mut self, show: bool) -> Self {
		self.show_pats = show;
		self
	}

	fn render(&self) -> Element {
		let state = ConnectedAppsState::get_or_init();
		let apps = state.apps;
		let pats = state.pats;
		let disconnect = state.disconnect;
		let revoke_pat = state.revoke_pat;
		let problem = state.problem;

		let heading = self
			.title
			.clone()
			.unwrap_or_else(|| "Connected AI Apps".to_owned());

		let oauth_rows = render_oauth_section(
			apps.data().as_deref(),
			&self.levels,
			disconnect.is_pending(),
			move |client_id| {
				problem.set(None);
				disconnect.mutate_with(
					client_id,
					MutateCallbacks::new().on_error(move |args| problem.set(Some(args.error))),
				);
			},
		);

		let pat_section = self.show_pats.then(|| {
			render_pat_section(
				pats.data().as_deref(),
				&self.levels,
				revoke_pat.is_pending(),
				move |token_id| {
					problem.set(None);
					revoke_pat.mutate_with(
						token_id,
						MutateCallbacks::new().on_error(move |args| problem.set(Some(args.error))),
					);
				},
			)
		});

		let error_banner = problem
			.get()
			.map(|err| Alert(err.message).class("rounded-lg bg-rose-50 p-3 text-sm text-rose-700"));

		View()
			.class("flex-col gap-5 rounded-xl border border-slate-200 bg-white p-6 dark:border-slate-800 dark:bg-slate-900")
			.child(
				View()
					.class("flex-col gap-1")
					.child(Text(heading).class("text-lg font-semibold"))
					.child(
						Text("Review every AI assistant and Personal Access Token that can reach your account.")
							.class("text-sm text-slate-600 dark:text-slate-400"),
					),
			)
			.children(error_banner)
			.child(oauth_rows)
			.children(pat_section)
	}
}

impl From<ConnectedAiApps> for Element {
	fn from(component: ConnectedAiApps) -> Self {
		component.render()
	}
}

impl IntoView for ConnectedAiApps {
	fn into_view(self) -> Element {
		self.render()
	}
}

fn render_oauth_section(
	apps: Option<&[ConnectedApp]>,
	levels: &[LevelDescriptor],
	busy: bool,
	on_disconnect: impl Fn(String) + Clone + Send + Sync + 'static,
) -> Element {
	let body: Vec<Element> = match apps {
		None => vec![Status("Loading connected AI apps…").class("text-sm text-slate-500")],
		Some([]) => vec![Status("No OAuth AI apps connected yet.").class("text-sm text-slate-500")],
		Some(list) => list
			.iter()
			.map(|app| {
				let scope_names: Vec<String> =
					app.scopes.iter().map(|scope| scope.name.clone()).collect();
				let badge = resolve_access_badge(&scope_names, levels);
				let client_id = app.app.client_id.clone();
				let disconnect = on_disconnect.clone();
				let site_note = app
					.app
					.site
					.as_deref()
					.map(|site| format!("From {site}"));

				View()
					.class("flex-row items-center justify-between gap-3 rounded-lg border border-slate-200 p-4 dark:border-slate-800")
					.child(
						View()
							.class("flex-1 flex-col gap-1")
							.child(
								View()
									.class("flex-row items-center gap-2")
									.child(Text(app.app.name.clone()).class("text-sm font-semibold"))
									.child(Text(badge).class("rounded bg-indigo-50 px-2 py-0.5 text-xs font-medium text-indigo-700 dark:bg-indigo-950 dark:text-indigo-300")),
							)
							.children(site_note.map(|note| {
								Text(note).class("text-xs text-slate-500")
							})),
					)
					.child(
						Button("Disconnect")
							.aria_label(format!("Disconnect {}", app.app.name))
							.enabled(!busy)
							.class("rounded-md border border-rose-300 px-3 py-1.5 text-xs font-medium text-rose-700")
							.on_press(move || disconnect(client_id.clone())),
					)
			})
			.collect(),
	};

	View()
		.class("flex-col gap-2")
		.child(Text("OAuth Connected Assistants").class("text-sm font-medium"))
		.children(body)
}

fn render_pat_section(
	tokens: Option<&[PersonalAccessTokenSummary]>,
	levels: &[LevelDescriptor],
	busy: bool,
	on_revoke: impl Fn(String) + Clone + Send + Sync + 'static,
) -> Element {
	let body: Vec<Element> = match tokens {
		None => vec![Status("Loading Personal Access Tokens…").class("text-sm text-slate-500")],
		Some(list) => {
			let active: Vec<&PersonalAccessTokenSummary> =
				list.iter().filter(|token| !token.revoked).collect();
			if active.is_empty() {
				vec![Status("No active Personal Access Tokens.").class("text-sm text-slate-500")]
			} else {
				active
					.into_iter()
					.map(|token| {
						let badge = resolve_access_badge(&token.scopes, levels);
						let token_id = token.id.to_string();
						let revoke = on_revoke.clone();
						let expiry = token.expires_at.as_deref().map_or_else(
							|| "No expiry".to_owned(),
							|exp| format!("Expires {exp}"),
						);

						View()
							.class("flex-row items-center justify-between gap-3 rounded-lg border border-slate-200 p-4 dark:border-slate-800")
							.child(
								View()
									.class("flex-1 flex-col gap-1")
									.child(
										View()
											.class("flex-row items-center gap-2")
											.child(Text(token.name.clone()).class("text-sm font-semibold"))
											.child(Text(badge).class("rounded bg-amber-50 px-2 py-0.5 text-xs font-medium text-amber-800 dark:bg-amber-950 dark:text-amber-300")),
									)
									.child(
										Text(format!("{}… · {expiry}", token.token_prefix))
											.class("font-mono text-xs text-slate-500"),
									),
							)
							.child(
								Button("Revoke")
									.aria_label(format!("Revoke {}", token.name))
									.enabled(!busy)
									.class("rounded-md border border-rose-300 px-3 py-1.5 text-xs font-medium text-rose-700")
									.on_press(move || revoke(token_id.clone())),
							)
					})
					.collect()
			}
		}
	};

	View()
		.class("flex-col gap-2")
		.child(Text("Personal Access Tokens").class("text-sm font-medium"))
		.children(body)
}

/// Maps raw OAuth/PAT scopes to the highest matching [`LevelDescriptor`] title,
/// falling back to a comma-separated scope list.
pub(crate) fn resolve_access_badge(scopes: &[String], levels: &[LevelDescriptor]) -> String {
	if let Some(highest) = levels
		.iter()
		.filter(|level| scopes.iter().any(|scope| scope == &level.scope))
		.max_by_key(|level| level.order)
	{
		return highest.title.clone();
	}
	if scopes.is_empty() {
		"Basic access".to_owned()
	} else {
		scopes.join(", ")
	}
}

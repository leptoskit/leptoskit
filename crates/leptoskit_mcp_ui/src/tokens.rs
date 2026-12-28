//! [`PersonalAccessTokens`] creation sheet and active token manager for
//! headless AI clients, scripts, CI, and xAI Responses API integrations.

use std::sync::Arc;

use leptoskit_auth::ErrorResponse;
use leptoskit_mcp::AccessLevels;
use leptoskit_mcp::LevelDescriptor;
use leptoskit_mcp::LevelSet;
use leptoskit_mcp::tables::CreatePersonalAccessTokenRequest;
use leptoskit_mcp::tables::CreatedPersonalAccessToken;
use leptoskit_mcp::tables::PersonalAccessTokenSummary;
use leptoskit_native::Element;
use leptoskit_native::IntoView;
use leptoskit_native::components::Alert;
use leptoskit_native::components::Button;
use leptoskit_native::components::Radio;
use leptoskit_native::components::RadioGroup;
use leptoskit_native::components::Status;
use leptoskit_native::components::Text;
use leptoskit_native::components::TextInput;
use leptoskit_native::components::View;
use leptoskit_query::MutateCallbacks;
use leptoskit_query::MutationHandle;
use leptoskit_query::QueryHandle;
use leptoskit_query::SuccessArgs;
use leptoskit_query::use_mutation;
use leptoskit_reactive::Get;
use leptoskit_reactive::GetUntracked;
use leptoskit_reactive::RwSignal;
use leptoskit_reactive::Set;
use leptoskit_reactive::provide_context;
use leptoskit_reactive::use_context;

use crate::client::create_personal_access_token;
use crate::client::revoke_personal_access_token;
use crate::client::use_personal_access_tokens;
use crate::connected::resolve_access_badge;

type CopyCallback = Arc<dyn Fn(String) + Send + Sync>;

#[derive(Clone, Copy)]
struct TokensState {
	tokens: QueryHandle<Vec<PersonalAccessTokenSummary>, ErrorResponse>,
	create:
		MutationHandle<CreatePersonalAccessTokenRequest, CreatedPersonalAccessToken, ErrorResponse>,
	revoke: MutationHandle<String, bool, ErrorResponse>,
	label_input: RwSignal<String>,
	selected_scope: RwSignal<Option<String>>,
	expiry_days: RwSignal<Option<u32>>,
	revealed_token: RwSignal<Option<CreatedPersonalAccessToken>>,
	copied: RwSignal<bool>,
	problem: RwSignal<Option<String>>,
}

impl TokensState {
	fn get_or_init(levels: &[LevelDescriptor]) -> Self {
		let state = use_context::<Self>().unwrap_or_else(|| {
			let created = Self {
				tokens: use_personal_access_tokens(),
				create: use_mutation(create_personal_access_token()),
				revoke: use_mutation(revoke_personal_access_token()),
				label_input: RwSignal::new(String::new()),
				selected_scope: RwSignal::new(default_selected_scope(levels)),
				expiry_days: RwSignal::new(Some(90_u32)),
				revealed_token: RwSignal::new(None),
				copied: RwSignal::new(false),
				problem: RwSignal::new(None),
			};
			provide_context(created);
			created
		});

		if state.selected_scope.get_untracked().is_none()
			&& let Some(default) = default_selected_scope(levels)
		{
			state.selected_scope.set(Some(default));
		}
		state
	}
}

/// Preset token expiry choices shown in [`PersonalAccessTokens`].
const EXPIRY_OPTIONS: &[(&str, Option<u32>)] = &[
	("30 days", Some(30)),
	("90 days", Some(90)),
	("1 year", Some(365)),
	("Never", None),
];

/// Drop-in Personal Access Token manager: create scoped `pat_...` tokens
/// (preselecting `default_cap`), copy the one-time plaintext reveal, and revoke
/// active tokens immediately.
#[derive(Clone, Default)]
pub struct PersonalAccessTokens {
	title: Option<String>,
	levels: Vec<LevelDescriptor>,
	default_scopes: Vec<String>,
	on_copy: Option<CopyCallback>,
}

impl PersonalAccessTokens {
	/// Creates a new `PersonalAccessTokens` panel.
	#[must_use]
	pub fn new() -> Self {
		Self::default()
	}

	/// Overrides the section heading (defaults to `"Personal Access Tokens"`).
	#[must_use]
	pub fn title(mut self, title: impl Into<String>) -> Self {
		self.title = Some(title.into());
		self
	}

	/// Supplies an `mcp::levels!` enum for the access-level radio picker and
	/// preselects its `#[default_cap = ...]` tier.
	#[must_use]
	pub fn levels<L: AccessLevels>(mut self) -> Self {
		self.levels = LevelSet::from_enum::<L>().levels().to_vec();
		self
	}

	/// Supplies pre-built [`LevelDescriptor`] items (e.g. from
	/// `/.well-known/mcp-connect.json`).
	#[must_use]
	pub fn level_descriptors(mut self, levels: Vec<LevelDescriptor>) -> Self {
		self.levels = levels;
		self
	}

	/// Fallback scopes used when no [`LevelDescriptor`] list is provided.
	#[must_use]
	pub fn default_scopes(mut self, scopes: impl IntoIterator<Item = impl Into<String>>) -> Self {
		self.default_scopes = scopes.into_iter().map(Into::into).collect();
		self
	}

	/// Invoked when the user presses Copy on the one-time plaintext `pat_...`
	/// secret banner.
	#[must_use]
	pub fn on_copy(mut self, handler: impl Fn(String) + Send + Sync + 'static) -> Self {
		self.on_copy = Some(Arc::new(handler));
		self
	}

	fn render(&self) -> Element {
		let state = TokensState::get_or_init(&self.levels);
		let tokens = state.tokens;
		let create = state.create;
		let revoke = state.revoke;
		let label_input = state.label_input;
		let selected_scope = state.selected_scope;
		let expiry_days = state.expiry_days;
		let revealed_token = state.revealed_token;

		let copied = state.copied;
		let problem = state.problem;

		let heading = self
			.title
			.clone()
			.unwrap_or_else(|| "Personal Access Tokens".to_owned());

		let levels_for_submit = self.levels.clone();
		let fallback_scopes = self.default_scopes.clone();
		let on_submit = move || {
			let name = label_input.get_untracked().trim().to_owned();

			if name.is_empty() {
				problem.set(Some("Enter a label for the token first.".to_owned()));

				return;
			}

			let scopes = selected_scopes(&levels_for_submit, selected_scope, &fallback_scopes);
			problem.set(None);
			copied.set(false);
			create.mutate_with(
				CreatePersonalAccessTokenRequest {
					name,
					scopes,
					expires_in_days: expiry_days.get_untracked(),
				},
				MutateCallbacks::new()
					.on_success(
						move |args: SuccessArgs<
							CreatedPersonalAccessToken,
							CreatePersonalAccessTokenRequest,
							(),
						>| {
							label_input.set(String::new());
							revealed_token.set(Some(args.data));
						},
					)
					.on_error(
						move |args: leptoskit_query::ErrorArgs<
							ErrorResponse,
							CreatePersonalAccessTokenRequest,
							(),
						>| {
							problem.set(Some(args.error.message));
						},
					),
			);
		};

		let reveal_banner = revealed_token.get().map(|created| {
			render_reveal_banner(&created, copied, revealed_token, self.on_copy.clone())
		});

		let level_picker = render_level_picker(&self.levels, selected_scope);
		let expiry_picker = render_expiry_picker(expiry_days);

		let list_view = render_token_list(
			tokens.data().as_deref(),
			&self.levels,
			revoke.is_pending(),
			move |token_id| {
				problem.set(None);
				revoke.mutate_with(
					token_id,
					MutateCallbacks::new().on_error(
						move |args: leptoskit_query::ErrorArgs<ErrorResponse, String, ()>| {
							problem.set(Some(args.error.message));
						},
					),
				);
			},
		);

		let error_banner = problem
			.get()
			.map(|msg| Alert(msg).class("rounded-lg bg-rose-50 p-3 text-sm text-rose-700"));

		View()
			.class("flex-col gap-5 rounded-xl border border-slate-200 bg-white p-6 dark:border-slate-800 dark:bg-slate-900")
			.child(
				View()
					.class("flex-col gap-1")
					.child(Text(heading).class("text-lg font-semibold"))
					.child(
						Text("Create scoped `pat_...` bearer tokens for scripts, CI, or xAI / headless MCP clients.")
							.class("text-sm text-slate-600 dark:text-slate-400"),
					),
			)
			.children(reveal_banner)
			.children(error_banner)
			.child(
				View()
					.class("flex-col gap-4 rounded-lg border border-slate-200 p-4 dark:border-slate-800")
					.child(
						View()
							.class("flex-col gap-1")
							.child(Text("Token label").class("text-sm font-medium"))
							.child(
								TextInput()
									.id("pat-label")
									.aria_label("Token label")
									.placeholder("e.g. Grok Responses API")
									.bind_value(move || label_input.get())
									.on_change(move |text| label_input.set(text.to_owned()))
									.class("rounded-md border border-slate-300 px-3 py-2 text-sm dark:border-slate-700"),
							),
					)
					.children(level_picker)
					.child(expiry_picker)
					.child(
						Button(if create.is_pending() {
							"Creating token…"
						} else {
							"Create token"
						})
						.enabled(!create.is_pending())
						.aria_busy(create.is_pending())
						.class("rounded-md bg-slate-900 px-4 py-2 text-sm font-medium text-white dark:bg-white dark:text-slate-900")
						.on_press(on_submit),
					),
			)
			.child(list_view)
	}
}

impl From<PersonalAccessTokens> for Element {
	fn from(component: PersonalAccessTokens) -> Self {
		component.render()
	}
}

impl IntoView for PersonalAccessTokens {
	fn into_view(self) -> Element {
		self.render()
	}
}

fn default_selected_scope(levels: &[LevelDescriptor]) -> Option<String> {
	levels
		.iter()
		.find(|level| level.default_cap)
		.or_else(|| levels.first())
		.map(|level| level.scope.clone())
}

fn selected_scopes(
	levels: &[LevelDescriptor],
	selected: RwSignal<Option<String>>,
	fallback: &[String],
) -> Vec<String> {
	if let Some(scope) = selected.get_untracked()
		&& let Some(level) = levels.iter().find(|lvl| lvl.scope == scope)
	{
		return if level.cumulative_scopes.is_empty() {
			vec![level.scope.clone()]
		} else {
			level.cumulative_scopes.clone()
		};
	}
	fallback.to_vec()
}

fn render_level_picker(
	levels: &[LevelDescriptor],
	selected_scope: RwSignal<Option<String>>,
) -> Option<Element> {
	if levels.is_empty() {
		return None;
	}

	let group = RadioGroup::new("pat-access-level").ok()?;
	let active = selected_scope.get();
	let rows =
		levels.iter().map(|level| {
			let checked = active.as_deref() == Some(level.scope.as_str());
			let scope = level.scope.clone();
			let title = if level.default_cap {
				format!("{} (Recommended)", level.title)
			} else {
				level.title.clone()
			};

			View()
				.class(
					"flex-row items-start gap-3 rounded-lg border border-slate-200 p-3 dark:border-slate-700",
				)
				.child(
					Radio(group.clone(), checked)
						.aria_label(level.title.clone())
						.on_toggle(move |is_checked| {
							if is_checked {
								selected_scope.set(Some(scope.clone()));
							}
						}),
				)
				.child(
					View()
						.class("flex-1 flex-col gap-0.5")
						.child(Text(title).class("text-sm font-medium"))
						.children((!level.description.is_empty()).then(|| {
							Text(level.description.clone()).class("text-xs text-slate-500")
						})),
				)
		});

	Some(
		View()
			.class("flex-col gap-2")
			.child(Text("Access level").class("text-sm font-medium"))
			.children(rows),
	)
}

fn render_expiry_picker(expiry_days: RwSignal<Option<u32>>) -> Element {
	let current = expiry_days.get();
	let buttons = EXPIRY_OPTIONS.iter().map(|(label, days)| {
		let selected = current == *days;
		let days = *days;
		let style = if selected {
			"rounded-md bg-slate-900 px-3 py-1.5 text-xs font-medium text-white dark:bg-white dark:text-slate-900"
		} else {
			"rounded-md border border-slate-300 px-3 py-1.5 text-xs font-medium dark:border-slate-700"
		};

		Button(*label)
			.aria_pressed(selected)
			.class(style)
			.on_press(move || expiry_days.set(days))
	});

	View()
		.class("flex-col gap-2")
		.child(Text("Expiration").class("text-sm font-medium"))
		.child(View().class("flex-row flex-wrap gap-2").children(buttons))
}

fn render_reveal_banner(
	created: &CreatedPersonalAccessToken,
	copied: RwSignal<bool>,
	revealed: RwSignal<Option<CreatedPersonalAccessToken>>,
	on_copy: Option<CopyCallback>,
) -> Element {
	let secret = created.token.clone();
	let secret_for_copy = secret.clone();
	let is_copied = copied.get();

	View()
		.class("flex-col gap-2 rounded-lg border border-emerald-300 bg-emerald-50 p-4 dark:border-emerald-800 dark:bg-emerald-950")
		.child(
			Text(format!(
				"Token `{}` created — copy it now. It will not be shown again.",
				created.summary.name
			))
			.class("text-sm font-medium text-emerald-900 dark:text-emerald-200"),
		)
		.child(
			Text(secret)
				.class("rounded bg-white px-3 py-2 font-mono text-xs dark:bg-slate-900"),
		)
		.child(
			View()
				.class("flex-row gap-2")
				.child(
					Button(if is_copied { "Copied" } else { "Copy token" })
						.class("rounded-md bg-emerald-700 px-3 py-1.5 text-xs font-medium text-white")
						.on_press(move || {
							if let Some(cb) = &on_copy {
								cb(secret_for_copy.clone());
							}

							copied.set(true);
						}),
				)
				.child(
					Button("Dismiss")
						.class("rounded-md border border-emerald-400 px-3 py-1.5 text-xs font-medium")
						.on_press(move || revealed.set(None)),
				),
		)
}

fn render_token_list(
	tokens: Option<&[PersonalAccessTokenSummary]>,
	levels: &[LevelDescriptor],
	busy: bool,
	on_revoke: impl Fn(String) + Clone + Send + Sync + 'static,
) -> Element {
	let rows: Vec<Element> = match tokens {
		None => vec![Status("Loading tokens…").class("text-sm text-slate-500")],
		Some(list) => {
			let active: Vec<&PersonalAccessTokenSummary> =
				list.iter().filter(|token| !token.revoked).collect();
			if active.is_empty() {
				vec![
					Status("No active Personal Access Tokens yet.").class("text-sm text-slate-500"),
				]
			} else {
				active
					.into_iter()
					.map(|token| {
						let badge = resolve_access_badge(&token.scopes, levels);
						let token_id = token.id.to_string();
						let revoke = on_revoke.clone();
						View()
							.class("flex-row items-center justify-between gap-3 rounded-lg border border-slate-200 p-3 dark:border-slate-800")
							.child(
								View()
									.class("flex-1 flex-col gap-0.5")
									.child(
										View()
											.class("flex-row items-center gap-2")
											.child(Text(token.name.clone()).class("text-sm font-medium"))
											.child(Text(badge).class("rounded bg-amber-50 px-2 py-0.5 text-xs font-medium text-amber-800 dark:bg-amber-950 dark:text-amber-300")),
									)
									.child(
										Text(format!("{}…", token.token_prefix))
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
		.child(Text("Active Tokens").class("text-sm font-medium"))
		.children(rows)
}

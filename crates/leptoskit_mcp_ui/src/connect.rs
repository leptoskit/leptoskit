//! [`ConnectAi`] drop-in screen driven by an extensible
//! [`ProviderCardRegistry`] and `/.well-known/mcp-connect.json`.

use std::sync::Arc;

use leptoskit_auth::ErrorResponse;
use leptoskit_mcp::ConnectMetadata;
use leptoskit_native::Element;
use leptoskit_native::IntoView;
use leptoskit_native::components::Button;
use leptoskit_native::components::Pressable;
use leptoskit_native::components::Status;
use leptoskit_native::components::Text;
use leptoskit_native::components::View;
use leptoskit_query::QueryHandle;
use leptoskit_reactive::Get;
use leptoskit_reactive::RwSignal;
use leptoskit_reactive::Set;
use leptoskit_reactive::provide_context;
use leptoskit_reactive::use_context;

use crate::client::use_connect_metadata;
use crate::providers::ProviderCard;
use crate::providers::ProviderCardRegistry;

type CopyCallback = Arc<dyn Fn(String) + Send + Sync>;
type OpenUrlCallback = Arc<dyn Fn(String) + Send + Sync>;
type RegistryCustomizer = Arc<dyn Fn(&mut ProviderCardRegistry) + Send + Sync>;

#[derive(Clone, Copy)]
struct ConnectState {
	metadata: QueryHandle<ConnectMetadata, ErrorResponse>,
	copied_label: RwSignal<Option<String>>,
	expanded: RwSignal<Option<String>>,
}

impl ConnectState {
	fn get_or_init() -> Self {
		use_context::<Self>().unwrap_or_else(|| {
			let state = Self {
				metadata: use_connect_metadata(),
				copied_label: RwSignal::new(None),
				expanded: RwSignal::new(None),
			};
			provide_context(state);
			state
		})
	}
}

/// Drop-in AI connection hub showing the app's MCP endpoint URL, protocol
/// badge, and extensible provider setup cards (Claude, `ChatGPT`, Gemini,
/// Grok, Meta Muse, Cursor, VS Code, plus any custom providers).
#[derive(Clone, Default)]
pub struct ConnectAi {
	title: Option<String>,
	endpoint: Option<String>,
	app_slug: Option<String>,
	customizer: Option<RegistryCustomizer>,
	on_copy: Option<CopyCallback>,
	on_open_url: Option<OpenUrlCallback>,
}

impl ConnectAi {
	/// Creates a new `ConnectAi` view that reads `/.well-known/mcp-connect.json`
	/// automatically when `endpoint` is not overridden.
	#[must_use]
	pub fn new() -> Self {
		Self::default()
	}

	/// Overrides the heading title (defaults to `"Connect AI Assistants"`).
	#[must_use]
	pub fn title(mut self, title: impl Into<String>) -> Self {
		self.title = Some(title.into());
		self
	}

	/// Overrides the MCP endpoint URL instead of reading it from
	/// `/.well-known/mcp-connect.json`.
	#[must_use]
	pub fn endpoint(mut self, url: impl Into<String>) -> Self {
		self.endpoint = Some(url.into());
		self
	}

	/// Overrides the app slug used in CLI commands and deeplinks.
	#[must_use]
	pub fn app_slug(mut self, slug: impl Into<String>) -> Self {
		self.app_slug = Some(slug.into());
		self
	}

	/// Customizes the [`ProviderCardRegistry`] — add future AI platforms, hide
	/// cards, replace built-ins, or reorder them.
	#[must_use]
	pub fn customize_providers(
		mut self,
		customize: impl Fn(&mut ProviderCardRegistry) + Send + Sync + 'static,
	) -> Self {
		self.customizer = Some(Arc::new(customize));
		self
	}

	/// Invoked whenever the user presses Copy on the endpoint URL or a setup
	/// command (wire to `leptoskit_plugin_clipboard` or browser clipboard).
	#[must_use]
	pub fn on_copy(mut self, handler: impl Fn(String) + Send + Sync + 'static) -> Self {
		self.on_copy = Some(Arc::new(handler));
		self
	}

	/// Invoked when the user presses a provider deeplink (such as `cursor://`
	/// or `vscode:`). Wire to `leptoskit_plugin_linking` on native hosts or
	/// `window.open` / location navigation in the browser.
	#[must_use]
	pub fn on_open_url(mut self, handler: impl Fn(String) + Send + Sync + 'static) -> Self {
		self.on_open_url = Some(Arc::new(handler));
		self
	}

	fn render(&self) -> Element {
		let state = ConnectState::get_or_init();
		let copied_label = state.copied_label;
		let expanded = state.expanded;

		let data = state.metadata.data();
		let endpoint = self
			.endpoint
			.clone()
			.or_else(|| data.as_ref().map(|meta| meta.endpoint.clone()))
			.unwrap_or_else(|| "/mcp".to_owned());
		let slug = self
			.app_slug
			.clone()
			.or_else(|| data.as_ref().map(|meta| meta.name.clone()))
			.unwrap_or_else(|| "app".to_owned());
		let protocol = data
			.as_ref()
			.map_or("2026-07-28", |meta| meta.protocol_version.as_str());
		let heading = self
			.title
			.clone()
			.unwrap_or_else(|| "Connect AI Assistants".to_owned());

		let mut registry = ProviderCardRegistry::with_builtins(&endpoint, &slug);

		if let Some(customizer) = &self.customizer {
			customizer(&mut registry);
		}

		let on_copy = self.on_copy.clone();
		let on_open_url = self.on_open_url.clone();
		let endpoint_for_copy = endpoint.clone();
		let cards: Vec<Element> = registry
			.visible_cards()
			.into_iter()
			.map(|card| {
				render_provider_card(
					card,
					expanded,
					copied_label,
					on_copy.clone(),
					on_open_url.clone(),
				)
			})
			.collect();

		let endpoint_copied = copied_label.get().as_deref() == Some("endpoint");
		let copy_endpoint_cb = on_copy.clone();

		View()
			.class("flex-col gap-5 rounded-xl border border-slate-200 bg-white p-6 dark:border-slate-800 dark:bg-slate-900")
			.child(
				View()
					.class("flex-col gap-1")
					.child(Text(heading).class("text-lg font-semibold"))
					.child(
						Text(format!(
							"Connect Claude, ChatGPT, Gemini, Grok, Meta Muse, Cursor, VS Code, or any MCP {protocol} client."
						))
						.class("text-sm text-slate-600 dark:text-slate-400"),
					),
			)
			.child(
				View()
					.class("flex-row items-center justify-between gap-3 rounded-lg bg-slate-50 px-4 py-3 dark:bg-slate-800")
					.child(
						View()
							.class("flex-1 flex-col gap-0.5")
							.child(Text("MCP Endpoint URL").class("text-xs font-medium text-slate-500"))
							.child(Text(endpoint).class("font-mono text-sm")),
					)
					.child(
						Button(if endpoint_copied { "Copied" } else { "Copy URL" })
							.class("rounded-md bg-slate-900 px-3 py-1.5 text-sm font-medium text-white dark:bg-white dark:text-slate-900")
							.on_press(move || {
								if let Some(cb) = &copy_endpoint_cb {
									cb(endpoint_for_copy.clone());
								}

								copied_label.set(Some("endpoint".to_owned()));
							}),
					),
			)
			.children(endpoint_copied.then(|| {
				Status("MCP endpoint URL copied.")
					.class("text-xs text-emerald-700 dark:text-emerald-400")
			}))
			.child(View().class("flex-col gap-3").children(cards))
	}
}

impl From<ConnectAi> for Element {
	fn from(component: ConnectAi) -> Self {
		component.render()
	}
}

impl IntoView for ConnectAi {
	fn into_view(self) -> Element {
		self.render()
	}
}

fn render_deeplink_action(
	card: &ProviderCard,
	url: &str,
	copied_label: RwSignal<Option<String>>,
	on_copy: Option<CopyCallback>,
	on_open_url: Option<OpenUrlCallback>,
) -> Element {
	let label = card
		.deeplink_label
		.clone()
		.unwrap_or_else(|| format!("Open in {}", card.name));
	let button_class = "rounded-md bg-indigo-600 px-3 py-1.5 text-xs font-medium text-white";

	if let Some(handler) = on_open_url {
		let target = url.to_owned();

		return Button(label)
			.class(button_class)
			.on_press(move || handler(target.clone()));
	}

	if leptoskit_native::props::is_safe_href(url) {
		return Pressable(label.clone())
			.href(url.to_owned())
			.class(button_class)
			.child(Text(label));
	}

	let target = url.to_owned();
	let copy_key = format!("deeplink:{}", card.id);

	Button(label).class(button_class).on_press(move || {
		if let Some(cb) = &on_copy {
			cb(target.clone());
		}

		copied_label.set(Some(copy_key.clone()));
	})
}

fn render_provider_card(
	card: &ProviderCard,
	expanded: RwSignal<Option<String>>,
	copied_label: RwSignal<Option<String>>,
	on_copy: Option<CopyCallback>,
	on_open_url: Option<OpenUrlCallback>,
) -> Element {
	let card_id = card.id.clone();
	let is_open = expanded.get().as_deref() == Some(card_id.as_str());
	let toggle_id = card_id.clone();

	let mut actions = Vec::new();

	if let Some(url) = &card.deeplink {
		actions.push(render_deeplink_action(
			card,
			url,
			copied_label,
			on_copy.clone(),
			on_open_url,
		));
	}

	actions.push(
		Button(if is_open { "Hide steps" } else { "Setup steps" })
			.aria_label(format!("Setup steps for {}", card.name))
			.class(
				"rounded-md border border-slate-300 px-3 py-1.5 text-xs font-medium dark:border-slate-700",
			)
			.on_press(move || {
				let next = if expanded.get().as_deref() == Some(toggle_id.as_str()) {
					None
				} else {
					Some(toggle_id.clone())
				};

				expanded.set(next);
			}),
	);

	let details = is_open.then(|| render_card_details(card, copied_label, on_copy));

	View()
		.class("flex-col gap-3 rounded-lg border border-slate-200 p-4 dark:border-slate-800")
		.child(
			View()
				.class("flex-row items-center justify-between gap-3")
				.child(
					View()
						.class("flex-1 flex-col gap-0.5")
						.child(
							View()
								.class("flex-row items-center gap-2")
								.child(Text(card.name.clone()).class("text-sm font-semibold"))
								.children(card.badge.as_ref().map(|badge| {
									Text(badge.clone()).class("rounded bg-slate-100 px-2 py-0.5 text-xs text-slate-700 dark:bg-slate-800 dark:text-slate-300")
								})),
						)
						.child(
							Text(card.tagline.clone())
								.class("text-xs text-slate-600 dark:text-slate-400"),
						),
				)
				.child(View().class("flex-row items-center gap-2").children(actions)),
		)
		.children(details)
}

fn render_card_details(
	card: &ProviderCard,
	copied_label: RwSignal<Option<String>>,
	on_copy: Option<CopyCallback>,
) -> Element {
	let command_row = card.command.as_ref().map(|cmd| {
		let cmd_text = cmd.clone();
		let copy_key = format!("cmd:{}", card.id);
		let is_copied = copied_label.get().as_deref() == Some(copy_key.as_str());
		let cmd_for_copy = cmd.clone();
		View()
			.class(
				"flex-row items-center justify-between gap-2 rounded bg-slate-100 px-3 py-2 dark:bg-slate-800",
			)
			.child(Text(cmd_text).class("flex-1 font-mono text-xs"))
			.child(
				Button(if is_copied { "Copied" } else { "Copy command" })
					.aria_label(format!("Copy command for {}", card.name))
					.class(
						"rounded border border-slate-300 px-2 py-1 text-xs dark:border-slate-600",
					)
					.on_press(move || {
						if let Some(cb) = &on_copy {
							cb(cmd_for_copy.clone());
						}

						copied_label.set(Some(copy_key.clone()));
					}),
			)
	});

	let steps = card.steps.iter().enumerate().map(|(idx, step)| {
		Text(format!("{}. {step}", idx + 1)).class("text-xs text-slate-700 dark:text-slate-300")
	});

	View()
		.class("flex-col gap-2 border-t border-slate-100 pt-3 dark:border-slate-800")
		.children(command_row)
		.children(steps)
}

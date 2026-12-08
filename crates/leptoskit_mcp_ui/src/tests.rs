//! Headless `WidgetTester` render and interaction tests for `ConnectAi`,
//! `ConnectedAiApps`, `PersonalAccessTokens`, and `consent_access_levels`.

use std::sync::Arc;
use std::sync::Mutex;

use leptoskit_idp::client::connected_apps;
use leptoskit_mcp::ConnectMetadata;
use leptoskit_mcp::tables::PersonalAccessTokenSummary;
use leptoskit_native::IntoView;
use leptoskit_native::NativeKind;
use leptoskit_query::QueryClient;
use leptoskit_reactive::Owner;
use leptoskit_reactive::untrack;
use leptoskit_testing::Finder;
use leptoskit_testing::WidgetTester;
use serde_json::json;

use crate::ConnectAi;
use crate::ConnectedAiApps;
use crate::PersonalAccessTokens;
use crate::ProviderCard;
use crate::client::connect_metadata;
use crate::client::personal_access_tokens;
use crate::consent_access_levels;

leptoskit_mcp::levels! {
	#[default_cap = Propose]
	enum DemoLevel {
		/// Read accounts and balances.
		#[title = "Read only"]
		Read = "budget:read",
		/// Draft moves for approval.
		#[title = "Suggest changes"]
		Propose = "budget:propose",
		/// Apply edits and deletes directly.
		#[title = "Full control"]
		Write = "budget:write",
	}
}

struct Still;

impl leptoskit_reactive::CustomExecutor for Still {
	fn spawn(&self, _task: leptoskit_reactive::PinnedFuture<()>) {}
	fn spawn_local(&self, _task: leptoskit_reactive::PinnedLocalFuture<()>) {}
}

fn mount_screen(
	fill: impl FnOnce(&QueryClient),
	draw: impl Fn() -> leptoskit_native::Element + 'static,
) -> WidgetTester {
	leptoskit_reactive::Executor::init_custom_executor(Still);
	let owner = Owner::new();
	owner.with(|| {
		let cache = QueryClient::new();
		cache.provide();
		fill(&cache);
	});
	WidgetTester::new(move || owner.with(|| untrack(&draw)), 640.0, 1200.0)
		.expect("screen renders headless")
}

fn has_text(tester: &WidgetTester, text: &str) -> bool {
	!tester.find_all(&Finder::text(text)).is_empty()
}

#[test]
fn connect_ai_renders_extensible_providers_copies_endpoint_and_expands_steps() {
	let copied = Arc::new(Mutex::new(Vec::<String>::new()));
	let copied_ref = Arc::clone(&copied);
	let opened = Arc::new(Mutex::new(Vec::<String>::new()));
	let opened_ref = Arc::clone(&opened);

	let meta: ConnectMetadata = serde_json::from_value(json!({
		"name": "openbudget",
		"title": "OpenBudget",
		"version": "1.0.0",
		"endpoint": "https://openbudget.fun/mcp",
		"path": "/mcp",
		"protocolVersion": "2026-07-28",
		"supportedVersions": ["2026-07-28"],
		"authMode": "idp_and_pat",
		"patEnabled": true,
		"oauthEnabled": true,
		"toolCount": 6
	}))
	.unwrap();

	let mut tester = mount_screen(
		move |cache| cache.set_query_data(&connect_metadata(), (), meta),
		move || {
			let copied_cb = Arc::clone(&copied_ref);
			let opened_cb = Arc::clone(&opened_ref);
			ConnectAi::new()
				.customize_providers(|registry| {
					registry
						.add(
							ProviderCard::new("acme", "Acme AI", "Custom future assistant.")
								.badge("Custom")
								.step("Paste the MCP endpoint in Acme AI Settings."),
						)
						.hide("vscode")
						.order(&["acme", "claude", "muse"]);
				})
				.on_copy(move |text| copied_cb.lock().unwrap().push(text))
				.on_open_url(move |url| opened_cb.lock().unwrap().push(url))
				.into_view()
		},
	);

	assert!(has_text(&tester, "https://openbudget.fun/mcp"));
	assert!(has_text(&tester, "Acme AI"));
	assert!(has_text(&tester, "Claude & Claude Code"));
	assert!(has_text(&tester, "Meta Muse & Muse Code"));
	assert!(has_text(&tester, "Cursor"));
	assert!(
		!has_text(&tester, "VS Code"),
		"hidden provider card must not render"
	);

	tester
		.tap(&Finder::role(NativeKind::Button, "Copy URL"))
		.expect("press Copy URL");
	assert_eq!(
		copied.lock().unwrap().as_slice(),
		&["https://openbudget.fun/mcp"]
	);

	tester
		.tap(&Finder::role(NativeKind::Button, "Install in Cursor"))
		.expect("press Install in Cursor");
	let opened_urls = opened.lock().unwrap();
	assert_eq!(opened_urls.len(), 1);
	assert!(
		opened_urls[0].starts_with("cursor://anysphere.cursor-mcp/mcp/install?"),
		"unexpected deeplink: {}",
		opened_urls[0]
	);

	tester
		.tap(&Finder::role(NativeKind::Button, "Setup steps for Acme AI"))
		.expect("expand Acme AI");
	assert!(has_text(
		&tester,
		"1. Paste the MCP endpoint in Acme AI Settings."
	));
}

#[test]
fn connected_ai_apps_unifies_oauth_grants_and_pats_with_level_badges() {
	let oauth_apps: Vec<leptoskit_idp::ConnectedApp> = serde_json::from_value(json!([
		{
			"app": { "client_id": "https://claude.ai/client.json", "name": "Claude", "site": "claude.ai" },
			"scopes": [
				{ "name": "budget:read", "description": "Read" },
				{ "name": "budget:propose", "description": "Propose" }
			],
			"connected_at": "2026-12-01T10:00:00Z",
			"last_used_at": "2026-12-05T15:00:00Z"
		}
	]))
	.unwrap();

	let pats: Vec<PersonalAccessTokenSummary> = serde_json::from_value(json!([
		{
			"id": "00000000-0000-4000-8000-000000000099",
			"name": "Grok Responses API",
			"tokenPrefix": "pat_ab12cd34",
			"scopes": ["budget:read"],
			"createdAt": "2026-12-02T00:00:00Z",
			"revoked": false
		}
	]))
	.unwrap();

	let tester = mount_screen(
		move |cache| {
			cache.set_query_data(&connected_apps(), (), oauth_apps);
			cache.set_query_data(&personal_access_tokens(), (), pats);
		},
		|| ConnectedAiApps::new().levels::<DemoLevel>().into_view(),
	);

	assert!(has_text(&tester, "Claude"));
	assert!(has_text(&tester, "From claude.ai"));
	assert!(has_text(&tester, "Suggest changes"));
	assert!(has_text(&tester, "Grok Responses API"));
	assert!(has_text(&tester, "Read only"));
	assert!(
		!tester
			.find_all(&Finder::role(NativeKind::Button, "Disconnect Claude"))
			.is_empty()
	);
	assert!(
		!tester
			.find_all(&Finder::role(
				NativeKind::Button,
				"Revoke Grok Responses API"
			))
			.is_empty()
	);
}

#[test]
fn personal_access_tokens_preselects_default_cap_and_validates_empty_label() {
	let mut tester = mount_screen(
		|cache| cache.set_query_data(&personal_access_tokens(), (), Vec::new()),
		|| {
			PersonalAccessTokens::new()
				.levels::<DemoLevel>()
				.into_view()
		},
	);

	let semantics = tester.semantics();
	assert!(
		semantics.contains(r#"radio "Suggest changes" [checked=true]"#),
		"expected default_cap radio checked:\n{semantics}"
	);
	assert!(
		semantics.contains(r#"radio "Full control" [checked=false]"#),
		"expected higher tier radio unchecked:\n{semantics}"
	);

	tester
		.toggle(&Finder::role(NativeKind::Radio, "Read only"), true)
		.expect("downgrade to Read only");
	let after = tester.semantics();
	assert!(
		after.contains(r#"radio "Read only" [checked=true]"#),
		"expected Read only checked after toggle:\n{after}"
	);

	tester
		.tap(&Finder::role(NativeKind::Button, "Create token"))
		.expect("submit empty form");
	assert!(has_text(&tester, "Enter a label for the token first."));

	let consent_levels = consent_access_levels::<DemoLevel>();
	assert_eq!(consent_levels.len(), 3);
	assert!(consent_levels[1].default_cap);
	assert_eq!(consent_levels[1].title, "Suggest changes");
}

# Connect AI agents with MCP

People increasingly reach for Claude, ChatGPT, Gemini, Grok, Meta Muse, Cursor, or VS Code to check balances, summarize records, and draft changes in the apps they already use. Handing an external assistant a user's password or an unrestricted API key is unsafe, and building a custom integration server for every provider duplicates your authentication, authorization, and validation code.

`leptoskit::mcp` turns your existing LeptosKit app into a hardened **Model Context Protocol (MCP)** server with one `[mcp]` table in `leptoskit.toml`. It speaks MCP `2026-07-28` (and stays statelessly compatible with `2025-11-25`, `2025-06-18`, `2025-03-26`, and `2024-11-05`), reuses your [server functions](06-server-functions.md), [database access policies](22-database.md), and [OAuth 2.1 identity provider](25-sign-in-with-your-app.md), adds scoped Personal Access Tokens (`pat_…`), generates portable plugin bundles for every major provider, and ships cross-platform screens so users can connect and revoke AI assistants inside your app.

The MCP server runs on your backend host (Linux, macOS, or Windows). The connection, connected-apps, token, and consent screens render with shared builder components on web, iOS, Android, macOS, Windows, Linux, the terminal, HarmonyOS (experimental), and Wear OS / watchOS (experimental); see [Platform notes](#platform-notes) for what differs per platform.

## Turn on MCP

Enable the `mcp` and `mcp-ui` features on `leptoskit` alongside your server and database features:

```toml
leptoskit = { version = "0.4", features = ["auth", "auth-ui", "idp", "mcp", "mcp-ui", "db-sqlite", "server"] }
```

Add `[mcp]` to `leptoskit.toml`, or run `leptoskit mcp enable` to scaffold the configuration and optional `[auth.idp]` defaults for you:

```toml
[auth]
app_name = "My Budget"
origin = "https://budget.example.com"
keys_env = "AUTH_ENCRYPTION_KEYS"

[auth.idp]
consent_page = "/consent"
client_documents = true
dynamic_registration = true

[mcp]
path = "/mcp"
title = "My Budget"
expose = "annotated"
auth = "idp_and_pat"
scope_visibility = "filtered"
```

### Default exposure policy

By default, `[mcp].expose` is `"annotated"` so nothing is published to AI clients by accident. You can change the app-wide default in `leptoskit.toml` and still override individual operations with `#[mcp::tool]` or `#[mcp::hidden]`:

| `expose` value          | What becomes an MCP tool by default                                                                   | Per-operation override                                                                                 |
| ----------------------- | ----------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------ |
| `"annotated"` (default) | Only `#[api]` operations explicitly marked `#[mcp::tool]`, plus standalone `#[mcp::tool]` functions.  | Add `#[mcp::tool]` to expose.                                                                          |
| `"scoped"`              | Every `#[api(scope = ...)]` operation with declared scopes, plus standalone `#[mcp::tool]` functions. | Add `#[mcp::hidden]` to keep private; add `#[mcp::tool]` to customize or expose an unscoped operation. |
| `"public"`              | Every `#[api]` operation that is not excluded or marked `#[mcp::hidden]`.                             | Add `#[mcp::hidden]` or list the name in `[mcp].exclude`.                                              |

### Authentication modes and Personal Access Tokens

`[mcp].auth` selects how callers authenticate on `/mcp`:

| `auth` value       | Behavior                                                                                                                                                                      |
| ------------------ | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `"auto"` (default) | Requires `leptoskit_idp` OAuth 2.1 tokens whenever `[auth.idp]` is attached; otherwise runs unauthenticated (useful for local development or public read-only servers).       |
| `"idp"`            | OAuth 2.1 access tokens issued by `leptoskit_idp` with RFC 9728 Protected Resource Metadata discovery and in-band `_meta["mcp/www_authenticate"]` step-up challenges.         |
| `"pat"`            | Scoped Personal Access Tokens (`pat_…`) stored as SHA-256 hashes in the `mcp` database pack.                                                                                  |
| `"idp_and_pat"`    | Accepts both OAuth 2.1 tokens (for Claude, ChatGPT, Gemini, Cursor, VS Code) and scoped PATs (for xAI/Grok API, CI scripts, and headless agents) on the same `/mcp` endpoint. |
| `"bearer"`         | Delegates bearer token verification to your own `BearerVerifier` implementation.                                                                                              |
| `"none"`           | Allows unauthenticated access.                                                                                                                                                |

When using PATs, register the `mcp` database pack next to `auth` and `idp`:

```rust
leptoskit::db::packs!(leptoskit_auth, leptoskit_idp, leptoskit_mcp);
```

Your next migration creates `mcp_personal_access_tokens`. Plaintext secrets are returned once at creation time, stored only as SHA-256 hashes, and verified in constant time. First-party browser/native user sessions manage PATs through `GET`/`POST /mcp-tokens` and `DELETE /mcp-tokens/{id}`; delegated OAuth tokens and PATs themselves are forbidden from minting or revoking tokens.

### Check tokens with another service

When people already sign in to AI apps through another authorization server, such as an existing backend, set `auth = "bearer"` and give the server a `BearerVerifier` that asks that service about each token. The verifier can attach what it learned to the caller, and every tool, resource, and prompt handler reads it back:

```rust
use std::future::Future;
use std::pin::Pin;

use leptoskit::mcp::{BearerVerifier, Caller, McpError};

#[derive(Clone)]
struct Upstream {
	user_id: String,
	token: String,
}

struct BackendVerifier;

impl BearerVerifier for BackendVerifier {
	fn verify<'a>(
		&'a self,
		token: &'a str,
	) -> Pin<Box<dyn Future<Output = leptoskit::mcp::Result<Caller>> + Send + 'a>> {
		Box::pin(async move {
			// Ask the backend who owns `token` and which level it carries.
			let user_id = "user-1".to_owned();
			Ok(Caller::with_scopes(format!("grant:{user_id}"), ["budget:read"])
				.with_extension(Upstream { user_id, token: token.to_owned() }))
		})
	}
}
```

A handler calls `cx.caller().extension::<Upstream>()` to forward the token. Extensions never appear in logs, audit records, or `Debug` output.

Return `McpError::Unauthorized` for a token the service refused: the client gets `401` with `error="invalid_token"` and signs in again. Any other error, such as the service being down, answers `503` with `Retry-After`, so the client keeps the token and retries. When the other service also publishes the protected resource metadata, point challenges at it with `.resource_metadata_url("https://auth.example.com/.well-known/oauth-protected-resource/mcp")` on the builder.

## Define hierarchical access levels

Flat OAuth scopes are hard for end users to reason about. `mcp::levels!` lets you declare cumulative permission tiers—where each tier implies every tier below it—and pick a safer `#[default_cap = ...]` that preselects a lower tier on the consent screen even when an AI client asks for full access:

```rust
leptoskit::mcp::levels! {
	#[default_cap = Propose]
	pub enum BudgetLevel {
		/// Inspect envelopes and balances without changing data.
		#[title = "Read only"]
		Read = "budget:read",
		/// Inspect data and draft changes for human review.
		#[title = "Suggest changes"]
		Propose = "budget:propose",
		/// Apply changes and clear envelopes directly.
		#[title = "Full control"]
		Write = "budget:write",
	}
}
```

`mcp::levels!` implements `leptoskit_rpc::Scopes`, so the exact same enum works on `#[api(scope = BudgetLevel::Read)]`, `#[mcp::tool(scope = BudgetLevel::Write)]`, your OAuth consent screen, and Personal Access Token creation.

When `scope_visibility = "filtered"` (the default), `tools/list` hides tools above the caller's granted tier so models stay focused on what they can actually run. If a caller invokes a higher-tier tool anyway, the server returns an in-band tool error with an RFC 9728 `_meta["mcp/www_authenticate"]` step-up challenge naming the required scope.

## Author one domain guide

Instead of repeating instructions across server prompts, `SKILL.md`, `GEMINI.md`, and `TOOLS.md`, define a single `Guide`:

```rust
use leptoskit::mcp::Guide;

pub fn budget_guide() -> Guide {
	Guide::new("budget-guide")
		.title("My Budget Guide")
		.description("Domain rules for AI assistants connected to My Budget.")
		.expose_as_resource("budget://guide/rules", "Budget Rules")
		.expose_as_prompt(
			"budget_onboarding",
			"Explain how to inspect and update envelopes safely.",
		)
		.static_rules(
			"- Always call `list_envelopes` before proposing transfers.\n\
			 - Pass currency amounts as integer cents (`amount_cents`).",
		)
		.level_instructions(|level: BudgetLevel| match level {
			BudgetLevel::Read => "Inspect envelopes and balances without modifying data.",
			BudgetLevel::Propose => "Use `propose_allocation` so changes wait for user approval.",
			BudgetLevel::Write => "Destructive operations require explicit confirmation.",
		})
}
```

Attaching `.guide(budget_guide())` automatically publishes the guide as:

- Caller-level-aware `instructions` in `initialize` and `server/discover`
- A readable MCP resource (`budget://guide/rules`) and prompt (`budget_onboarding`)
- An `io.modelcontextprotocol/skills` manifest with `sha256:` content digests
- Generated `SKILL.md`, `GEMINI.md`, and `TOOLS.md` files in your provider plugin bundle

## Expose tools, resources, prompts, apps, and events

### Bridge existing `#[api]` operations

Stack `#[mcp::tool]` directly above any `#[api]` or `#[rpc::*]` operation to expose it without duplicating business logic. Every MCP call runs through your normal RPC pipeline (`Via::Mcp`)—preserving database row-level security, guards, rate limits, and idempotency keys:

```rust
#[leptoskit::mcp::tool(
	read_only = true,
	title = "List Envelopes",
	ui = "ui://my-budget/overview"
)]
#[api(scope = BudgetLevel::Read)]
pub async fn list_envelopes(cx: rpc::Cx) -> Result<Vec<Envelope>, rpc::Error> {
	// Runs as the consenting user with full DB policies applied.
	todo!()
}
```

### Standalone tools, confirmations, and MCP Tasks

Write MCP-only tools, resources, and prompts directly with `#[mcp::tool]`, `#[mcp::resource]`, and `#[mcp::prompt]`:

```rust
use leptoskit::mcp::{CallToolResult, PromptCx, PromptMessages, ResourceContent, ResourceCx, ToolCx};
use serde_json::json;

/// Clears all funds from an envelope after explicit user confirmation.
///
/// # Arguments
///
/// * `envelope` - Envelope name to clear.
#[leptoskit::mcp::tool(
	destructive = true,
	scope = BudgetLevel::Write,
	confirm = "Clear all budgeted funds from {envelope}?"
)]
pub async fn clear_envelope(_cx: &ToolCx, envelope: String) -> leptoskit::mcp::Result<CallToolResult> {
	Ok(CallToolResult::structured(json!({ "cleared": envelope })))
}

/// Imports a large bank statement asynchronously as an MCP Task.
///
/// # Arguments
///
/// * `rows` - Number of statement rows to import.
#[leptoskit::mcp::tool(task = true, scope = BudgetLevel::Write)]
pub async fn import_statement(_cx: &ToolCx, rows: u32) -> leptoskit::mcp::Result<CallToolResult> {
	Ok(CallToolResult::structured(json!({ "importedRows": rows })))
}

#[leptoskit::mcp::resource(
	uri = "budget://envelopes/{name}",
	mime_type = "text/markdown",
	scope = BudgetLevel::Read
)]
pub async fn read_envelope(_cx: &ResourceCx, name: String) -> leptoskit::mcp::Result<ResourceContent> {
	Ok(ResourceContent::markdown(format!("# Envelope: {name}\n")))
}

#[leptoskit::mcp::prompt(name = "monthly_review", scope = BudgetLevel::Read)]
pub async fn monthly_review(_cx: &PromptCx, month: Option<String>) -> leptoskit::mcp::Result<PromptMessages> {
	let target = month.unwrap_or_else(|| "this month".to_owned());
	Ok(PromptMessages::user(format!("Summarize spending for {target} and suggest adjustments.")))
}
```

- **Stateless confirmations & form elicitations (`2026-07-28` MRTR):** `confirm = "…"` (or `cx.confirm(…)` / `cx.elicit::<Form>(…)`) pauses on round-trip 1 with `resultType: "input_required"` and an HMAC-SHA256-sealed continuation token bound to caller identity, tool name, argument digest, and expiry. Pass `.elicitation_secret(secret)` on `ServerBuilder` so any load-balanced replica can verify round-trip 2 without sticky sessions. Clients on older protocol versions degrade cleanly using `destructiveHint`.
- **MCP Tasks (`io.modelcontextprotocol/tasks`):** Tools marked `task = true` (or called with `params.task`) return `resultType: "task"` and support `tasks/get`, `tasks/result`, `tasks/list`, and `tasks/cancel` with strict per-caller tenant isolation. Plug in a persistent backend via `.task_backend(...)` if tasks must survive server restarts.
- **Dynamic runtime registration:** Register tools, resources, or prompts at runtime with `ServerBuilder::tool(DynamicTool::new(…))`, `.resource(DynamicResource::new(…))`, and `.prompt(DynamicPrompt::new(…))`.

### Interactive MCP Apps (`io.modelcontextprotocol/ui`)

Attach an interactive card to any tool with `#[mcp::app(uri = "ui://…")]` and link it via `ui = "ui://…"`. Hosts supporting MCP Apps render the sandboxed iframe with matching theme CSS variables and strict Content Security Policy declarations, while text-only clients receive the tool's normal `content` and `structuredContent`:

```rust
use leptoskit::mcp::{McpApp, McpAppCsp};

#[leptoskit::mcp::app(
	uri = "ui://my-budget/overview",
	title = "Budget Overview",
	scope = BudgetLevel::Read
)]
pub fn budget_overview_app() -> McpApp {
	McpApp::sandboxed_widget(
		"budget-overview",
		"ui://my-budget/overview",
		"Budget Overview",
		"# Monthly Envelopes\nReady to inspect.",
	)
	.csp(McpAppCsp::new().connect_domain("https://budget.example.com"))
}
```

### Show what the agent writes inside the chat

A chart that answers "what if I saved more?" helps more than a paragraph of numbers. With the `mcp-agent-ui` feature on the server, an agent can write the same [interfaces from agents](31-agent-interfaces.md) your app shows, and Claude, ChatGPT, Gemini, and Grok draw them inside the conversation: figures, charts, and sliders the person moves to explore a what-if.

```rust
use leptoskit::agent_ui::AgentUi;
use leptoskit::mcp::{AgentUiViews, DynamicTool, Server};
use serde_json::{json, Map};

let views = AgentUiViews::new(AgentUi::new).title("Budget view");
let shown = views.clone();
let server = Server::builder()
	.agent_ui(&views)
	.tool(
		DynamicTool::new(
			"show_view",
			"Shows the person a view you write: Markdown with components, formulas and charts.",
			json!({ "type": "object", "properties": { "source": { "type": "string" } }, "required": ["source"] }),
			move |_cx, arguments| {
				let views = shown.clone();
				async move {
					let source = arguments["source"].as_str().unwrap_or_default().to_owned();
					Ok(views.result(&source, &Map::new(), "Here is the view."))
				}
			},
		)
		.read_only()
		.ui(views.uri()),
	)
	.build()?;
```

The server draws the document to HTML, so the card needs no WebAssembly, which these hosts do not run. When the person moves a slider or presses a button, the card asks the server to draw it again with their changes, through a tool that hosts keep out of the model's list. A button with `action="ask"` sends its value to the conversation as the person's next message. Problems in the document go back to the agent in the tool's text, so it can fix them. The card follows the host's light or dark theme.

Put the language reference from `AgentUi::reference` in your guide or a resource, so agents know the components and formulas. Hosts without MCP Apps get the tool's text instead.

### Opt-in events and Standard Webhooks

Set `events = true` under `[mcp]` (disabled by default) to enable typed `#[mcp::event]` broadcasts over authenticated caller-scoped SSE (`GET /mcp/events`) and Standard Webhooks HMAC-SHA256 subscriptions (`subscriptions/create`, `subscriptions/list`, `subscriptions/delete`):

```rust
use serde::{Deserialize, Serialize};

#[leptoskit::mcp::event(topic = "budget.envelope.updated")]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnvelopeUpdated {
	pub envelope: String,
	pub balance_cents: i64,
}
```

Publish from any server handler with `server.event_hub().publish(Some(caller_key), &event)`.

## Mount the server or run over `stdio`

Compose `server.router()`, `server.layer()` (for `pat_…` tokens), and `idp.layer()` (for OAuth 2.1 tokens) on your Axum app, and call `export_manifest_if_requested()` before opening databases so the CLI can inspect your compiled tools cleanly:

```rust
use leptoskit::mcp::Server;
use leptoskit_config::LeptoskitConfig;

pub fn build_mcp_server(
	config: &LeptoskitConfig,
	rpc: &leptoskit::rpc::server::Server,
	idp: &leptoskit::idp::Idp,
) -> leptoskit::mcp::Result<Server> {
	Server::from_rpc(rpc)
		.from_config(config)?
		.idp(idp)
		.levels::<BudgetLevel>()
		.guide(budget_guide())
		.build()
}
```

On startup:

```rust
let mcp = build_mcp_server(&config, &rpc, &idp)?;
mcp.export_manifest_if_requested();

let app = axum::Router::new()
	.merge(mcp.router())
	.merge(idp.router())
	.layer(idp.layer())
	.layer(mcp.layer());
```

For local desktop or CLI tools without HTTP, call `mcp.serve_stdio(Caller::anonymous()).await` (or pass a scoped `Caller`) instead.

### Hardening built in

Every Streamable HTTP endpoint enforces:

- **Strict browser `Origin` allowlist (`403 Forbidden`):** non-browser CLIs and desktop apps without an `Origin` header are allowed; browser requests must match `[auth].origin` or `[mcp].allowed_origins`.
- **Pre-auth body cap (`413 Payload Too Large`):** defaults to 1 MiB (`[mcp].max_body_bytes`), enforced before token verification.
- **Per-caller sliding-window rate limit (`429 Too Many Requests`):** defaults to 120 requests/minute (`[mcp].rate_limit_per_minute`), keyed per isolated grant or PAT so one misbehaving agent cannot starve another.
- **Secret-free audit trail:** every request emits an `AuditEvent` (method, target, client ID, grant ID, auth kind, level, duration, outcome, W3C `traceparent` — never bearer tokens or argument values) to `AuditSink`.

## Add in-app connection and consent screens

`leptoskit::mcp_ui` provides drop-in builder screens so people can connect AI assistants, review active OAuth grants and PATs in one list, mint/revoke scoped tokens, and downgrade permissions during OAuth consent:

```rust
use leptoskit::auth_ui::Consent;
use leptoskit::mcp_ui::{
	ConnectAi, ConnectedAiApps, PersonalAccessTokens, ProviderCard, consent_access_levels,
};
use leptoskit::prelude::*;

#[component]
pub fn AiSettingsScreen() -> Element {
	View()
		.class("flex-col gap-6 p-6")
		.child(
			ConnectAi::new()
				.customize_providers(|registry| {
					registry.add(
						ProviderCard::new("acme", "Acme AI", "Internal team assistant.")
							.badge("Custom")
							.step("Copy the MCP URL above and paste it in Acme AI Settings."),
					);
				})
				.into_view(),
		)
		.child(ConnectedAiApps::new().into_view())
		.child(PersonalAccessTokens::new().into_view())
}

#[component]
pub fn BudgetConsentScreen(request: Option<String>) -> Element {
	Consent::new(request.as_deref())
		.access_levels(consent_access_levels::<BudgetLevel>())
		.into_view()
}
```

`ProviderCardRegistry` ships with cards for Claude & Claude Code, ChatGPT & Codex, Google Gemini & Gemini CLI, Grok & xAI API, Meta Muse & Muse Code, Cursor (with one-click deeplink), and VS Code (with one-click deeplink). Use `.add(...)`, `.hide(...)`, and `.order(...)` to add future or internal providers without modifying LeptosKit.

## Generate provider plugins and verify with the CLI

Once your app compiles, the `leptoskit mcp` CLI inspects your server, generates portable plugin bundles, verifies live endpoints, and installs local configs:

```bash
# Export the compiled MCP manifest JSON
leptoskit mcp spec

# List all tools, annotations, scopes, resources, and prompts
leptoskit mcp list

# Generate portable plugins for every configured provider under integrations/<app>/
leptoskit mcp plugin generate

# Verify checked-in generated plugins match your current code (fails on drift)
leptoskit mcp plugin generate --check

# Audit your live server (401 challenge, RFC 9728/8414 metadata, CORS, Origin check, protocol versions)
leptoskit mcp doctor https://budget.example.com/mcp

# Install your endpoint into Claude Desktop, Claude Code, Cursor, VS Code, or Gemini CLI
leptoskit mcp install --client cursor --url https://budget.example.com/mcp

# Smoke-test any MCP tool from the terminal
leptoskit mcp call list_envelopes --url http://localhost:3000/mcp --token "$MCP_TOKEN"
```

### Extend with custom providers

Built-in generators cover `claude`, `claude-desktop` (deterministic `.mcpb` archive), `chatgpt`, `gemini`, `grok`, `muse`, `cursor`, `vscode`, `registry` (`server.json`), and `generic`. You can add any future or internal provider in `leptoskit.toml` without touching Rust code, using declarative options, a `template` file with `{{name}}`, `{{title}}`, `{{endpoint}}`, and `{{option.<key>}}` placeholders, or an external `command`:

```toml
[mcp.plugins.custom.acme]
name = "Acme Assistant"
template = "plugin-templates/acme/acme-mcp.json"
manifest_path = "acme/acme-mcp.json"

[mcp.plugins.custom.acme.options]
vendor = "Acme Assistant"
```

For Rust-side codegen extensions, implement `ProviderPlugin` and register it on `ProviderRegistry` in `leptoskit_mcp_codegen`.

## Platform notes

| Platform                             | What works                                                                                                                                                                                     | Specific differences or limits                                                                                                                                                                           |
| ------------------------------------ | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **Server (Linux, macOS, Windows)**   | Full Streamable HTTP `/mcp`, `stdio`, OAuth 2.1 + PATs, MRTR elicitations, MCP Tasks, MCP Apps, opt-in Events/SSE, and CLI codegen/doctor.                                                     | Run the server on a host reachable over HTTPS for remote AI clients (ChatGPT, Claude Web, Gemini, Grok). Local `http://localhost:3000/mcp` and `stdio` work for desktop/CLI clients on the same machine. |
| **Web**                              | `ConnectAi`, `ConnectedAiApps`, `PersonalAccessTokens`, and downgradeable `Consent` screens render as DOM elements and talk to `/.well-known/mcp-connect.json`, `/mcp-tokens`, and `/oauth/*`. | Browser security blocks arbitrary `cursor://` / `vscode:` protocol opens unless the user confirms the OS prompt; copyable setup steps and endpoints always remain available.                             |
| **macOS, Windows, Linux (native)**   | All `leptoskit::mcp_ui` and `Consent` screens render as native widgets (AppKit, Win32, GTK 4).                                                                                                 | Pass `on_copy` and `on_open_url` callbacks on `ConnectAi` to wire your host's clipboard and URL opener plugins; desktop deeplinks launch installed local editors directly.                               |
| **iOS and Android**                  | All `leptoskit::mcp_ui` and `Consent` screens render as native mobile controls (UIKit, Android views).                                                                                         | Desktop editor deeplinks (`cursor://`, `vscode:`) do not open desktop IDEs on phones; users copy the endpoint URL or connect mobile/cloud AI apps through OAuth.                                         |
| **Terminal**                         | `ConnectAi`, `ConnectedAiApps`, `PersonalAccessTokens`, and `Consent` render in TUI layouts, and `leptoskit mcp` CLI commands work directly.                                                   | Protocol deeplinks cannot launch GUI editors in headless terminals; use `leptoskit mcp install` or copy the endpoint URL instead.                                                                        |
| **HarmonyOS (experimental)**         | Shared `mcp_ui` screens use standard built-in widgets (`View`, `Text`, `Button`, `Radio`, `TextInput`).                                                                                        | Device-side OAuth redirect handoff and clipboard integration have not yet been validated on HarmonyOS hardware.                                                                                          |
| **Wear OS / watchOS (experimental)** | Not targeted for MCP settings or OAuth consent flows.                                                                                                                                          | Direct users to manage AI connections and Personal Access Tokens from your phone, desktop, or web app.                                                                                                   |

See the complete working reference example in [`examples/mcp_budget`](https://github.com/leptoskit/leptoskit/tree/main/examples/mcp_budget) (and [Examples](../examples.md)).

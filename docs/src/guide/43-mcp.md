# Connect AI agents with MCP

People increasingly reach for Claude, ChatGPT, Gemini, Grok, Meta Muse, Cursor, or VS Code to inspect records, summarize accounts, and draft changes in the apps they already use. Handing an external assistant a user's password or an unrestricted API key is unsafe, and writing custom integration servers per provider duplicates your authentication, authorization, and validation logic.

`leptoskit::mcp` turns your LeptosKit app into a hardened **Model Context Protocol (MCP)** server with one `[mcp]` table in `leptoskit.toml`. It speaks MCP `2026-07-28` (with stateless compatibility for `2025-11-25`, `2025-06-18`, `2025-03-26`, and `2024-11-05`), reuses your [server functions](06-server-functions.md), [database row-level policies](22-database.md), and [OAuth 2.1 identity provider](25-sign-in-with-your-app.md), adds scoped Personal Access Tokens (`pat_…`), generates portable plugin bundles for 10+ AI clients, and ships cross-platform UI screens so users can connect and revoke AI assistants inside your app.

> [!NOTE] **App MCP server vs. CLI developer MCP server:** This page covers building an MCP server **inside your app** (`leptoskit::mcp`) so end users can connect external AI assistants to your product. For the developer MCP server built into the CLI (`lk mcp serve` / `lk mcp http`) that lets coding agents inspect your app's DevTools, reactive graph, traces, devices, and LeptosKit Cloud, see [Debugging with DevTools](26-devtools.md), [Replaying crashes with traces](43-trace-replay.md), and [LeptosKit Cloud](41-leptoskit-cloud.md).

The MCP server runs on your backend host (Linux, macOS, or Windows). The connection, connected-apps, token, and consent screens render with shared builder components on web, iOS, Android, macOS, Windows, Linux, the terminal, HarmonyOS (experimental), and Wear OS / watchOS (experimental); see [Platform notes](#platform-notes).

## Turn on MCP

Enable `mcp` and `mcp-ui` alongside `rpc`, `query`, `auth`, `auth-ui`, `idp`, your database backend, and `server`:

```toml
[dependencies]
leptoskit = { version = "0.5.2", features = ["auth", "auth-ui", "db-sqlite", "idp", "mcp", "mcp-ui", "query", "rpc", "server"] }
# Optional: add `leptoskit_mcp` directly if you want to omit `crate = "leptoskit::mcp"`
# on `#[mcp::tool]` / `#[mcp::resource]` / `#[mcp::prompt]` / `#[mcp::app]` / `#[mcp::event]`.
leptoskit_mcp = { version = "0.5.2", features = ["server"] }
```

> [!IMPORTANT] **Proc-macro crate path:** `#[mcp::tool]`, `#[mcp::hidden]`, `#[mcp::resource]`, `#[mcp::prompt]`, `#[mcp::app]`, and `#[mcp::event]` resolve generated paths through `::leptoskit_mcp` by default. Either add `leptoskit_mcp` as a direct dependency (as above) or pass `crate = "leptoskit::mcp"` on each attribute (for example `#[leptoskit::mcp::tool(crate = "leptoskit::mcp", read_only)]`). Declarative `leptoskit::mcp::levels!` works without a direct `leptoskit_mcp` dependency.

Add `[mcp]` to `leptoskit.toml`, or run `lk mcp enable` (`--expose annotated|scoped|public`, `--auth auto|idp|pat|idp-and-pat|bearer|none`, `--dry-run`) to scaffold `[mcp]` and `[auth.idp]` cleanly while preserving comments:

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
enabled = true
path = "/mcp"
title = "My Budget"
expose = "annotated"
auth = "idp_and_pat"
scope_visibility = "filtered"
allowed_origins = ["https://budget.example.com"]
max_body_bytes = 1048576
rate_limit_per_minute = 120
apps = true
tasks = true
events = false
serve_connect_metadata = true

[mcp.providers.google]
non_rotating_refresh = true

[mcp.providers.openai]
domain_challenge_env = "OPENAI_APPS_CHALLENGE"
```

### Default exposure policy

By default, `[mcp].expose` is `"annotated"` so nothing is published to AI clients accidentally:

| `expose` value          | What becomes an MCP tool by default                                                                                      | Per-operation override                                                                                 |
| ----------------------- | ------------------------------------------------------------------------------------------------------------------------ | ------------------------------------------------------------------------------------------------------ |
| `"annotated"` (default) | `#[api(agent, ...)]` operations with MCP enabled and `#[mcp::tool]` functions.                                           | Add `#[mcp::tool]` to expose.                                                                          |
| `"scoped"`              | Every `#[api(scope = ...)]` operation with declared scopes, plus standalone `#[mcp::tool]` functions.                    | Add `#[mcp::hidden]` to keep private; add `#[mcp::tool]` to customize or expose an unscoped operation. |
| `"public"`              | Every `#[api]` operation not listed in `[mcp].exclude` or marked `#[mcp::hidden]`. Blocked by `lk mcp doctor --release`. | Add `#[mcp::hidden]` or list the name in `[mcp].exclude`.                                              |

Use `[mcp].tags = [...]` to restrict RPC exposure to matching tags and `[mcp].exclude = [...]` to exclude specific operation names.

### Authentication modes and Personal Access Tokens

`[mcp].auth` selects how callers authenticate on `/mcp`:

| `auth` value       | Behavior                                                                                                                                                                                              |
| ------------------ | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `"auto"` (default) | Requires `leptoskit_idp` OAuth 2.1 tokens whenever `[auth.idp]` is attached; otherwise allows anonymous access for local development or public read-only servers.                                     |
| `"idp"`            | OAuth 2.1 access tokens issued by `leptoskit_idp` with RFC 9728 Protected Resource Metadata (`/.well-known/oauth-protected-resource`) and in-band `_meta["mcp/www_authenticate"]` step-up challenges. |
| `"pat"`            | Scoped Personal Access Tokens (`pat_…`) stored as SHA-256 hashes in the `mcp` database pack.                                                                                                          |
| `"idp_and_pat"`    | Accepts both OAuth 2.1 tokens (Claude, ChatGPT, Gemini, Cursor, VS Code) and scoped PATs (xAI/Grok API, CI scripts, headless agents) on the same `/mcp` endpoint.                                     |
| `"bearer"`         | Delegates bearer token verification to your own `BearerVerifier` implementation via `ServerBuilder::bearer_verifier(...)`.                                                                            |
| `"none"`           | Allows unauthenticated access.                                                                                                                                                                        |

Whenever you enable PATs (`"pat"` or `"idp_and_pat"`), register the `leptoskit_mcp` schema pack alongside `leptoskit_auth` and `leptoskit_idp` and attach your database:

```rust
leptoskit::db::packs!(leptoskit_auth, leptoskit_idp, leptoskit_mcp);
```

Your next migration creates `personal_access_tokens` with row-level security scoped to `SignedIn`. Plaintext `pat_…` secrets are returned once at creation time, hashed with SHA-256, verified in constant time, and capped at 3,650 days expiry. First-party user sessions manage PATs via `GET`/`POST /mcp-tokens` and `DELETE /mcp-tokens/{id}`; OAuth tokens and PATs themselves cannot mint or revoke tokens.

### Check tokens with another service

When people already sign in to AI apps through another authorization server, such as an existing backend, set `auth = "bearer"` and give the server a `BearerVerifier` that asks that service about each token. The verifier can attach what it learned to the caller, and every tool, resource, and prompt handler reads it back:

```rust
use std::future::Future;
use std::pin::Pin;

use leptoskit::mcp::{self, BearerVerifier, Caller, McpError};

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
	) -> Pin<Box<dyn Future<Output = mcp::Result<Caller>> + Send + 'a>> {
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

Flat OAuth scopes are hard for end users to reason about. `mcp::levels!` declares cumulative permission tiers—where each tier implies every tier below it—and sets a safe `#[default_cap = ...]` that preselects a lower tier on the consent screen even when an AI client requests full access:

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

`mcp::levels!` implements both `leptoskit_rpc::Scopes` and `AccessLevels`, so the exact same enum works on `#[api(scope = BudgetLevel::Read)]`, `#[mcp::tool(scope = BudgetLevel::Write)]`, your OAuth consent screen, and PAT creation.

When `scope_visibility = "filtered"` (the default), `tools/list`, `resources/list`, and `prompts/list` hide items above the caller's granted tier so models stay focused on what they can actually execute. Setting `scope_visibility = "all"` lists every item and returns an in-band `isError: true` response carrying `_meta["mcp/www_authenticate"]` with OAuth step-up or PAT remediation guidance when a caller lacks a required scope.

## Author one domain guide

Define domain rules, safety instructions, and per-level guidance once in a `Guide`:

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
		.section(
			"Rounding",
			"Never split single-cent remainders across envelopes.",
		)
		.level_instructions(|level: BudgetLevel| match level {
			BudgetLevel::Read => {
				"Inspect envelopes and balances without modifying data."
			}
			BudgetLevel::Propose => {
				"Use `propose_allocation` so changes wait for user approval."
			}
			BudgetLevel::Write => {
				"Destructive operations require explicit confirmation."
			}
		})
}
```

Attaching `.guide(budget_guide())` publishes that single source as:

- Caller-level-aware `instructions` in `initialize` and `server/discover` (with `DEFAULT_PROMPT_INJECTION_GUARD` enabled by default; toggle with `.prompt_injection_guard(bool)`)
- A readable MCP resource (`budget://guide/rules`) and prompt (`budget_onboarding`)
- An `io.modelcontextprotocol/skills` manifest (`skills/list` and `skills/get`, SEP-2640) with `sha256:` content digests
- Generated `SKILL.md` and `GEMINI.md` files inside your provider plugin bundles

## Expose tools, resources, prompts, apps, and events

### Share an RPC operation with app commands and MCP

To offer the same scoped operation to a command generator and an MCP client, annotate the existing Rust function. On a server with RPC and MCP enabled, this query publishes a `notes list` command description and a `list_notes` tool. Both use the same argument schema, doc comment and scope.

```rust
use leptoskit_rpc as rpc;

/// List the caller's notes.
#[rpc::api(agent, scope = "notes:read", group = "notes", verb = "list")]
#[rpc::query]
pub async fn list_notes(cx: &rpc::QueryCx) -> rpc::Result<Vec<String>> {
	load_notes(cx).await
}
```

Use `spec.app_cli_operations()?` on the exported Rust `ApiSpec` to select commands. Each entry pairs the original `function` with its `agent` metadata. Without a group the command is at the root, and the default verb is the RPC name in kebab case. The selector rejects conflicting names and unsupported routes. Existing specs select no commands. The general-purpose `lk rpc generate --target cli` keeps its existing selection rules.

- Set `cli = false` or `mcp = false` in `#[api]` to exclude a surface. An MCP exclusion also applies under `expose = "public"`. Use `#[leptoskit_mcp::tool(name = "search_notes")]` above the annotation to override the MCP name.
- Declare at least one `scope` and repeat it to require all of them. The app's own signed-in web and native sessions can keep calling ordinary operations. RPC guards and row-level policies still apply. Delegated credentials and MCP callers need every scope. Anonymous requests and caller IDs alone grant no access.
- Queries are reads. Mutations and actions are writes. Add `confirm` to require a separate approval for a write. A `destructive` write always needs a prompt. MCP checks the caller, tool and arguments and refuses older clients that cannot confirm. Confirmed writes stay out of the app CLI unless you set `cli = true`.

#### Approve an exact CLI write in the browser

To let someone delete a note from their terminal, enable browser approvals on the RPC server and opt in on the operation. This example uses a web session for review and an OAuth token issued for the app's API for the command.

```rust
/// Delete a note the caller owns.
#[rpc::api(agent, cli = true, scope = "notes:write", destructive, confirm = "Delete this note?")]
#[rpc::mutation]
pub async fn delete_note(cx: &rpc::MutationCx, id: u32) -> rpc::Result<()> {
	delete_owned_note(cx, id).await
}

let rpc = rpc::server::Server::new(db).identify(auth.clone()).cli_approvals();
let app = axum::Router::new()
	.merge(rpc.router())
	.merge(auth.router())
	.merge(idp.router())
	.layer(auth.layer())
	.layer(idp.layer());
```

1. Send a JSON `POST /rpc/delete_note` with `{"id":42}`, `Content-Type: application/json` and the bearer token. The server checks the caller, guards, scopes and argument types. It returns HTTP `428` with `{"code":"approval_required","approval_id":"…","approval_path":"/rpc/-/approvals/…","expires_in":300}`. The write has not run.
2. Open the returned path on the app's own origin in a browser signed in to the same account. Keep the bearer token in the terminal. Review the client, operation and exact arguments, then choose **Approve once**. Opening the page alone does nothing.
3. Repeat the original JSON request with the same grant and `LeptosKit-Approval: <approval_id>`. The server rechecks access and consumes the approval before executing. A changed request, an unapproved or expired ID, or a second use returns `403`. Start a fresh request if you need a new approval.

The review page requires a first-party session. The command needs a stable, account-backed grant. A machine token, a command flag or a session alone cannot approve and execute the write. Without `.cli_approvals()`, confirmed CLI writes are refused. MCP keeps its own confirmation flow.

The review path follows your configured RPC prefix. Approvals last five minutes from the initial request and live in memory on one server. Route all three steps to that instance. Restarting it clears pending approvals. Each server holds up to 1,024 requests and accepts up to 16 KiB of serialized arguments per review.

For a custom `Identify`, use `Identity::with_app_session` only after verifying a live first-party session. Use `with_agent_grant` for verified user grants or `with_agent_scopes` for scoped credentials without review support. Set `with_caller` to the verified session or grant identifier. Never copy identity or scope claims from unverified headers.

### Bridge existing `#[api]` / `#[rpc::*]` operations

Stack `#[mcp::tool]` **above** `#[api]` or `#[rpc::*]` to expose an existing RPC operation without duplicating business logic. Every MCP invocation flows through your normal RPC pipeline (`Via::Mcp`)—preserving database row-level security, guards, rate limits, and idempotency keys:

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

Default annotations are derived automatically from RPC operation kinds (`Query` → `read_only = true, idempotent = true`; `Mutation` → `idempotent = true`; `Action` → `open_world = true`). Place `#[mcp::hidden]` above `#[api]` to exclude an operation under `expose = "scoped"` or `"public"`.

### Complete `#[mcp::tool]` attribute reference

| Option                                                  | Effect                                                                                                                                                    |
| ------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `name = "..."`, `title = "..."`, `description = "..."`  | Overrides wire name, display title, or description. Doc comment `# Arguments` (`- arg: desc`) populates parameter JSON Schema descriptions automatically. |
| `read_only`, `destructive`, `idempotent`, `open_world`  | Sets MCP tool annotation hints (`= true` / `= false` or bare flag).                                                                                       |
| `confirm = "Message with {arg}"`                        | Triggers stateless MRTR confirmation on `2026-07-28` and defaults `destructive = true`.                                                                   |
| `ui = "ui://..."`                                       | Links an MCP App widget (`_meta.ui.resourceUri`).                                                                                                         |
| `task`                                                  | Executes asynchronously via MCP Tasks (`SEP-2663`).                                                                                                       |
| `scope = "..."` or `scope = MyLevel::Variant`           | Repeatable scope requirement.                                                                                                                             |
| `cache_secs = 60`                                       | Advertises client result cache TTL (`cache_ttl_ms`).                                                                                                      |
| `review_class = "read" \| "write" \| "sensitive_write"` | Overrides derived review classification for `TOOLS.md`.                                                                                                   |
| `crate = "leptoskit::mcp"`                              | Overrides generated crate path when not depending on `leptoskit_mcp` directly.                                                                            |

Standard `#[deprecated]` attributes on tool functions are automatically forwarded into tool metadata.

### Standalone tools, confirmations, and MCP Tasks

Write MCP-only tools, URI-template resources, and typed prompts directly with `#[mcp::tool]`, `#[mcp::resource]`, and `#[mcp::prompt]`:

```rust
use leptoskit::mcp::{
	CallToolResult, PromptCx, PromptMessages, ResourceContent, ResourceCx,
	ToolCx,
};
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
pub async fn clear_envelope(
	_cx: &ToolCx,
	envelope: String,
) -> leptoskit::mcp::Result<CallToolResult> {
	Ok(CallToolResult::structured(json!({ "cleared": envelope })))
}

/// Imports a large bank statement asynchronously as an MCP Task.
///
/// # Arguments
///
/// * `rows` - Number of statement rows to import.
#[leptoskit::mcp::tool(task = true, scope = BudgetLevel::Write)]
pub async fn import_statement(
	_cx: &ToolCx,
	rows: u32,
) -> leptoskit::mcp::Result<CallToolResult> {
	Ok(CallToolResult::structured(json!({ "importedRows": rows })))
}

#[leptoskit::mcp::resource(
	uri = "budget://envelopes/{name}",
	mime_type = "text/markdown",
	scope = BudgetLevel::Read
)]
pub async fn read_envelope(
	_cx: &ResourceCx,
	name: String,
) -> leptoskit::mcp::Result<ResourceContent> {
	Ok(ResourceContent::markdown(format!("# Envelope: {name}\n")))
}

#[leptoskit::mcp::prompt(name = "monthly_review", scope = BudgetLevel::Read)]
pub async fn monthly_review(
	_cx: &PromptCx,
	month: Option<String>,
) -> leptoskit::mcp::Result<PromptMessages> {
	let target = month.unwrap_or_else(|| "this month".to_owned());
	Ok(PromptMessages::user(format!(
		"Summarize spending for {target} and suggest adjustments."
	)))
}
```

- **Stateless confirmations & form elicitations (`2026-07-28` MRTR):** `confirm = "…"` (or `cx.confirm(prompt_id, message)?` / `cx.elicit::<Form>(prompt_id, message, schema)?`) pauses on round-trip 1 with `resultType: "input_required"` and an HMAC-SHA256-sealed continuation token bound to caller identity, tool name, canonical argument SHA-256, and expiry (default 5 minutes).
- **Important security note for older protocol clients:** On clients negotiating protocol versions older than `2026-07-28`, `confirm = "…"` and `cx.confirm(…)` pass through without pausing (older clients rely on `destructiveHint`). Always protect destructive tools with an elevated `mcp::levels!` scope so older clients still require explicit higher-tier OAuth consent. By contrast, `cx.elicit::<T>(…)` always pauses with `InputRequired`.
- **Multi-replica deployments:** The default `ElicitationSealer::ephemeral()` uses a random per-process key and `InMemoryTaskBackend` stores task state in process memory. In multi-replica production, call `.elicitation_secret(secret)` (from your secrets store) and provide a persistent `.task_backend(...)` or delegate long work to `#[rpc::job]`.
- **Dynamic runtime registration:** Register programmatic items on `ServerBuilder` with `.tool(DynamicTool::new(…))`, `.resource(DynamicResource::new(…))`, `.prompt(DynamicPrompt::new(…))`, `.app(McpApp::…)` (or `.collect_inventory(false)` for isolated test servers). A `DynamicTool`'s handler only runs with arguments that fit its input schema: types, required and additional properties, `enum` and `const` values, numeric ranges, and lengths. Check anything else the schema says, such as `pattern`, `format`, or `anyOf`, in the handler.
- **Arguments a tool can't use:** The agent gets a tool error that names the problem, such as ``Invalid arguments: `amount` must be of type number, not string.``, and can correct its call. Return `McpError::invalid_params(…)` from a handler to answer the same way.

### Interactive MCP Apps

MCP Apps are the `io.modelcontextprotocol/ui` extension. Attach an interactive widget to any tool with `#[mcp::app(uri = "ui://…")]` (URIs must begin with `ui://`) and link it via `ui = "ui://…"`. Hosts supporting MCP Apps render the sandboxed iframe with matching theme tokens and strict Content Security Policy declarations, while text-only clients receive normal `content` and `structuredContent`:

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

Set `events = true` under `[mcp]` (off by default) to publish typed `#[mcp::event]` broadcasts over authenticated caller-scoped SSE (`GET /mcp/events`) and Standard Webhooks HMAC-SHA256 subscriptions (`subscriptions/create`, `subscriptions/list`, `subscriptions/delete`):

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

## Mount the server, test in process, or run over `stdio`

Compose `server.router()`, `server.layer()`, and `idp.layer()` on your Axum router, and call `export_manifest_if_requested()` before opening sockets so `lk mcp spec` and `lk mcp plugin generate` can inspect your compiled tools cleanly:

```rust
use leptoskit::mcp::Server;
use leptoskit_config::LeptoskitConfig;

pub fn build_mcp_server(
	config: &LeptoskitConfig,
	rpc: &leptoskit::rpc::server::Server,
	idp: &leptoskit::idp::Idp,
	elicitation_secret: &[u8],
) -> leptoskit::mcp::Result<Server> {
	Server::from_rpc(rpc)
		.from_config(config)?
		.idp(idp)
		.levels::<BudgetLevel>()
		.guide(budget_guide())
		.elicitation_secret(elicitation_secret)
		.build()
}
```

On startup:

```rust
let mcp = build_mcp_server(&config, &rpc, &idp, &secret)?;
mcp.export_manifest_if_requested();

let app = axum::Router::new()
	.merge(mcp.router())
	.merge(idp.router())
	.layer(idp.layer())
	.layer(mcp.layer());
```

For local desktop or CLI tools without HTTP, run `mcp.serve_stdio(Caller::anonymous()).await` (or pass a scoped `Caller`).

### Testing your MCP server in process

Use `leptoskit::mcp::testing::TestClient` in integration tests to exercise tool discovery, scope filtering, MRTR confirmations, resources, prompts, and skills without binding a port:

```rust
use leptoskit::mcp::testing::TestClient;

let client = TestClient::new(mcp).as_caller(caller);
let tools = client.list_tools().await?;
let result = client.call_tool("list_envelopes", serde_json::json!({})).await?;
```

### Hardening built in

Every Streamable HTTP endpoint enforces:

- **Strict browser `Origin` allowlist (`403 Forbidden`):** non-browser CLIs and desktop apps without an `Origin` header are allowed; browser requests must match `[auth].origin` or `[mcp].allowed_origins`.
- **Pre-auth body cap (`413 Payload Too Large`):** defaults to 1 MiB (`[mcp].max_body_bytes`), enforced before token verification.
- **Per-caller sliding-window rate limit (`429 Too Many Requests`):** defaults to 120 requests/minute (`[mcp].rate_limit_per_minute`), keyed per isolated grant or PAT so one misbehaving agent cannot starve another.
- **Secret-free audit trail:** every request emits an `AuditEvent` (method, target, client ID, grant ID, auth kind, level, duration, outcome, W3C `traceparent` — never bearer tokens, arguments, or outputs) to your `AuditSink` (default `LogAuditSink`).

## Best practices

<!-- {=mcpAppBestPractices} -->

1. **Default to least privilege:** Keep `expose = "annotated"` and `scope_visibility = "filtered"` in `[mcp]`, define cumulative scopes with `mcp::levels!`, and set `#[default_cap = ...]` to a safe non-destructive tier. Never ship `expose = "public"` (`lk mcp doctor --release` blocks it).
2. **Attribute order & crate path:** Always place `#[mcp::tool]` and `#[mcp::hidden]` **above** `#[api]` or `#[rpc::*]`. If your crate depends only on `leptoskit = { features = ["mcp", ...] }` without a direct `leptoskit_mcp` dependency, pass `crate = "leptoskit::mcp"` on each proc-macro attribute (or add `leptoskit_mcp` directly).
3. **Never rely on confirmation alone for older clients:** A declarative `confirm = "..."` and `cx.confirm(...)` trigger stateless MRTR confirmations on MCP `2026-07-28`, but pass through on older protocol versions (`< 2026-07-28`) that lack MRTR elicitation. Put destructive operations in a higher `mcp::levels!` scope so older clients still require explicit higher-tier OAuth consent.
4. **Configure shared secrets & durable tasks for multi-replica production:** The default `ElicitationSealer::ephemeral()` uses a random per-process key and `InMemoryTaskBackend` stores task state in process memory. In multi-replica deployments, pass a shared `.elicitation_secret(...)` from your secrets vault and back long-running work with a persistent `TaskBackend` or `#[rpc::job]`.
5. **Single source of truth for agent instructions:** Define workflows, safety rules, and per-level instructions once in `mcp::Guide` (keeping `.prompt_injection_guard(true)` enabled). That single guide feeds `initialize`/`server/discover` `instructions`, `prompts/get`, `resources/read`, `skills/list` + `skills/get` (SEP-2640), and generated provider plugin files (`SKILL.md`, `GEMINI.md`).
6. **Prevent provider plugin drift in CI:** Call `server.export_manifest_if_requested()` before binding your HTTP listener, then gate CI on `lk mcp plugin generate --check` and `lk mcp doctor --release --from <spec.json>`.
7. **Scoped PAT hygiene:** When using `auth = "pat"` or `"idp_and_pat"`, register the `leptoskit_mcp` schema pack (`leptoskit::db::packs!(leptoskit_auth, leptoskit_idp, leptoskit_mcp)`), scope PATs to the minimum required `AccessLevels` tier, and attach an `AuditSink` (which is guaranteed secret-free and payload-free).

<!-- {/mcpAppBestPractices} -->

## Add in-app connection and consent screens

`leptoskit::mcp_ui` provides drop-in cross-platform builder screens so people can connect AI assistants, review active OAuth grants and PATs in one list, mint/revoke scoped tokens, and downgrade permissions during OAuth consent:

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
				.on_copy(|text| {
					// Wire to leptoskit_plugin_clipboard or browser clipboard
					let _ = text;
				})
				.on_open_url(|url| {
					// Wire to leptoskit_plugin_linking (handles cursor:// and vscode: deeplinks)
					let _ = url;
				})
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

`ProviderCardRegistry` ships with cards for Claude & Claude Code, ChatGPT & Codex, Google Gemini & Gemini CLI, Grok & xAI API, Meta Muse & Muse Code, Cursor, and VS Code. Pass `.on_open_url(...)` so custom-scheme editor deeplinks (`cursor://`, `vscode:`) launch cleanly on desktop and web hosts. Use `.add(...)`, `.hide(...)`, and `.order(...)` to customize cards without modifying LeptosKit.

## Generate provider plugins and verify with the CLI

Once your app compiles, the `lk mcp` CLI inspects your compiled manifest, generates portable plugin bundles, audits production readiness, and installs local client configs:

```bash
# Export the compiled MCP manifest JSON (set LEPTOSKIT_MCP_EXPORT_TIMEOUT_SECS for large builds)
lk mcp spec --out mcp-spec.json

# List all access levels, tools, review classes, scopes, resources, and prompts
lk mcp list --from mcp-spec.json

# List available built-in and custom provider plugin generators
lk mcp plugin list

# Generate portable plugins for configured providers under integrations/<app>/
lk mcp plugin generate --from mcp-spec.json

# Verify checked-in generated plugins match your current code (fails on drift in CI)
lk mcp plugin generate --from mcp-spec.json --check

# Audit [mcp], [auth.idp], HTTPS origin, non-public exposure, provider settings, and plugin drift
lk mcp doctor --release --from mcp-spec.json

# Install your endpoint into a local client config (use --local for repo config, --dry-run to preview)
lk mcp install cursor --url https://budget.example.com/mcp
lk mcp install claude --url https://budget.example.com/mcp --local --dry-run

# Smoke-test any MCP tool over Streamable HTTP (reads LEPTOSKIT_MCP_TOKEN if --token is omitted)
lk mcp call list_envelopes --url https://budget.example.com/mcp --token "$MCP_TOKEN" --args '{}'
```

### Extend with custom providers

Built-in generators cover `claude`, `claude-desktop` (deterministic `.mcpb` ZIP archive), `chatgpt`, `gemini`, `grok`, `muse`, `cursor`, `vscode`, `registry` (Official MCP Registry `server.json`), and `generic`. Configure metadata and add future or internal providers under `[mcp.plugins]` in `leptoskit.toml`:

```toml
[mcp.plugins]
out = "integrations"
marketplace = true
homepage = "https://budget.example.com"
repository = "https://github.com/example/my-budget"
license = "MIT"
providers = ["all"]

[mcp.plugins.custom.acme]
name = "Acme Assistant"
template = "plugin-templates/acme/acme-mcp.json"
manifest_path = "acme/acme-mcp.json"

[mcp.plugins.custom.acme.options]
vendor = "Acme Assistant"
```

Custom providers support three modes: a declarative JSON manifest with `[mcp.plugins.custom.<id>.options]`, a `template` file supporting `{{id}}`, `{{name}}`, `{{slug}}`, `{{title}}`, `{{version}}`, `{{description}}`, `{{endpoint}}`, `{{origin}}`, `{{homepage}}`, `{{repository}}`, `{{license}}`, `{{tools_json}}`, `{{manifest_json}}`, and `{{option.<key>}}`, or an external `command = [...]` that reads manifest JSON on stdin and emits generated files on stdout. For Rust-side codegen extensions, implement `ProviderPlugin` and register it on `ProviderRegistry` in `leptoskit_mcp_codegen`.

## Platform notes

| Platform                             | What works                                                                                                                                                                                    | Specific differences or limits                                                                                                                                               |
| ------------------------------------ | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **Server (Linux, macOS, Windows)**   | Full Streamable HTTP `/mcp`, `stdio`, OAuth 2.1 + PATs, MRTR elicitations, MCP Tasks, MCP Apps, opt-in Events/SSE, and CLI codegen/doctor.                                                    | Run behind HTTPS for remote AI clients (ChatGPT, Claude Web, Gemini, Grok). Loopback `http://127.0.0.1:3000/mcp` and `stdio` work for local desktop/CLI clients.             |
| **Web**                              | `ConnectAi`, `ConnectedAiApps`, `PersonalAccessTokens`, and downgradeable `Consent` screens render as DOM elements talking to `/.well-known/mcp-connect.json`, `/mcp-tokens`, and `/oauth/*`. | Pass `on_open_url` and `on_copy` on `ConnectAi`; browser security may prompt before opening `cursor://` or `vscode:` URLs, and copyable setup steps always remain available. |
| **macOS, Windows, Linux (native)**   | All `leptoskit::mcp_ui` and `Consent` screens render as native widgets (AppKit, Win32, GTK 4).                                                                                                | Pass `on_copy` and `on_open_url` callbacks on `ConnectAi` wired to `leptoskit_plugin_clipboard` and `leptoskit_plugin_linking` to launch local editors directly.             |
| **iOS and Android**                  | All `leptoskit::mcp_ui` and `Consent` screens render as native mobile controls (UIKit, Android views).                                                                                        | Desktop IDE deeplinks (`cursor://`, `vscode:`) do not open desktop editors on phones; users copy the endpoint URL or connect mobile/cloud AI apps through OAuth.             |
| **Terminal**                         | `ConnectAi`, `ConnectedAiApps`, `PersonalAccessTokens`, and `Consent` render in TUI layouts, and `lk mcp` CLI commands run directly.                                                          | Protocol deeplinks cannot launch GUI editors in headless terminals; use `lk mcp install` or copy the endpoint URL instead.                                                   |
| **HarmonyOS (experimental)**         | Shared `mcp_ui` screens use standard built-in widgets (`View`, `Text`, `Button`, `Radio`, `TextInput`).                                                                                       | Device-side OAuth redirect handoff and clipboard integration have not yet been validated on HarmonyOS hardware.                                                              |
| **Wear OS / watchOS (experimental)** | Not targeted for MCP settings or OAuth consent flows.                                                                                                                                         | Direct users to manage AI connections and Personal Access Tokens from your phone, desktop, or web app.                                                                       |

See the complete working reference example in [`examples/mcp_budget`](https://github.com/leptoskit/leptoskit/tree/main/examples/mcp_budget) (and [Examples](../examples.md)).

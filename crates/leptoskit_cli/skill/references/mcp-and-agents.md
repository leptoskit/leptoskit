# MCP Integration & AI Agents

leptoskit supports AI agents at three complementary layers:

1. **App MCP servers (`leptoskit::mcp`):** expose your application's own tools, resources, prompts, interactive MCP Apps (`ui://`), long-running Tasks, and opt-in Events to Claude, ChatGPT, Cursor, VS Code, Gemini CLI, Codex, and custom MCP clients over Streamable HTTP (`2026-07-28`) or stdio.
2. **Developer CLI MCP server (`lk mcp serve` / `lk mcp http`):** lets coding agents inspect live DevTools trees, reactive graphs, flight-recorder traces, simulators/devices, and LeptosKit Cloud deployments.
3. **Runtime generative UI (`leptoskit_agent_ui`):** safely renders Markdown interfaces written by an LLM at runtime—components, charts, math formulas, interactive controls, and typed actions—directly into native and web leptoskit builders.

## 1. Building an App MCP Server (`leptoskit::mcp`)

Enable `[mcp]` (and recommended `[auth.idp]` OAuth 2.1 settings) in `leptoskit.toml`:

```bash
lk mcp enable
```

```toml
[mcp]
enabled = true
path = "/mcp"
expose = "annotated" # never ship "public"
scope_visibility = "filtered" # hide tools above the caller's granted level
auth = "idp_and_pat" # "idp", "pat", "idp_and_pat", "bearer", or "none" (dev only)
```

### Defining access levels, guide & tools

```rust
use leptoskit::mcp;

mcp::levels! {
	#[default_cap = Write]
	pub enum AccessLevel {
		/// Read-only access to budgets and transactions.
		Read = "mcp:read",
		/// Create and update transactions.
		Write = "mcp:write",
		/// Destructive actions such as deleting budgets or bulk exports.
		Admin = "mcp:admin",
	}
}

#[mcp::tool(
	crate = "leptoskit::mcp",
	destructive = true,
	scope = AccessLevel::Admin,
	confirm = "Delete budget `{id}` and all its entries?"
)]
#[rpc::mutation]
pub async fn delete_budget(_cx: &rpc::MutationCx, id: String) -> rpc::Result<bool> {
	// ...
}
```

Mount the server on Axum and export its manifest when `LEPTOSKIT_MCP_SPEC_OUT` is set (so `lk mcp spec`, `lk mcp doctor`, and `lk mcp plugin generate` stay in lockstep with your compiled Rust code):

```rust
let mcp_server = mcp::Server::builder()
	.levels::<AccessLevel>()
	.guide(
		mcp::Guide::new("budget-guide")
			.title("Budget Assistant")
			.description("Manage team budgets safely.")
			.prompt_injection_guard(true)
			.static_rules("Inspect balances before proposing changes.")
			.level_instructions(|level: AccessLevel| match level {
				AccessLevel::Read => "Read-only access; do not modify data.",
				AccessLevel::Write => "Confirm changes before writing.",
				AccessLevel::Admin => "Verify budget IDs before deleting.",
			}),
	)
	.elicitation_secret(shared_secret_bytes) // required for multi-replica production
	.build()?;

mcp_server.export_manifest_if_requested();
let router = axum::Router::new().merge(mcp_server.into_axum_router());
```

### Best practices for App MCP servers

<!-- {=mcpAppBestPractices} -->

1. **Default to least privilege:** Keep `expose = "annotated"` and `scope_visibility = "filtered"` in `[mcp]`, define cumulative scopes with `mcp::levels!`, and set `#[default_cap = ...]` to a safe non-destructive tier. Never ship `expose = "public"` (`lk mcp doctor --release` blocks it).
2. **Attribute order & crate path:** Always place `#[mcp::tool]` and `#[mcp::hidden]` **above** `#[api]` or `#[rpc::*]`. If your crate depends only on `leptoskit = { features = ["mcp", ...] }` without a direct `leptoskit_mcp` dependency, pass `crate = "leptoskit::mcp"` on each proc-macro attribute (or add `leptoskit_mcp` directly).
3. **Never rely on confirmation alone for older clients:** A declarative `confirm = "..."` and `cx.confirm(...)` trigger stateless MRTR confirmations on MCP `2026-07-28`, but pass through on older protocol versions (`< 2026-07-28`) that lack MRTR elicitation. Put destructive operations in a higher `mcp::levels!` scope so older clients still require explicit higher-tier OAuth consent.
4. **Configure shared secrets & durable tasks for multi-replica production:** The default `ElicitationSealer::ephemeral()` uses a random per-process key and `InMemoryTaskBackend` stores task state in process memory. In multi-replica deployments, pass a shared `.elicitation_secret(...)` from your secrets vault and back long-running work with a persistent `TaskBackend` or `#[rpc::job]`.
5. **Single source of truth for agent instructions:** Define workflows, safety rules, and per-level instructions once in `mcp::Guide` (keeping `.prompt_injection_guard(true)` enabled). That single guide feeds `initialize`/`server/discover` `instructions`, `prompts/get`, `resources/read`, `skills/list` + `skills/get` (SEP-2640), and generated provider plugin files (`SKILL.md`, `GEMINI.md`).
6. **Prevent provider plugin drift in CI:** Call `server.export_manifest_if_requested()` before binding your HTTP listener, then gate CI on `lk mcp plugin generate --check` and `lk mcp doctor --release --from <spec.json>`.
7. **Scoped PAT hygiene:** When using `auth = "pat"` or `"idp_and_pat"`, register the `leptoskit_mcp` schema pack (`leptoskit::db::packs!(leptoskit_auth, leptoskit_idp, leptoskit_mcp)`), scope PATs to the minimum required `AccessLevels` tier, and attach an `AuditSink` (which is guaranteed secret-free and payload-free).

<!-- {/mcpAppBestPractices} -->

### Connection, consent & token UI (`leptoskit_mcp_ui`)

Use the built-in builder components (`leptoskit::mcp_ui` with feature `mcp-ui`) to let end users connect their AI clients, approve OAuth/scope consent, and mint or revoke scoped PATs:

- `ConnectAi::new()`: renders one-click connect buttons (`cursor://`, `vscode:`, Claude/ChatGPT setup, custom `ProviderCard`s, copyable endpoint). Always pass `.on_open_url(|url| ...)` on native/custom hosts so custom client URI schemes invoke your opener instead of being stripped as unsafe web `href`s.
- `ConnectedAiApps::new()`: displays unified OAuth + PAT connected assistants with revocation controls.
- `PersonalAccessTokens::new()`: mints, lists, and revokes scoped PATs (displaying the raw token once on creation).
- `leptoskit::auth_ui::Consent::new(request).access_levels(consent_access_levels::<AccessLevel>())`: renders downgradeable hierarchical `AccessLevels` radio options preselected at `#[default_cap]`.

### External bearer verification & MCP Apps views

- **Delegate token checks to another service (`auth = "bearer"`):** implement `BearerVerifier`, attach upstream context with `Caller::with_extension(...)` (never logged or included in `Debug`/audit records), read it back via `cx.caller().extension::<T>()`, return `McpError::Unauthorized` for refused tokens (`401 invalid_token`) or another error for outages (`503 Retry-After`), and point challenges at external metadata via `.resource_metadata_url(...)`.
- **Render `leptoskit_agent_ui` inside MCP Apps hosts (`mcp-agent-ui` feature):** register `AgentUiViews::new(AgentUi::new)` via `.agent_ui(&views)` and mark a tool with `.ui(views.uri())` returning `views.result(&source, &inputs, fallback_text)`. The server renders interactive HTML cards (metrics, charts, sliders, `action="ask"` buttons) for Claude, ChatGPT, Gemini, and Grok with no WebAssembly required, and falls back to plain text on hosts without MCP Apps.

### App MCP CLI workflow (`lk mcp`)

```bash
lk mcp list                                 # inspect compiled tools, levels, confirmations
lk mcp spec --out mcp-spec.json             # export compiled MCP manifest
lk mcp doctor --release --from mcp-spec.json # fail CI on unsafe config or plugin drift
lk mcp plugin generate --check              # generate/verify Claude/Cursor/VS Code/Gemini/Codex plugins, .mcpb, TOOLS.md, server.json
lk mcp install --client cursor              # install server into a local AI client config
lk mcp call <tool> --args '{"id":"1"}'      # test a live Streamable HTTP (2026-07-28) tool call
```

See `examples/mcp_budget` for a complete end-to-end reference implementation.

## 2. Developer CLI MCP Server (`lk mcp serve` / `lk mcp http`)

Start the CLI's built-in MCP server for coding agents:

- `lk mcp serve` — stdio transport (standard for Claude Code, Cursor, VS Code, Codex, Gemini CLI)
- `lk mcp http` — authenticated loopback HTTP POST (`127.0.0.1:7331`, bearer token in `$XDG_CONFIG_HOME/leptoskit/mcp-http.token` with `0o600` permissions)

### Device tools

`list_devices`, `snapshot`, `control`, `screenshot`, and `read_logs` read and control any app on a simulator, emulator, phone, desktop, or website. [device-control.md](device-control.md) has the steps and examples.

### Local DevTools & reactive-graph tools

<!-- {=mcpDevtoolsTools} -->

| Tool                     | What it inspects or controls                                                                 |
| ------------------------ | -------------------------------------------------------------------------------------------- |
| `devtools_sessions`      | Lists connected web, desktop, mobile, and terminal sessions with platform and build metadata |
| `inspect_tree`           | Returns the live component & element hierarchy with IDs, roles, and bounds                   |
| `inspect_node`           | Inspects one element's props, text, ARIA attributes, layout box, and handlers                |
| `explain_styles`         | Explains every computed Tailwind utility and resolved style value on a node                  |
| `query_cache`            | Lists cached `leptoskit_query` entries, staleness, inflight status, and last error           |
| `navigate`               | Navigates a running app to a route path                                                      |
| `highlight`              | Highlights a node visually in the live window or browser tab                                 |
| `set_state`              | Updates an inspectable signal or state slot during debugging                                 |
| `runtime_errors`         | Returns captured panics, hydration mismatches, and uncaught runtime errors                   |
| `performance`            | Reads frame timings, layout/diff durations, and render counters                              |
| `inspect_reactive_graph` | Dumps live reactive signals, memos, effects, owners, and dependency edges                    |
| `why_rendered`           | Explains the exact causal signal/transaction chain that triggered a component render         |
| `flight_recorder`        | Reads zero-PII production/dev reactive + DOM commit breadcrumbs with source locations        |

<!-- {/mcpDevtoolsTools} -->

### Offline `.lktrace` crash replay tools

<!-- {=mcpTraceTools} -->

| Tool            | CLI equivalent                           | What it does                                                                                                                |
| --------------- | ---------------------------------------- | --------------------------------------------------------------------------------------------------------------------------- |
| `trace_list`    | `lk debug traces`                        | Lists recorded `.lktrace` crash and session files with target, timestamp, and error summary                                 |
| `trace_show`    | `lk debug trace show <trace>`            | Shows trace metadata, outcome, observation counts, and trailing inputs in plain words                                       |
| `trace_replay`  | `lk debug replay <trace>`                | Deterministically replays a sealed `.lktrace` against a Wasm guest and reports `Reproduced`, `Diverged`, or `NotReproduced` |
| `trace_inspect` | `lk debug replay <trace> --until <step>` | Replays up to before a tape step and prints the committed element tree at that moment                                       |

<!-- {/mcpTraceTools} -->

### Crashes the app reported

Needs `leptoskit dev` running in the project, or the analytics service's URL and token in the environment.

<!-- {=mcpCrashTools} -->

| Tool      | CLI equivalent                       | What it does                                                                                                                            |
| --------- | ------------------------------------ | --------------------------------------------------------------------------------------------------------------------------------------- |
| `crashes` | `lk crashes`, `lk crashes show <id>` | Reads the crashes the app's analytics service collected: where each was, its stack, its versions, and how many visits met it. Read-only |

<!-- {/mcpCrashTools} -->

### Guided reviews (`lk review`)

A guided review puts a person in the app you changed, before and after, while you lead. Run `lk review` in the project in the background (it keeps running), or `lk review --pr <number>` for a pull request, and give the person the link it prints. When they can't reach this computer, `--share` prints a link that opens anywhere. It needs `lk cloud login`, or a relay of your own in `LEPTOSKIT_RELAY` and `LEPTOSKIT_RELAY_TOKEN`. Whoever has that link can use the app, so give it only to the person who asked. On a pull request, or anywhere others can read, use the address without the key, which the command prints under it: people sign in to LeptosKit Cloud there, and it opens for you and whoever may deploy the project. `lk review --pr <number> --comment` puts that address on the pull request, with a code to scan. Do that for a pull request that changes what people see, when the person wants to follow along. Then:

<!-- {=mcpReviewTools} -->

| Tool            | CLI equivalent                              | What it does                                                                                                               |
| --------------- | ------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------- |
| `review_plan`   | `lk review plan <file>`                     | Writes the tour the reviewer follows, or replaces it                                                                       |
| `review_status` | `lk review status`                          | Says where the review stands: both builds, the screen the reviewer is on, what is different there, and what they asked for |
| `review_wait`   | `lk review wait --after <entry>`            | Waits until the reviewer comments, marks a step, or gives a verdict, and says what they did                                |
| `review_act`    | `lk review say`, `go`, `show`, and `answer` | Speaks to the reviewer, takes them to a step or a version, or answers a comment                                            |

<!-- {/mcpReviewTools} -->

1. Write the tour with `review_plan`: one stop for each thing a person can see or do differently, with what changed, what to try, the `route` to open, and the elements to `look_at`. End with a stop for what should be the same as before.
2. Call `review_wait` in a loop with the last entry you know. A comment arrives with the element, its screen, and the `file:line` that built it.
3. Fix what they ask for by editing the files. The version after rebuilds, and their open page loads it. Then answer the comment with `done`. Answer without `done` when you have a question.
4. Before you say a change is finished, read "Different on this screen" in `review_status` on each screen you touched, and on one you didn't. Explain or fix anything the tour doesn't mention.

When you open a pull request, put the tour in its description in a code block marked `` ```toml leptoskit-review ``, and `lk review --pr <number>` follows it.

### Verification & safety audit tools

<!-- {=mcpVerifyTools} -->

| Tool                       | CLI equivalent                  | What it does                                                                                                                                                      |
| -------------------------- | ------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `verify_live_site`         | `lk verify live <origin>`       | Verifies a live origin end-to-end (DSSE policy, RFC 6962 transparency proofs, live asset SHA-256/SRI, HTML CSP/SRI, capabilities, signed HTTP receipts)           |
| `verify_deployment_policy` | `lk verify deployment`          | Authenticates a signed DSSE `deployment.json` against pinned Ed25519 public keys and returns the `VerificationMachine` report                                     |
| `audit_project_safety`     | `lk verify audit [path]`        | Runs `AuditMachine` over a local repository to detect `Cargo.lock` tracking contradictions, 6 anti-obfuscation violations, `build.rs` scripts, and `unsafe` usage |
| `verify_receipt`           | `lk verify live --receipt-path` | Verifies an RFC 9530 `Content-Digest` + RFC 9421 Ed25519 signed HTTP response receipt through `ReceiptMachine`                                                    |
| `verify_trust_score`       | `lk verify score [path]`        | Computes a deterministic 0–100 Trust Score across 4 pillars with anti-gaming caps, remote `trust-score.json` inflation detection, and prioritized upgrade steps   |

<!-- {/mcpVerifyTools} -->

### LeptosKit Cloud & database tools

<!-- {=mcpCloudTools} -->

| Tool                                  | What it does                                                                           |
| ------------------------------------- | -------------------------------------------------------------------------------------- |
| `cloud_estimate`                      | Estimates monthly cost from `[cloud]` in `leptoskit.toml` without deploying            |
| `cloud_deploy`                        | Archives source and triggers a rolling deployment to LeptosKit Cloud                   |
| `cloud_status`                        | Reads environment state, readiness, live URL, and replica health                       |
| `cloud_logs`                          | Fetches recent runtime logs for an environment                                         |
| `cloud_secrets_list`                  | Lists secret **names** only (never reveals secret values)                              |
| `cloud_test_status`                   | Reads an environment's Test & Seeding MCP policy, limits, and endpoint URL (read-only) |
| `cloud_invite_redeem`                 | Redeems an operator invite code for invite-only clouds                                 |
| `cloud_env_wake`                      | Wakes a hibernated preview or scale-to-zero environment                                |
| `cloud_billing_status`                | Checks current plan, usage metering, and payment status                                |
| `cloud_billing_solana_prepare`        | Builds an unsigned Solana Subscriptions transaction for wallet approval                |
| `cloud_billing_solana_verify`         | Verifies a signed Solana billing transaction on-chain                                  |
| `cloud_billing_solana_cancel_prepare` | Builds an unsigned Solana subscription cancellation transaction                        |
| `cloud_billing_solana_resume_prepare` | Builds an unsigned Solana subscription resume transaction                              |
| `db_check`                            | Validates Rust database schemas and migration drift before deploying                   |

<!-- {/mcpCloudTools} -->

### MCP security invariants

<!-- {=mcpCloudSecurityRules} -->

- **No secret exfiltration:** `cloud_secrets_list` returns key names only; secret values are never exposed over MCP.
- **No private keys:** Solana billing tools return unsigned transactions for an external wallet to sign — private keys never touch the CLI or MCP server.
- **Explicit URLs only:** Cloud tools never follow untrusted redirects or accept arbitrary override URLs outside configured `api_url` / `rpc_url` endpoints.
- **Authenticated HTTP transport:** `lk mcp http` binds to loopback (`127.0.0.1:7331` by default), requires a `0o600` bearer token from `$XDG_CONFIG_HOME/leptoskit/mcp-http.token` (or `~/.config/leptoskit/mcp-http.token`), enforces `application/json`, validates `Host`, and rejects browser `Origin` / `Sec-Fetch-Site` headers.

<!-- {/mcpCloudSecurityRules} -->

## 3. Runtime Generative UI (`leptoskit_agent_ui`)

When your app lets an LLM compose live interfaces at runtime, stream Markdown through `leptoskit_agent_ui` instead of injecting untrusted HTML:

- Parses Markdown with typed component fences (cards, metrics, tables, charts, math formulas, interactive form controls, and named action buttons) into standard leptoskit `Element` trees that render natively on every platform and on the web.
- Styles every generated element with your app's semantic theme colour roles (`primary`, `surface`, `muted`, `danger`, etc.) so agent-generated UI always matches light/dark mode and brand tokens.
- Action buttons emit structured, allowlisted action payloads back to your Rust handler—an agent can never execute arbitrary code or trigger unapproved navigation.
- Declare what buttons may send with `AgentUi::action(ActionSpec::new(name, summary).field(Prop::…))`: the reference teaches the agent each action, undeclared ones are refused, a button waits disabled until its value fits, and `ActionSpec::check` checks the value again on the server.
- Before showing a document someone saved or shared, read it with `ui.inspect(source)`: its actions, data, functions, links, every word, and every problem, including in branches that are not showing.
- Compose for the installed app version: send `ui.capabilities().to_string()` with the request and use `server_ui.narrowed(&capabilities)` for the reference and checks.
- Let the user edit with `NumberField`, `DateField`, `Select`, `Checklist`, and `EditList` bound to `<Var>`s, then send the result with one `<Button action="…" value={{…}}>`. The document changes nothing by itself.

## 4. Cloud Test & Seeding MCP (`#[mcp::fixture]` & `TestHarness`)

LeptosKit Cloud exposes a dedicated per-environment Streamable HTTP MCP (`2026-07-28`) endpoint at `/api/{org}/{project}/{env}/test-mcp` for UAT, bug reproduction, historical data seeding, and bounded production canary checks.

### Authoring seeding fixtures in Rust

Define async fixture functions with `#[mcp::fixture]` (or `#[leptoskit::mcp::fixture(crate = "leptoskit::mcp", ...)]` when depending only on `leptoskit`):

- **Attributes:** `name = "..."`, `title = "..."`, `canary = true` (default `false` — non-production only), and `environments = ["staging", "preview"]` (naming `"production"` without `canary = true` is a compile-time error).
- **`FixtureCx` helpers:**
  - `cx.require_synthetic(account_id).await?` — always call before writing domain data for an `account_id` (refuses real accounts).
  - `cx.create_user(CreateTestAccountRequest { email: ..., name: ..., roles: ..., run_id: ..., tag: ..., ttl_minutes: ... }).await?` — creates a synthetic account in `auth.test_accounts`.
  - `cx.backdate_days(n)` / `cx.backdate_hours(n)` + `leptoskit_db::Id::at(ts)` (or `cx.id_at(ts)`) — constructs backdated UUIDv7 primary keys for historical time-series / pagination fixtures.
  - `cx.insert_row(row).await?` / `cx.insert_rows(rows).await?` — inserts full `#[table]` structs with explicit `Id`s (use `on_delete = cascade` referencing `auth.accounts` so cleanup deletes all seeded rows automatically).
  - `cx.as_synthetic(account_id).await?` — returns an RLS-enforced database handle scoped strictly to that synthetic user.
  - `cx.run_id()` — returns the run identifier for the current test session.

```rust
use leptoskit_auth::Account;
use leptoskit_db::{Id, Timestamp, table};
use leptoskit_mcp::{CreateTestAccountRequest, FixtureCx, McpError, TestHarness};
use serde::{Deserialize, Serialize};

#[table(name = "notes", index(owner_id))]
pub struct Note {
	pub id: Id<Self>,
	#[db(on_delete = cascade)]
	pub owner_id: Id<Account>,
	pub title: String,
	pub recorded_at: Timestamp,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct SeedOut {
	pub count: u32,
}

/// Seeds `days` days of backdated records for a synthetic account (non-production only).
#[leptoskit_mcp::fixture(title = "Seed historical notes")]
pub async fn seed_historical_notes(
	cx: &FixtureCx,
	account_id: Id<Account>,
	days: u32,
) -> leptoskit_mcp::Result<SeedOut> {
	cx.require_synthetic(account_id).await?;
	let mut rows = Vec::new();
	for offset in (0..days).rev() {
		let ts = cx.backdate_days(i64::from(offset));
		rows.push(Note {
			id: Id::at(ts),
			owner_id: account_id,
			title: format!("day -{offset}"),
			recorded_at: ts,
		});
	}
	cx.insert_rows(rows).await?;
	Ok(SeedOut { count: days })
}

#[derive(Debug, Serialize, Deserialize)]
pub struct CanaryOut {
	pub account_id: Id<Account>,
	pub email: String,
}

/// Safe canary fixture allowed on production when `[cloud.test_mcp.production] allow_canary = true`.
#[leptoskit_mcp::fixture(canary = true, title = "Canary smoke check")]
pub async fn canary_check(cx: &FixtureCx) -> leptoskit_mcp::Result<CanaryOut> {
	// `CreateTestAccountRequest` implements `Default` and is re-exported by `leptoskit_mcp`
	// (and `leptoskit_auth`). `cx.create_user(...)` returns `CreatedTestAccount` (`created.account`).
	let created = cx
		.create_user(CreateTestAccountRequest {
			tag: Some("canary".to_owned()),
			..CreateTestAccountRequest::default()
		})
		.await?;
	Ok(CanaryOut {
		account_id: created.account.account_id,
		email: created.account.email,
	})
}
```

Mount `TestHarness` alongside `Auth` and `RpcServer`:

```rust
let harness = TestHarness::builder(auth.clone())
	.rpc(rpc.clone())
	.on_cleanup_run(|cx, run_id| async move {
		// Optional custom cleanup for non-cascading tables or external stubs
		Ok(())
	})
	.build()?;

let router = axum::Router::new()
	.merge(rpc.router())
	.merge(auth.router())
	.merge(harness.router())
	.layer(auth.layer());
```

### Driving UAT via the Test MCP endpoint

Connect over Streamable HTTP MCP `2026-07-28` (`POST {cloud_origin}/api/{org}/{project}/{env}/test-mcp`, `Authorization: Bearer $LEPTOSKIT_CLOUD_TEST_TOKEN`, `Content-Type: application/json`, `Accept: application/json`):

1. Send `initialize` (`protocolVersion: "2026-07-28"`), then read `resources/read` for `test://guide` and call `tools/list` (or `test_policy`) to discover active limits, allowed domains, and `fixture_*` tools.
2. Pick a unique `run_id` (e.g. `"uat-20261223-1"`) and pass it to every creation/seeding call.
3. Call `test_create_user` with an allowed synthetic domain (`*.invalid` / `*.example`) and your `run_id`.
4. Call `fixture_<name>` to seed historical or multi-tenant test data for that `account_id`.
5. Verify behavior via `test_call_rpc` (runs under real RLS as `account_id`), `test_sign_in_user` (`mode: "link" | "bearer" | "both"` for browser or API login), and `test_inbox` (reads intercepted verification emails/OTPs).
6. **Always clean up:** call `test_cleanup_run` with `{ "run_id": "..." }` and confirm `test_list_users` returns empty for your run. Real customer accounts are strictly invisible and always refused (`403 not_synthetic_account`, surfaced over MCP as `isError: true` with `test_refused: not_synthetic_account`).

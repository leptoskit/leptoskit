# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.6.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.6.0) (2027-01-02)

### Features

#### MCP tools check their arguments, and `server` builds less

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1966](https://github.com/leptoskit/leptoskit/pull/1966) · _Closed issues:_ [#1431](https://github.com/leptoskit/leptoskit/issues/1431), [#1433](https://github.com/leptoskit/leptoskit/issues/1433)

**Arguments are checked before a `DynamicTool` runs.** Its handler used to get whatever the agent sent, whatever its input schema said. Now the types, required and additional properties, `enum` and `const` values, numeric ranges, and lengths are checked first, before anyone is asked to confirm the call. `pattern`, `format`, `anyOf`, and other keywords are still for the handler to check.

**Agents can read what was wrong.** Arguments a tool can't use now come back as a tool error, such as ``Invalid arguments: `amount` must be of type number, not string.``, as the MCP specification asks since `2025-11-25` ([SEP-1303](https://modelcontextprotocol.io/seps/1303-input-validation-errors-as-tool-execution-errors)). This also covers `#[mcp::tool]` functions and handlers that return `McpError::InvalidParams`, which used to answer with JSON-RPC error `-32602`. That code remains for a malformed `tools/call` and an unknown tool.

**The `server` feature no longer builds the identity provider.** An MCP server with `auth = "bearer"` or `"none"` and no database leaves out `leptoskit_idp` and the HTTP and TLS clients behind it: 174 crates instead of 237. They build with `sqlite` or `postgres`, which are the features that use them. `Caller::rpc_identity` needs one of the two as well.

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-27)

### Features

- **Sign in to app CLIs with a device code or scoped token.** Generated CLIs can register a public device client, request additional scopes, keep separate sign-ins per profile and use an app-specific token for automation. App servers can opt into scoped personal access tokens on HTTP RPC routes with `leptoskit_mcp::pat::authorize_rpc`. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1497](https://github.com/leptoskit/leptoskit/pull/1497)

#### Per-environment Test & Seeding MCP for LeptosKit Cloud

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1612](https://github.com/leptoskit/leptoskit/pull/1612)

LeptosKit Cloud deployments now provide a dedicated, per-environment Streamable HTTP MCP (`2026-07-28`) endpoint (`/api/{org}/{project}/{env}/test-mcp`) so AI agents and QA teams can create synthetic test users, sign in via one-time browser links or short-lived bearer tokens, read intercepted verification emails, seed backdated historical data with typed `#[mcp::fixture]` handlers, call app RPCs under real row-level security, and clean up entire test runs—while strictly isolating real customer accounts and keeping production locked behind a three-key defense.

- **`leptoskit_db`:** Added `Id::at(Timestamp)` for backdated UUIDv7 primary keys and `insert_row` / `insert_rows` for seeding rows with explicit IDs.
- **`leptoskit_config`:** Added `[cloud.test_mcp]`, `[cloud.test_mcp.production]`, and non-production `[cloud.environments.<name>].test_mcp` configuration with updated JSON schemas.
- **`leptoskit_auth`:** Added `auth.test_accounts` synthetic-user tracking, `Purpose::TestSignIn` one-time sign-in links (`/auth/test-sign-in`), in-memory `TestInterceptMailer` / `TestMailbox` isolation, fail-closed `TestEnvironmentKind` detection from `LEPTOSKIT_ENVIRONMENT_KIND`, and `/auth/test/*` platform endpoints that refuse real accounts (`403 not_synthetic_account`).
- **`leptoskit_mcp` & `leptoskit_mcp_macros`:** Added `#[mcp::fixture(canary = ..., environments = [...])]`, `FixtureCx` (`create_user`, `require_synthetic`, `backdate_days`/`backdate_hours`, `id_at`, `insert_row`/`insert_rows`, `as_synthetic`), and `TestHarness` (`/_leptoskit/test/*`).
- **`leptoskit_cloud`, `leptoskit_cli` & `leptoskit_cloud_app`:** Added `LEPTOSKIT_ENVIRONMENT_KIND` release injection, environment-bound `test_data` / `test_canary` API tokens, per-environment `EnvironmentTestPolicy` (`Disabled`, `Enabled`, time-boxed `Window`, bounded `Canary`) requiring Owner/Admin fresh-MFA on `Production`, the Streamable HTTP Test MCP server, `lk cloud test {status, enable, disable, token create, mcp-config}`, read-only `cloud_test_status` in `lk mcp`, and the Console UI Test & Seeding MCP card.

- **Share scoped RPC operations with app commands and MCP.** Use `#[api(agent, scope = "notes:read", group = "notes", verb = "list")]` to publish a command description and an MCP tool from one Rust operation. `ApiSpec::app_cli_operations()` selects explicit commands and rejects ambiguous or unsafe exports. Delegated calls require verified scopes on the server. Writes with confirmation default to MCP only. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1495](https://github.com/leptoskit/leptoskit/pull/1495)

### Fixes

#### Give agent interfaces a grammar the server understands

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1534](https://github.com/leptoskit/leptoskit/pull/1534)

An app can now declare the actions a document's buttons may send, check a document before showing it, and compose for the app version the user has installed. Nothing an existing app calls has changed.

- `AgentUi::action(ActionSpec)` declares an action and the fields it takes. The reference teaches the agent each one, a button that names anything else is refused, and a button whose value does not fit yet waits disabled. `ActionSpec::check` checks the value again on a server.
- `AgentUi::inspect` reads a whole document without rendering it, hidden branches included: the actions, data, functions, links, and words it uses, and what is wrong with it.
- `AgentUi::capabilities` is a short text an app sends its server. `AgentUi::narrowed` limits the server's reference and checks to it. `AgentUi::grammar` returns the reference as data.
- New components: `Each`, `Item`, `Tabs` with `Tab`, `Details`, `Badge`, `Gauge`, `Sparkline`, `Heatmap`, `Select`, `DateField`, `Checklist`, and `EditList`, which edits a number beside every name and sends only what changed.
- `Chart` draws `rows`, stacks its series with `stacked`, and compares them with a `target`. `Stat` takes a `trend`, `NumberField` takes `min`, `max`, and `format`, `TextField` takes `max`, and `DataTable` takes `dates`.
- Formulas take records, `{from: account, amount: 20}`, and gain `take`, `where`, `find`, `sort_by`, `totals`, `keys`, `values`, `date`, and `days_between`. `date` writes a whole date, a month, or only the day, for a chart of a month's days.
- Reading a field of `null` gives `null`, `<Show>` evaluates its content only while its condition holds, and `date` takes a list, so a document copes with data that has no rows yet. `sum`, `avg`, `min`, and `max` leave `null` out, and nothing is above or below it.
- `AgentUi::currency` fixes the currency every amount shows in, `AgentUi::finish` restyles what a built-in component draws, `AgentUi::pickers` uses the platform's own picker for `Select`, and `Prop` takes `one_of`, `range`, `whole`, and `max_chars`.
- A button's label works out the formulas in it, `Move {money(amount)}`, and follows them. `Component::label` gives an app's own component the same.
- A long name under a chart is cut to its bar's width instead of running into the next one.
- Month names under a narrow chart are written under every second or third bar instead of being cut to a letter or two.
- A bar below zero has its value written above the line, and a row below zero has a colour of its own. A chart with a `target` leaves out the values its line would cross.
- `Heatmap` ranks its squares, so one large day no longer leaves the rest alike, and `<Row equal>` gives its items one height as well as one width.
- `<Each wrap>` inside a `<Row>` wraps instead of running off a phone's edge, and a pie of percentages writes each one once.
- A `Stat` whose `delta` is zero shows it quietly, without an arrow.
- A long sentence with a formula or a link in it wraps inside its card, and a `NumberField` for money starts as `4.50`.
- A document that grows when the user presses something now stays within `Limits::max_nodes` too.
- `Text` tags in a `<Row>`, one to a line, are the row's items, so a heading written that way stands above its column. A `class` such as `flex-1` also holds for a component that follows a variable.
- A `DataTable` gives a column with long words more of the width and sets amounts to the right, `Progress` and `Gauge` write a share once as `42%`, and an input inside a `Card` has a line around it.
- `AgentUiViews` draws the new inputs in MCP Apps hosts.

- **Review app commands in a signed-in browser.** Shared queries and ordinary writes keep working for the app's own authenticated sessions. Delegated calls still require the declared scopes. Set `cli = true` on a confirmed write and enable `Server::cli_approvals()` to let the grant owner review its exact arguments in a browser. Each approval expires after five minutes and works once. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1500](https://github.com/leptoskit/leptoskit/pull/1500)

## [0.5.1](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.1) (2026-12-14)

### Changed

- **No package-specific changes were recorded; `leptoskit_mcp` was updated to 0.5.1 as part of group `release`.**

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-12)

### Features

#### Add leptoskit_mcp server, macros, levels, and PATs

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1368](https://github.com/leptoskit/leptoskit/pull/1368)

Adds first-class Model Context Protocol (MCP) support behind the `leptoskit/mcp` feature:

- **Owned MCP `2026-07-28` + stateless legacy protocol layer**: Zero-`unsafe` wire model aligned with `modelcontextprotocol/rust-sdk` (`rmcp-v3.12.1`) supporting `server/discover`, `resultType: "complete"`, `Mcp-Method`/`Mcp-Name` header validation (`-32020`), version negotiation (`-32022`), legacy stateless `initialize` (`2025-11-25`, `2025-06-18`, `2025-03-26`, `2024-11-05`), per-tool `securitySchemes`, in-band `_meta["mcp/www_authenticate"]` step-up challenges, W3C `traceparent`/`tracestate`/`baggage`, and `io.modelcontextprotocol/skills` (SEP-2640) with `sha256:` digests.
- **Ergonomic macros & dynamic registration**: `#[mcp::tool]` (both as a decorator above `#[api]` / `#[rpc::*]` operations and for standalone async functions), `#[mcp::hidden]`, `#[mcp::resource]` (static & `{param}` URI templates), `#[mcp::prompt]`, plus programmatic `DynamicTool`, `DynamicResource`, `DynamicPrompt`, and `BearerVerifier` traits.
- **Hierarchical access levels (`mcp::levels!`)**: Cumulative access tiers with optional consent `#[default_cap = ...]` that automatically implement `leptoskit_rpc::Scopes`.
- **Single-source-of-truth `mcp::Guide`**: Publishes one rule set as level-aware server instructions (with built-in prompt-injection guard), an MCP prompt, an MCP resource, and a SEP-2640 skill manifest.
- **Dual authentication & hardening**: Integrates `leptoskit_idp` OAuth 2.1 alongside the new `mcp` database schema pack for scoped SHA-256 Personal Access Tokens (`pat_...`, `/mcp-tokens` management endpoints, and `Server::layer()` for dual OAuth + PAT composition with `IdpLayer`), pre-auth `1 MiB` body caps (`413`), strict browser `Origin` allowlists (`403`), per-caller rate limiting (`429`), secret-free `AuditSink`, `/.well-known/openai-apps-challenge`, `/.well-known/mcp-connect.json`, `stdio` transport, `spec::export_if_requested`, and `testing::TestClient`.

#### Add MCP MRTR confirmations, Tasks, Apps, and Events

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1379](https://github.com/leptoskit/leptoskit/pull/1379)

Add MCP `2026-07-28` interactive and asynchronous extensions to `leptoskit_mcp`:

- Stateless HMAC-SHA256-sealed Multi-Round-Trip (MRTR) confirmations (`confirm = "..."`, `ToolCx::confirm`) and structured form elicitations (`ToolCx::elicit`) with cross-replica verification and legacy fallback.
- MCP Tasks (`io.modelcontextprotocol/tasks`, SEP-2663) with extensible `TaskBackend`, `InMemoryTaskBackend`, abort-on-cancel, and strict per-caller tenant isolation.
- MCP Apps (`io.modelcontextprotocol/ui`, SEP-1865) via `#[mcp::app]` and `McpApp::sandboxed_widget` (`text/html;profile=mcp-app`, CSP metadata, `hostContext` CSS variables, `postMessage` bridge, and non-UI fallback).
- Opt-in MCP Events (`[mcp].events = true`) with `#[mcp::event]`, `EventHub`, Standard Webhooks HMAC-SHA256 signing/verification, `subscriptions/*` RPCs, and authenticated caller-scoped SSE (`GET <path>/events`).

#### Add leptoskit_mcp_ui screens and Consent access levels

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1376](https://github.com/leptoskit/leptoskit/pull/1376)

Add drop-in MCP UI components (`leptoskit_mcp_ui`, exposed via `leptoskit/mcp-ui`) and downgradeable access-level consent pickers (`Consent::access_levels` in `leptoskit_auth_ui`):

- `ConnectAi` with extensible `ProviderCardRegistry` (Claude, Claude Desktop, ChatGPT/Codex, Gemini, Grok/xAI, Meta Muse, Cursor & VS Code deeplinks, plus custom provider registration/hiding/reordering).
- `ConnectedAiApps` unified screen for OAuth 2.1 connected AI assistants and Personal Access Tokens with access-level badges and instant Disconnect / Revoke.
- `PersonalAccessTokens` creation sheet with `default_cap` preselection, expiry presets, one-time secret reveal, and revocation.
- Typed `leptoskit_mcp::ConnectMetadata` shared between `/.well-known/mcp-connect.json` and client UIs.

#### Show agent interfaces inside AI chat apps

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1430](https://github.com/leptoskit/leptoskit/pull/1430)

An agent connected over MCP can now show the person the same interfaces it writes in your app: figures, charts, and sliders that explore a what-if, drawn inside the conversation by any MCP Apps host.

- `leptoskit_mcp`'s new `agent-ui` feature (`mcp-agent-ui` in `leptoskit`) adds `AgentUiViews`. `ServerBuilder::agent_ui` registers its widget and render tool, `.ui(views.uri())` links a tool to it, and `AgentUiViews::result` builds the tool's result. The server renders the document to HTML, because these hosts do not run WebAssembly, and the widget asks it to render again when the person changes an input. Buttons with `action="ask"` send their value to the conversation. The HTML travels in the result's `_meta`, which hosts keep out of the model's context, and problems in the document go back to the agent in the result's text.
- The widget completes the MCP Apps handshake (`ui/initialize`, then `ui/notifications/initialized`), follows the host's light or dark theme and its colour variables, and reports its height with `ui/notifications/size-changed`.
- `DynamicTool::visibility(ToolVisibility::App)` sends `_meta.ui.visibility: ["app"]`, so hosts keep a tool that only a widget calls out of the model's list.
- `format="money"` no longer assumes dollars: `<Stat>`, `<Chart>`, `<Slider>`, `<Stepper>`, `<Progress>` and `<DataTable>` take a `symbol` prop, such as `symbol="£"`, so a chart of pounds says so on its axis.
- `AgentUi::set_input` sets an input variable as a control would, and `Value::to_json` writes a value as JSON.
- Controls in agent documents name what they change in `data-agent-bind`, `data-agent-set`, `data-agent-to`, `data-agent-action`, and `data-agent-value`, which `Element::data` adds to server-rendered HTML. Native backends and the wasm client leave them out.

#### Verify MCP tokens with another service

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1429](https://github.com/leptoskit/leptoskit/pull/1429)

A server whose tokens come from another authorization server (`auth = "bearer"`) can now pass what its `BearerVerifier` learned to the handlers that serve the call:

- `Caller::with_extension` and `Caller::extension::<T>()` keep typed values next to the caller, such as the upstream user id or the bearer a tool forwards to the service that owns the data. They never appear in `Debug` output, audit records, or equality checks.
- A refused token now gets `WWW-Authenticate: Bearer error="invalid_token", …` (RFC 6750), so clients refresh it or sign in again, while a missing token keeps the plain challenge.
- A verifier that fails with anything other than `McpError::Unauthorized`, such as an unreachable authorization server, answers `503` with `Retry-After: 5` instead of `401`, so clients keep a token that may still be good.
- `ServerBuilder::resource_metadata_url` points `401` challenges and step-up errors at protected resource metadata that another service publishes.
- `McpAuthMode`, `McpExpose` and `McpScopeVisibility` are re-exported from `leptoskit_mcp`, so a server built in code needs no direct `leptoskit_config` dependency.

- **Add MCP app-author guide and mcp_budget reference example.** Add the public MCP guide (`docs/src/guide/43-mcp.md`) and end-to-end reference example (`examples/mcp_budget`) demonstrating hierarchical access levels, single-source guides, stateless MRTR confirmations, MCP Tasks, MCP Apps, opt-in Events, builder-style connection and downgradeable consent UI, and zero-drift generated multi-provider plugin bundles. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1382](https://github.com/leptoskit/leptoskit/pull/1382)

#### Debounce PAT writes, custom prefix, and router_for<S>

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1460](https://github.com/leptoskit/leptoskit/pull/1460)

`PatService::verify` now debounces `personal_access_tokens.last_used_at` updates to at most once per minute (`LAST_USED_PRECISION`), matching `leptoskit_auth::sessions::SEEN_PRECISION` and eliminating a database write on every read-only MCP call.

`PatService` now supports configurable token prefixes via `PatService::with_prefix`, `PatService::prefix`, and `ServerBuilder::pat_prefix`, with `McpLayer` and `resolve_caller` matching the configured prefix instead of hardcoding `pat_`.

`Server::router_for<S>()` returns an `axum::Router<S>` (matching `leptoskit_idp::Idp::router<S>`) so MCP routes merge directly into routers with custom application state while keeping `Server::router() -> Router` backwards-compatible.

### Fixes

#### Match the 2026-07-28 MCP result shape

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1429](https://github.com/leptoskit/leptoskit/pull/1429)

Clients that speak MCP `2026-07-28` now get the fields the specification requires:

- `server/discover` lists `supportedVersions` (was `supportedProtocolVersions`) and names the server under `_meta["io.modelcontextprotocol/serverInfo"]` instead of a top-level `serverInfo`.
- Every result carries `resultType` (`"complete"` unless a tool asked for input or started a task) and the server's identity in `_meta`.
- `server/discover`, `tools/list`, `prompts/list`, `resources/list`, `resources/read` and `resources/templates/list` always carry `cacheScope` and `ttlMs`. Without a lifetime set on the resource, `ttlMs` is `0`, so clients refetch.
- Reading an unknown resource answers `-32602` (invalid params) instead of `-32002`.

Clients on `2025-*` and `2024-11-05` see the same replies as before.

# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-19)

### Changed

- **No package-specific changes were recorded; `leptoskit_mcp` was updated to 0.5.2 as part of group `release`.**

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

# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.5.3](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.3) (2026-12-27)

### Changed

- **No package-specific changes were recorded; `leptoskit_idp` was updated to 0.5.3 as part of group `release`.**

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-26)

### Features

#### Share a review through LeptosKit Cloud

_Owner:_ Ifiok Jr. · _Introduced in:_ [c913f67](https://github.com/leptoskit/leptoskit/commit/c913f67da55242aa58a843c24c4ef4a518a26e71)

`lk review --share` needs no relay of your own any more. Sign in, and the review gets a link that opens anywhere:

```sh
lk cloud login
lk review --share
```

`LEPTOSKIT_RELAY` and `LEPTOSKIT_RELAY_TOKEN` still name another relay, which goes first.

`leptoskit-cloud-control relay` serves the addresses, at the origin `LEPTOSKIT_CLOUD_RELAY` names. It has no database and no secret: it checks the tickets that the new operation `share_review` gives a signed-in computer with the control plane's published keys. An API token needs the `deploy` scope for one. `leptoskit-cloud-platform` generates the relay beside the control plane, and an update of the cluster brings it.

`leptoskit_idp::verify_jwt` checks a token of a named type against a document of published keys, for a service that only has those.

## [0.5.1](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.1) (2026-12-14)

### Changed

- **No package-specific changes were recorded; `leptoskit_idp` was updated to 0.5.1 as part of group `release`.**

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-12)

### Features

#### Cloud reaches an app's users through its own auth

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1366](https://github.com/leptoskit/leptoskit/pull/1366)

Each release LeptosKit Cloud makes now sets `LEPTOSKIT_PLATFORM_ISSUER` (the cloud's issuer), `LEPTOSKIT_PLATFORM_AUDIENCE` (the environment's ID) and `LEPTOSKIT_PLATFORM_NAME` ("LeptosKit Cloud"), so an app built with `leptoskit`'s `auth-platform` feature trusts the cloud on its `/auth/operator` routes.

The control plane serves `/api/<organization>/<project>/<environment>/operator/…` (`leptoskit_cloud::users::operator_routes`), which `leptoskit_auth_ui`'s operator screens take as their `.routes(…)`. It passes each call on to the environment's own `/auth/operator` routes with a token it signs for that environment, that one operation and the person, which lasts two minutes and works once. Before that it checks the person's role with four new permissions: `view_users` and `manage_users` for owners, admins and developers, and `manage_production_users` and `delete_users` for owners and admins. A change needs a sign-in or step-up within the last five minutes, and signing in as someone in production needs a reason (`ImpersonationReason`). The audit log keeps each change, by account or organization ID, and nothing the app answers is stored. Its own refusals are `leptoskit_auth` error responses: `not_shipped`, `platform_unavailable`, `app_unavailable`, `reason_required` and `invalid_reason`.

`Idp::sign_jwt` signs claims of the app's own with the provider's current ES256 key, the one its JWKS publishes.

#### Drop external Leptos stack in favor of owned runtime

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1220](https://github.com/leptoskit/leptoskit/pull/1220)

Completes the migration of the entire `leptoskit` workspace, CLI templates, examples, and docs off the external upstream Leptos stack (`leptos`, `leptos_axum`, `leptos_meta`, `leptos_router`, `tachys`, `reactive_graph`, `reactive_stores`, `hydration_context`, `any_spawner`, `typed-builder`, `server_fn`):

- **Owned Web & Reactive Core (`leptoskit_web`, `leptoskit_reactive`, `leptoskit`):** Removes the `leptos` feature and `leptos`/`leptos_axum`/`leptos_meta`/`leptos_router` re-exports from `leptoskit`, wiring `web`, `csr`, `hydrate`, `islands`, `ssr`, and `server` directly to `leptoskit_web` and `leptoskit_axum`. Removes the legacy `leptos-bridge` compatibility layer from `leptoskit_reactive` and moves web rendering out of `leptoskit_native` into `leptoskit_web`.
- **Owned Server Functions & Data (`leptoskit_rpc`, `leptoskit_rpc_macros`, `leptoskit_query`, `leptoskit_router`, `leptoskit_auth`, `leptoskit_idp`):** Provides owned `#[server]`, `ServerFn`, `ServerFnError`, HTTP codecs, `ArcAsyncDerived`, `Action`, and `SuspenseContext` with zero dependency on external `leptos` or `any_spawner`.
- **Owned HTML Tooling & UI (`leptoskit_docs`, `leptoskit_db`, `leptoskit_admin*`, `leptoskit_deploy_console`, `leptoskit_cli`):** Ports the docs generator, database studio, admin console, deploy console, project scaffolds (`leptoskit new` / `generate auth`), examples, and benchmarks onto `leptoskit_web` and `leptoskit_reactive`.

#### A CLI can ask for a recent sign-in

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1384](https://github.com/leptoskit/leptoskit/pull/1384)

A device that signs in with the device flow can now ask for a recent sign-in, as an app can at `/oauth/authorize`, so a CLI can do what needs one.

- `POST /oauth/device_authorization` takes `max_age`, in seconds. Approving with an older proof answers `step_up_required`, or `reauthenticate` for someone with no second factor, until the person confirms it's them; any proof given after the device asked counts, so `max_age=0` asks for a new one every time. The tokens' `auth_time` is when the person last proved who they are, a step-up included. `Idp::authorize_device` takes the `max_age`, and the device codes table gains a column for it.
- `leptoskit_auth_ui`'s `DeviceCode` asks the person to confirm it's them, or to sign in again, then approves. `ConfirmItsYou` is the same dialog for an app's own screens.
- `lk cloud login --fresh` asks for one, and LeptosKit Cloud's device page asks the person to confirm it's them before approving it. Changes that need a recent sign-in, such as changing an app's users, then work from the CLI for five minutes.

#### Apps sign in by the URL of their own document

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1235](https://github.com/leptoskit/leptoskit/pull/1235)

With `[auth.idp] client_documents = true`, or `IdpBuilder::client_documents`, an app can send the URL of a metadata document describing it as its `client_id`, as MCP clients such as Claude and VS Code do (Client ID Metadata Documents). Nobody registers it first. The provider fetches the document, checks it, and keeps it as an app of its own, so grants and pairwise subjects carry on. It fetches the document again after its `Cache-Control` says, between five minutes and a day. Discovery says `client_id_metadata_document_supported`. `client_document_hosts` limits which hosts documents may come from.

Such an app is public with PKCE or uses `private_key_jwt`, with keys in `jwks` or at `jwks_uri`. It can't act as itself or introspect tokens, and people always consent to it. A document that can't be fetched or used stops the sign-in on the provider's error page, which says why. The provider fetches only from public addresses, which it resolves itself and then connects to. It follows no redirects, uses no proxy, reads at most 5 KB, and gives up after five seconds. `ClientDocuments::fetch_with` swaps in a fetcher of your own.

`AppInfo.site` carries the document's host to consent, device and connected-app screens. `ConsentRequest.returns_to_device` flags such an app sending people back to their own device, where any app could be listening. The generated consent page shows both, and `leptoskit auth idp client list` marks these apps. The clients table's `client_id` now holds up to 2048 characters, and the new `document_refresh_at` column records when to fetch again. Both need a migration.

#### The admin acts on accounts with the `operate` scope

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1261](https://github.com/leptoskit/leptoskit/pull/1261)

Your own first-party apps may now ask for `operate`, and an access token with it reaches the `/auth/operator/*` routes for the operator it was issued to: search accounts, see one, disable, enable, unlock, reset two-step verification, delete, or sign in as someone. This is how the admin's Users area calls your main site.

- The scope is offered, in discovery and to apps, only while someone can be an operator: a `Roles` hook exists and `[auth] operator_roles` isn't empty.
- Another site's app can't ask for it (`invalid_scope`), and no app gets it acting as itself: operating is something a person does.
- A token without it gets `403` with `WWW-Authenticate: Bearer error="insufficient_scope", scope="operate"`. A changing action still needs the operator's sign-in at the main site to be under five minutes old.
- An app may ask for OpenID Connect's `offline_access` without registering it, and is granted nothing more: every app already gets a refresh token with a person's sign-in. Another leptoskit app that keeps its tokens (`store_tokens`) asks for it, and was refused before.

#### An MCP server is protected by naming it

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1234](https://github.com/leptoskit/leptoskit/pull/1234)

A resource on the app's own site, such as `[auth.idp] resources = ["/mcp"]`, is now guarded by `Idp::layer`. Every path under it takes only an access token for that resource, and the handler runs as the person who consented, with the `AccessToken` in the request's extensions. Anything else is refused with `401` and `WWW-Authenticate: Bearer resource_metadata="…"`.

The layer serves each server's protected resource metadata (RFC 9728) at `/.well-known/oauth-protected-resource` and the server's path. The metadata names the provider as the authorization server and lists the app's scopes, which is how an MCP client finds where to sign in. `Idp::protected_resource_metadata` writes the document for a server on another origin to serve itself. The API's own refusals now name its metadata too. A resource on the app's site must have a path, since the site's root would take in its sign-in pages.

#### Tokens for one server, and OAuth metadata for MCP

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1232](https://github.com/leptoskit/leptoskit/pull/1232)

Sign in with your app now speaks the two standards MCP clients look for first.

- `/.well-known/oauth-authorization-server` (RFC 8414) serves the discovery document beside `/.well-known/openid-configuration`, and the document lists the servers its tokens are for as `protected_resources` (RFC 9728 §4).
- An app may name the server it wants a token for, such as an MCP server, as the `resource` (RFC 8707) at `/oauth/authorize`, `/oauth/par`, `/oauth/device_authorization`, or, acting as itself, `/oauth/token`. The access token's `aud` is then that server, and the code, device code or refresh token keeps it, so it can't be traded for another server's tokens. A server the provider doesn't know is refused with `invalid_target`.

Register the servers with `IdpBuilder::resource` or `[auth.idp] resources`, as a path on the issuer's origin such as `/mcp` or as an `https` URL. `Idp::verify_access_token_for` checks a token for one of them; `verify_access_token` and `#[api]` functions still take only tokens for the provider's audience, while `userinfo` and introspection read any, and introspection reports the token's own `aud`. `AccessToken` gains `audience`, `TokenRequest` and `AuthorizeRequest` gain `resource`, and `Idp::authorize_device` takes the resource as a third argument.

The `idp` tables `authorizations`, `device_codes` and `families` gain a `resource` column, so apps with the `idp` pack need a migration. LeptosKit Cloud's are included.

#### Add MCP config, RPC dispatch seam, and OAuth hardening

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1364](https://github.com/leptoskit/leptoskit/pull/1364)

Prepares the core configuration, authentication, RPC, and identity-provider seams for first-class Model Context Protocol (MCP) support:

- **`leptoskit_config`**: Adds the `[mcp]` configuration table (`path`, `expose = "annotated" | "scoped" | "public"`, `auth`, `scope_visibility`, `allowed_origins`, `max_body_bytes`, `rate_limit_per_minute`, `[mcp.providers]`, and extensible `[mcp.plugins]` with `[mcp.plugins.custom.<id>]` custom provider hooks) plus MCP-ready `[auth.idp]` hardening options (`redirect_schemes`, `trusted_proxy_hops`, `oauth_rate_limits`, `gemini_non_rotating_refresh`).
- **`leptoskit_auth`**: Adds `Delegation::grant_id` and updates `Identify for Auth` so delegated OAuth tokens and machine clients derive isolated RPC caller keys instead of colliding on the nil session ID for rate limits and mutation idempotency receipts.
- **`leptoskit_rpc` & `leptoskit_rpc_macros`**: Adds `Via::Mcp`, exposes `Server::identify_caller`, `Server::dispatch_json`, and `Server::dispatch_json_with_identity` so non-HTTP frontends share full guard, rate-limit, transaction, and receipt semantics, and diagnoses misplaced `#[mcp::...]` attributes placed below `#[rpc::*]`.
- **`leptoskit_idp`**: Populates `Delegation::grant_id` from the token family, auto-registers `[mcp].path` as a protected resource in `Idp::from_config`, adds optional consent scope narrowing (`ConsentDecision::scopes` / `Idp::decide_with_scopes`), supports non-rotating refresh tokens solely for confidential Google Gemini clients (`oauth-redirect*.googleusercontent.com`) while rotating every public and CIMD client, validates SEP-837 `application_type`, allowlists built-in and configurable desktop redirect URI schemes (`cursor`, `vscode`, `vscode-insiders`, `windsurf`, plus `[auth.idp].redirect_schemes`), enforces a pre-auth 64 KiB body cap (`413`) and per-IP OAuth rate limits with `trusted_proxy_hops`, and adds `Idp::prune_unused_dynamic_clients` and `Idp::www_authenticate_challenge`.

### Fixes

#### Taking a scope away now ends the sign-ins waiting on it

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1272](https://github.com/leptoskit/leptoskit/pull/1272)

When an app's developer or registration manager takes scopes away, the app loses them from every connected person straight away, as the portal promises. Codes and device codes issued before the change could still be traded for tokens carrying the removed scopes, and a consent screen or device approval left waiting could put a removed scope back into someone's grant after it had been taken away.

Now the update deletes the app's untraded authorization codes, pending consents, and unpolled device codes that carried a removed scope, so none of them can mint it later. Traded codes stay, so a replayed code still ends the sign-in it started. As a second line of defence, no new refresh-token family carries a scope the app no longer registers or the person no longer grants, and approving a waiting consent or device code refuses scopes the app may no longer ask for.

This matters only where apps can lose scopes: the developer portal and dynamic client registration, both off by default. The cloud control plane doesn't turn either on.

#### Add leptoskit_mcp server, macros, levels, and PATs

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1368](https://github.com/leptoskit/leptoskit/pull/1368)

Adds first-class Model Context Protocol (MCP) support behind the `leptoskit/mcp` feature:

- **Owned MCP `2026-07-28` + stateless legacy protocol layer**: Zero-`unsafe` wire model aligned with `modelcontextprotocol/rust-sdk` (`rmcp-v3.12.1`) supporting `server/discover`, `resultType: "complete"`, `Mcp-Method`/`Mcp-Name` header validation (`-32020`), version negotiation (`-32022`), legacy stateless `initialize` (`2025-11-25`, `2025-06-18`, `2025-03-26`, `2024-11-05`), per-tool `securitySchemes`, in-band `_meta["mcp/www_authenticate"]` step-up challenges, W3C `traceparent`/`tracestate`/`baggage`, and `io.modelcontextprotocol/skills` (SEP-2640) with `sha256:` digests.
- **Ergonomic macros & dynamic registration**: `#[mcp::tool]` (both as a decorator above `#[api]` / `#[rpc::*]` operations and for standalone async functions), `#[mcp::hidden]`, `#[mcp::resource]` (static & `{param}` URI templates), `#[mcp::prompt]`, plus programmatic `DynamicTool`, `DynamicResource`, `DynamicPrompt`, and `BearerVerifier` traits.
- **Hierarchical access levels (`mcp::levels!`)**: Cumulative access tiers with optional consent `#[default_cap = ...]` that automatically implement `leptoskit_rpc::Scopes`.
- **Single-source-of-truth `mcp::Guide`**: Publishes one rule set as level-aware server instructions (with built-in prompt-injection guard), an MCP prompt, an MCP resource, and a SEP-2640 skill manifest.
- **Dual authentication & hardening**: Integrates `leptoskit_idp` OAuth 2.1 alongside the new `mcp` database schema pack for scoped SHA-256 Personal Access Tokens (`pat_...`, `/mcp-tokens` management endpoints, and `Server::layer()` for dual OAuth + PAT composition with `IdpLayer`), pre-auth `1 MiB` body caps (`413`), strict browser `Origin` allowlists (`403`), per-caller rate limiting (`429`), secret-free `AuditSink`, `/.well-known/openai-apps-challenge`, `/.well-known/mcp-connect.json`, `stdio` transport, `spec::export_if_requested`, and `testing::TestClient`.

## [0.4.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.4.0) (2026-12-02)

### Features

#### prompt=login counts any sign-in since it asked

_Owner:_ Ifiok Jr. · _Introduced in:_ [63d5b48](https://github.com/leptoskit/leptoskit/commit/63d5b48962127806cc2c569b9d025c3abd4e9181)

An authorization request with `prompt=login` sends the person to your sign-in page and back with a five-minute `max_age`, so it doesn't ask forever. That five minutes replaced the app's own `max_age`, so an app that asked for one minute could get back a sign-in up to five minutes old, and a session from two minutes before the request came back satisfied without signing in again. With `max_age=0`, or a second step that took longer than the app's `max_age`, the person was sent round again forever.

The way back now carries `login_after`: the moment the person was asked to sign in again, less a few seconds, sealed with the server's keys and bound to every other parameter of the request. Any sign-in at or after it satisfies the request, however long it took, and one from before never does, whatever the `max_age`. A pushed request keeps it in its row, which lives at least as long. A stale sign-in for a plain `max_age` is asked again the same way. The `max_age` the way back carries is still the app's own when it's shorter than five minutes, and a pushed request's way back repeats it, with `login_after`, for your sign-in page to pass on to the provider it signs in with. `AuthorizeRequest` gains the `login_after` field for it; apps never set it, and `/oauth/par` drops one pushed to it.

## [0.3.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.3.0) (2026-11-06)

### Breaking changes

#### leptoskit_idp: an OIDC provider for your app

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #429](https://github.com/leptoskit/leptoskit/pull/429)

`leptoskit_idp` lets other apps sign in with your app: an OAuth 2.1 and OpenID Connect provider built on the app's own database, sessions, and access policies.

It turns the accounts `leptoskit_auth` already manages into an identity provider, without a second user store. Authorization, consent, and token issuance stay in the app.

### Fixes

- **Correct README claims about generated renderers, accessibility, runtime plugin registration, password screens, RPC macros, and interpreter updates.** Share crate summaries with Rust documentation and derive MSRV badges from Cargo through MDT templates, with a documentation drift check. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #515](https://github.com/leptoskit/leptoskit/pull/515)

# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-05)

### Features

#### Drop external Leptos stack in favor of owned runtime

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1220](https://github.com/leptoskit/leptoskit/pull/1220)

Completes the migration of the entire `leptoskit` workspace, CLI templates, examples, and docs off the external upstream Leptos stack (`leptos`, `leptos_axum`, `leptos_meta`, `leptos_router`, `tachys`, `reactive_graph`, `reactive_stores`, `hydration_context`, `any_spawner`, `typed-builder`, `server_fn`):

- **Owned Web & Reactive Core (`leptoskit_web`, `leptoskit_reactive`, `leptoskit`):** Removes the `leptos` feature and `leptos`/`leptos_axum`/`leptos_meta`/`leptos_router` re-exports from `leptoskit`, wiring `web`, `csr`, `hydrate`, `islands`, `ssr`, and `server` directly to `leptoskit_web` and `leptoskit_axum`. Removes the legacy `leptos-bridge` compatibility layer from `leptoskit_reactive` and moves web rendering out of `leptoskit_native` into `leptoskit_web`.
- **Owned Server Functions & Data (`leptoskit_rpc`, `leptoskit_rpc_macros`, `leptoskit_query`, `leptoskit_router`, `leptoskit_auth`, `leptoskit_idp`):** Provides owned `#[server]`, `ServerFn`, `ServerFnError`, HTTP codecs, `ArcAsyncDerived`, `Action`, and `SuspenseContext` with zero dependency on external `leptos` or `any_spawner`.
- **Owned HTML Tooling & UI (`leptoskit_docs`, `leptoskit_db`, `leptoskit_admin*`, `leptoskit_deploy_console`, `leptoskit_cli`):** Ports the docs generator, database studio, admin console, deploy console, project scaffolds (`leptoskit new` / `generate auth`), examples, and benchmarks onto `leptoskit_web` and `leptoskit_reactive`.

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

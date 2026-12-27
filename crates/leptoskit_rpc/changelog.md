# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.5.3](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.3) (2026-12-27)

### Changed

- **No package-specific changes were recorded; `leptoskit_rpc` was updated to 0.5.3 as part of group `release`.**

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-26)

### Features

- **Review app commands in a signed-in browser.** Shared queries and ordinary writes keep working for the app's own authenticated sessions. Delegated calls still require the declared scopes. Set `cli = true` on a confirmed write and enable `Server::cli_approvals()` to let the grant owner review its exact arguments in a browser. Each approval expires after five minutes and works once. _Owner:_ Ifiok Jr. · _Introduced in:_ [8d3250c](https://github.com/leptoskit/leptoskit/commit/8d3250c0f717907b0a725375af7a19a3b463e43c)

#### Show a refused query's answer at once

_Owner:_ Ifiok Jr. · _Introduced in:_ [f85d8c8](https://github.com/leptoskit/leptoskit/commit/f85d8c84dd11e754c15f291ab6b51a66a1f4feb7)

A query that your own server answers with an error, such as "not found" or "you may not see this", now shows it straight away, as the guide says. The browser used to ask three more times over seven seconds first, with the page still loading. A lost connection is still tried again, and so is a gateway's error page.

`QueryScope::with_final_errors` does the same for your own scopes: name the errors that asking again won't change. `Retry::decide` still has the last word where you use it.

- **Roll out HTTP protocol upgrades for older clients.** Use `Server::protocol_support` to advertise a supported range and warn older clients before retiring a generation. Existing `ClientConfig` literals and `client::configure(config)` calls keep working on headerless v1. Once every server supports the new generation, opt in with `client::configure_http_protocol(config, 2)?`. _Owner:_ Ifiok Jr. · _Introduced in:_ [aef2f91](https://github.com/leptoskit/leptoskit/commit/aef2f917bef11b1e06f6a7eaf417a21345c9d29e)
- **Share scoped RPC operations with app commands and MCP.** Use `#[api(agent, scope = "notes:read", group = "notes", verb = "list")]` to publish a command description and an MCP tool from one Rust operation. `ApiSpec::app_cli_operations()` selects explicit commands and rejects ambiguous or unsafe exports. Delegated calls require verified scopes on the server. Writes with confirmation default to MCP only. _Owner:_ Ifiok Jr. · _Introduced in:_ [da6ad95](https://github.com/leptoskit/leptoskit/commit/da6ad95eb1a35f623e9f5ca9a0dc9db33752b72d) · _Last updated in:_ [8d3250c](https://github.com/leptoskit/leptoskit/commit/8d3250c0f717907b0a725375af7a19a3b463e43c)

### Fixes

- **Reconnect new live clients when the server drains.** WebSocket and server-sent event clients now receive the reconnect request even when the server starts draining immediately after welcoming them. _Owner:_ Ifiok Jr. · _Introduced in:_ [26d31f2](https://github.com/leptoskit/leptoskit/commit/26d31f2fc0897a26689ff9f0afb379bb1748676c)

## [0.5.1](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.1) (2026-12-14)

### Changed

- **No package-specific changes were recorded; `leptoskit_rpc` was updated to 0.5.1 as part of group `release`.**

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-12)

### Breaking changes

#### Drop external Leptos stack in favor of owned runtime

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1220](https://github.com/leptoskit/leptoskit/pull/1220)

Completes the migration of the entire `leptoskit` workspace, CLI templates, examples, and docs off the external upstream Leptos stack (`leptos`, `leptos_axum`, `leptos_meta`, `leptos_router`, `tachys`, `reactive_graph`, `reactive_stores`, `hydration_context`, `any_spawner`, `typed-builder`, `server_fn`):

- **Owned Web & Reactive Core (`leptoskit_web`, `leptoskit_reactive`, `leptoskit`):** Removes the `leptos` feature and `leptos`/`leptos_axum`/`leptos_meta`/`leptos_router` re-exports from `leptoskit`, wiring `web`, `csr`, `hydrate`, `islands`, `ssr`, and `server` directly to `leptoskit_web` and `leptoskit_axum`. Removes the legacy `leptos-bridge` compatibility layer from `leptoskit_reactive` and moves web rendering out of `leptoskit_native` into `leptoskit_web`.
- **Owned Server Functions & Data (`leptoskit_rpc`, `leptoskit_rpc_macros`, `leptoskit_query`, `leptoskit_router`, `leptoskit_auth`, `leptoskit_idp`):** Provides owned `#[server]`, `ServerFn`, `ServerFnError`, HTTP codecs, `ArcAsyncDerived`, `Action`, and `SuspenseContext` with zero dependency on external `leptos` or `any_spawner`.
- **Owned HTML Tooling & UI (`leptoskit_docs`, `leptoskit_db`, `leptoskit_admin*`, `leptoskit_deploy_console`, `leptoskit_cli`):** Ports the docs generator, database studio, admin console, deploy console, project scaffolds (`leptoskit new` / `generate auth`), examples, and benchmarks onto `leptoskit_web` and `leptoskit_reactive`.

### Features

#### Add MCP config, RPC dispatch seam, and OAuth hardening

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1364](https://github.com/leptoskit/leptoskit/pull/1364)

Prepares the core configuration, authentication, RPC, and identity-provider seams for first-class Model Context Protocol (MCP) support:

- **`leptoskit_config`**: Adds the `[mcp]` configuration table (`path`, `expose = "annotated" | "scoped" | "public"`, `auth`, `scope_visibility`, `allowed_origins`, `max_body_bytes`, `rate_limit_per_minute`, `[mcp.providers]`, and extensible `[mcp.plugins]` with `[mcp.plugins.custom.<id>]` custom provider hooks) plus MCP-ready `[auth.idp]` hardening options (`redirect_schemes`, `trusted_proxy_hops`, `oauth_rate_limits`, `gemini_non_rotating_refresh`).
- **`leptoskit_auth`**: Adds `Delegation::grant_id` and updates `Identify for Auth` so delegated OAuth tokens and machine clients derive isolated RPC caller keys instead of colliding on the nil session ID for rate limits and mutation idempotency receipts.
- **`leptoskit_rpc` & `leptoskit_rpc_macros`**: Adds `Via::Mcp`, exposes `Server::identify_caller`, `Server::dispatch_json`, and `Server::dispatch_json_with_identity` so non-HTTP frontends share full guard, rate-limit, transaction, and receipt semantics, and diagnoses misplaced `#[mcp::...]` attributes placed below `#[rpc::*]`.
- **`leptoskit_idp`**: Populates `Delegation::grant_id` from the token family, auto-registers `[mcp].path` as a protected resource in `Idp::from_config`, adds optional consent scope narrowing (`ConsentDecision::scopes` / `Idp::decide_with_scopes`), supports non-rotating refresh tokens solely for confidential Google Gemini clients (`oauth-redirect*.googleusercontent.com`) while rotating every public and CIMD client, validates SEP-837 `application_type`, allowlists built-in and configurable desktop redirect URI schemes (`cursor`, `vscode`, `vscode-insiders`, `windsurf`, plus `[auth.idp].redirect_schemes`), enforces a pre-auth 64 KiB body cap (`413`) and per-IP OAuth rate limits with `trusted_proxy_hops`, and adds `Idp::prune_unused_dynamic_clients` and `Idp::www_authenticate_challenge`.

#### Switch toolchain to stable Rust and drop `nightly` features

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1163](https://github.com/leptoskit/leptoskit/pull/1163)

Removes the nightly Rust compiler requirement across the workspace, scaffolds, CI, and formatting:

- Pins `rust-toolchain.toml`, generated app scaffolds, Dockerfiles, and CI workflows to stable Rust `1.98.0` (retaining MSRV `1.95.0` due to `wasm_split_cli_support`'s `if let` match guards and `Atomic*::try_update`).
- Removes unstable-only `rustfmt.toml` options and defaults `[format] rustfmt_toolchain` to `"stable"`.
- Removes the `nightly` Cargo feature from `leptoskit`, `leptoskit_query`, and `leptoskit_rpc`.

- **Add optional LKW v1 binary columnar wire transport (`application/vnd.leptoskit.wire.v1`) alongside JSON in `[rpc]` (`transports = ["json", "wire"]`, `default_transport = "json" | "wire"`), with automatic content negotiation, smart Auto-LZ4 default compression (`compress=none` / `compress=deflate` hints), zero-copy `bytes::Bytes` request/response paths on Axum and Rust clients, `LEPTOSKIT_RPC_DEFAULT_TRANSPORT` client default support, updated JSON config schemas, and live Axum HTTP/1.1 throughput benchmarks.** _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1391](https://github.com/leptoskit/leptoskit/pull/1391)

### Fixes

#### Remove dead Cloud/RPC code and pre-launch rollout shims

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1408](https://github.com/leptoskit/leptoskit/pull/1408)

- Delete the orphaned `leptoskit_rpc/src/server/effects.rs` legacy stub.
- Remove obsolete pre-launch Cloud rollout shims (`plans::repair_redemptions`, `account::admitted_with`, and `subscriptions::misplaced`), eliminating per-sweep full-table scans over `cloud_grants` and Stripe `billing_accounts` while retaining startup reconciliation (`reconcile_at_start`).
- Delete unused write-only `Org.created_by`, dead `FakeSolanaRpc` helpers (`remove_account`, `account_calls`), unused `Stop::is_stopped`, and redundant `build_server_output` wrapper.
- Unify `leptoskit_cloud_worker` job reporting (`finish_and_clear_job`) and crash-recovery state on per-job `jobs/<job>.{marker,result}.json` files, deleting the legacy single-file state path.
- Remove dead `Deployments`/`Billing` trait-object indirection and `NotAvailableYet`/`Services` allocations in `leptoskit_cloud_app`.

#### Resumed live queries pay the rate limits too

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1281](https://github.com/leptoskit/leptoskit/pull/1281)

A live connection that reconnects and resumes its queries with a `hello` frame could name any query the server knows, and the server ran each one without counting it against the caller's rate limit or checking the server's guards — so a client past its allowance, or an anonymous one, could keep starting queries for free by sending `hello` frames instead of `sub` frames. Over the control plane's `/live` WebSocket or the `/live/frames` fallback, one connection could drive far more query executions per second than the rate limits allow.

Each query a resume names is now admitted exactly as a fresh subscription is: counted against the server's rate limit (including the distributed one on LeptosKit Cloud) and checked by every guard, before it runs. A query the rate refuses answers as that query's error in the resume transition, and the queries that were admitted still resume, so a reconnecting app keeps working.

- **Compile Deflate only where an RPC call goes over HTTP.** `Transport::WIRE_DEFLATE` and `ClientConfig::wire_deflate` now sit behind a new `deflate` feature, which `web`, `guest`, and `services` turn on, so browser apps, native guests, and servers keep them. `client` on its own sends nothing over HTTP, so it no longer compiles `flate2`: analytics' `ops` feature, which the admin and an app's server read through, stays free of the service's compression library again. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1418](https://github.com/leptoskit/leptoskit/pull/1418)

#### Auto-init browser wasm executor in RPC client configure

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1318](https://github.com/leptoskit/leptoskit/pull/1318) · _Closed issues:_ [#666](https://github.com/leptoskit/leptoskit/issues/666)

- Add `Executor::try_init_wasm_bindgen()` in `leptoskit_reactive` so framework entrypoints can install the browser wasm executor without overwriting a caller's custom executor.
- Enable `leptoskit_reactive/wasm-bindgen` from `leptoskit_rpc`'s `web` feature and call `Executor::try_init_wasm_bindgen()` inside `LiveClient::new` / `live::install` so calling `leptoskit_rpc::client::configure` before `hydrate_body` or `hydrate_lazy` never panics in the browser.

#### Finish a live mutation that changes no live query

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1143](https://github.com/leptoskit/leptoskit/pull/1143)

A mutation sent over the live connection could stay pending for good although the server had saved it and answered. It happened on a connection that had not yet been sent any live update, when the mutation wrote nothing a live query reads, or was a repeat answered from its stored result. The server answered with the version the connection opened at, which the app had never been sent, so the app kept waiting for it. In the LeptosKit Cloud console, saving a new username or creating an organisation left the button on "Saving…" or "Creating…" until the page was reloaded.

The server now sends the app that version when it answers such a call, so the mutation finishes at once and its screen moves on.

- **The offline queue only replays as the account that queued it.** A mutation or an action kept on the device while the connection was down is stamped with who dispatched it, so a client that starts or reconnects as somebody else drops it instead of sending it under the new account: the calls waiting on one fail with "queued as another sign-in; it was not sent", and the device's copy loses them. Refreshing the same sign-in's token keeps what is queued, restamped for the new token. `QueuedCall` gains `as_identity`, the stamp; records written by earlier versions load without one and are dropped at the next start when the app has credentials, and kept when it has none. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1286](https://github.com/leptoskit/leptoskit/pull/1286)

#### Add multi-transport CLI support and register leptoskit_wire

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1405](https://github.com/leptoskit/leptoskit/pull/1405)

- Registered `leptoskit_wire` in `monochange.toml` (lockstep crates.io release group, package declaration, `#![no_std]` Wasm CI matrix, and benchmark lockfile refreshes) and `setup/scripts/clippy.sh`.
- Added `--transport <json|wire|wire+raw|wire+lz4|wire+deflate>` (plus `<PKG>_TRANSPORT` / `LEPTOSKIT_RPC_TRANSPORT` env fallback and the missing `leptoskit_wire` dependency in `Cargo.toml`) to generated `--target cli` crates when binary wire is enabled.
- Added repeatable/comma-delimited `--transport` (e.g. `--transport json,wire`) and `--default-transport` flags to `leptoskit rpc generate`.
- Upgraded `leptoskit_rpc` HTTP `Accept` negotiation to honor RFC 9110 `q=` quality weights and `q=0` exclusions across comma-separated multi-transport headers.

- **Add zero-dependency LKW v1 binary columnar wire codecs (`wire.{ts,py,go,dart}` and `leptoskit_wire` for Rust) to generated RPC SDKs across TypeScript, Python (sync `Client` and `AsyncClient`), Go, Dart, and Rust when `[rpc].transports` includes `"wire"`, honoring `[rpc].default_transport` in generated clients and injecting `LEPTOSKIT_RPC_DEFAULT_TRANSPORT` into CLI builds (`leptoskit dev` / `leptoskit build`).** Also allow wire-isomorphic `Newtype(Tuple) <-> Tuple` and `Newtype(Struct) <-> Struct` enum variant deserialization in `leptoskit_wire` so JSON-Schema-generated Rust SDK enums interoperate seamlessly with native Rust tuple/struct variants. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1396](https://github.com/leptoskit/leptoskit/pull/1396)

## [0.4.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.4.0) (2026-12-02)

### Features

#### Limit request rates and estimate a `[cloud]` table

_Owner:_ Ifiok Jr. · _Introduced in:_ [373ad29](https://github.com/leptoskit/leptoskit/commit/373ad295394a26e69e883a6b28983d35b7e3f02d) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

The LeptosKit Cloud control plane now counts every operation against who asked: a person, an API token and its organisation's tokens together, a worker, or the address of a request that is nobody's. A caller past their rate is answered `429` (`rate_limited`) until the window ends. `ControlConfig` gains `rate_limits` and `client_ip_header`, so code that builds one by hand must set them; the server reads the header's name from `LEPTOSKIT_CLOUD_CLIENT_IP_HEADER`. An organisation's checkout and portal pages have a rate of their own.

`leptoskit_cloud::billing` adds `estimate`: what a month of a whole `[cloud]` table is expected to cost on a plan, before anything is deployed.

A backup's dump has a size limit, `ShippingSettings::backup_cap`. Workers are told it in `BackupDatabaseInput::max_bytes` and `RestoreDatabaseInput::max_bytes`, and a dump a worker reports as larger is a backup that failed.

`leptoskit_rpc::Error` gains `TooMany`, answered as `429`, for an operation or an `Identify` that refuses a caller who asks too often. `Identify` gains `admit`, asked before each subscription, mutation, action and stream a live connection sends, so a limit on how often a caller asks covers a connection that is identified once. It admits everything unless implemented.

A `[cloud]` table with more than 50 environments, 50 services or 50 hostnames in an environment is now refused as `invalid_config` before it is resolved.

#### Rotate notifications credentials when a worker is revoked

_Owner:_ Ifiok Jr. · _Introduced in:_ [188e2b9](https://github.com/leptoskit/leptoskit/commit/188e2b93aa068084af3ef2791751026d83ee9465) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

Revoking a cluster's worker or its notifications hub now gives every hosted notifications tenant on that cluster a new database password and token. The next deployment applies them: until then, the hub accepts the old and the new values, and the `notifications` summary reports `rotating`.

`ServiceCallers::forwarded_identity` can now be called more than once, so a service accepts people forwarded with either token while its token is being replaced.

When the cluster's worker sets a notifications tenant's database password, it now ends that role's other sessions, so a connection made with the old password doesn't outlive it. Its Postgres administrator needs superuser access or the `pg_signal_backend` role.

- **JSON RPC wire and ambient context.** Queries and mutations speak JSON through serde on `POST /rpc/<name>`. `[rpc]` sets `path`, `live_path`, `transports`, and `default_transport`; the only transport is `json`. A query or mutation can omit its context argument and call `rpc::cx()` or `rpc::mutation_cx()`. _Owner:_ Ifiok Jr. · _Introduced in:_ [8bd1891](https://github.com/leptoskit/leptoskit/commit/8bd1891b8d987c9abe19128343e7107d706ecd88) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **`AppCaller`: call a service as the app from another program.** `AppCaller::new(service, url, token)` calls one service's operations as the app, the same way `call_as_app` does, but it uses the address and token you hand it instead of reading them from the environment. It's for a separate program that acts for the app, such as its admin. `.call(op)` refuses an operation that belongs to a different service. Keep it on the server, like the token it holds. _Owner:_ Ifiok Jr. · _Introduced in:_ [60e11ae](https://github.com/leptoskit/leptoskit/commit/60e11ae75fdffff7d6da8bc30d4369aced2e9d41) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **Configured RPC endpoints now work for clients alongside the server configuration.** The clients previously called the compile-time defaults: the app's own client posted every call to `/rpc/<op>`, the browser's server-sent events fallback opened `/live/events` and posted frames to `/live/frames`, and the exported spec described every operation at `/rpc/<op>` however the app was configured. The spec export now carries both mounts (`rpc_path` and `live_path`, spec version 4), composes every rpc operation's route from the configured prefix — a service's spec under the service's own prefix — and the foreign and generated SDK clients call those routes and open that socket, so `leptoskit rpc generate` output follows the configuration. The app's own client follows it too: `leptoskit dev` and `leptoskit build` compile the browser and native clients with `LEPTOSKIT_RPC_PATH` and `LEPTOSKIT_RPC_LIVE_PATH` from `leptoskit.toml`, and `ClientConfig::rpc_path`/`live_path` name the mounts by hand for builds that don't go through the CLI. A service's operations keep the default mounts under the service's prefix: `[rpc].path` moves the app's own. Defaults are unchanged (`/rpc`, `/live`, legacy `/api`), as are scope lookup, auth headers, service credentials, and service origin isolation. _Owner:_ Ifiok Jr. · _Introduced in:_ [8bd1891](https://github.com/leptoskit/leptoskit/commit/8bd1891b8d987c9abe19128343e7107d706ecd88) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### `[rpc].path` and `[rpc].live_path` decide where routes serve

_Owner:_ Ifiok Jr. · _Introduced in:_ [8bd1891](https://github.com/leptoskit/leptoskit/commit/8bd1891b8d987c9abe19128343e7107d706ecd88) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`RpcConfig.path`, `live_path`, and `transports` were accepted and validated but no server read them: every app served `/rpc` and `/live` whatever the config said. Now they decide the mounts, once, at the app's entrypoint.

The generated app reads `[rpc]` from `leptoskit.toml` and applies it: operation routes serve at `path` (with the JSON routes kept on the legacy `/api` prefix while JSON is a transport), and `Server::rpc_config` carries the resolved live mount through `Server::live`. `Live` takes the same config, so a router built by hand mounts the socket at `live_path` — `/live` while the config stays at its defaults — with its server-sent events and frame posts right next to it. `path` without `live_path` moves the socket to `{path}/live`; an explicit `live_path` mounts it anywhere.

`leptoskit rpc spec` exports the configured live mount, so regenerated clients open their socket where the app serves it. Generated HTTP calls still name the compile-time `/rpc/<op>` route: keep the default `path` when generated clients call the app directly, and use a custom one behind a proxy or gateway that remounts the prefix.

#### Rate limits, timeouts, and guards for public operations

_Owner:_ Ifiok Jr. · _Introduced in:_ [4c41c6e](https://github.com/leptoskit/leptoskit/commit/4c41c6e61ebf8a586cfdd4e1e6183a9beafbffdc) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

Every query, mutation, action, and stream a client can call can now be limited before its body runs, over HTTP and over a live connection alike.

```rust
use leptoskit::rpc::server::{Rate, RateLimit, Server};

let rpc = Server::new(db)
	.identify(auth)
	.client_ip_header("fly-client-ip")
	.rate_limit(RateLimit::new().anonymous(Rate::per_minute(60)))
	.guard(SignedInOnly);
```

- `Server::rate_limit(RateLimit)` counts each caller: by address when nobody is signed in (IPv6 by its /64), and by `Identity::caller` when someone is, with `RateLimit::key` to count every session of one person together. The defaults are 120 calls a minute per address and 600 per signed-in caller, refilled evenly (GCRA). Services and the app calling them aren't counted unless `RateLimit::internal` says so. A refused call is `429` with `Retry-After`, which clients already read as `FnError::Refused` with the code `rate_limited`.
- Counts live in a bounded `MemoryStore` by default. Implement `RateStore` to share them between servers, for example over Redis.
- `#[rpc::query(rate_limit = 10 / 1m, timeout = 5s, max_body = 64KiB)]`, and the same on `#[rpc::mutation]` and `#[rpc::action]`, set one operation's limits. An operation's own `rate_limit` holds even when the server sets no `RateLimit`. They are on `Registration::limits` as `OperationLimits`.
- A call past its timeout is answered `504` with the code `timed_out` (`rpc::server::TIMED_OUT`); arguments over the size limit are answered `413` with `too_large` (`rpc::server::TOO_LARGE`) instead of a `400`. `Server::timeout` and `Server::max_body` set the defaults; the body limit is still 2 MiB unless changed.
- `Server::guard(impl Guard)` runs an app's own check before every call. A `Guard` sees a `Call`: the operation's name and kind, the identity, the client's address, and whether it came over HTTP or a live connection. `Live` and `LiveStreams` take the same `guard`, `rate_limit`, and `client_ip_header`, and `Server::live()` passes its server's on.
- The HTTP routes now identify the caller and run the guards before reading the request body, so a refused caller costs no more than their headers. Calls the server makes in process while it renders a page are not checked again.

Rate limiting is opt-in for existing apps. New database and sign-in projects from `leptoskit new` start with `Server::new(db).rate_limit(RateLimit::new())` in the backend's `operations`.

`Registration` has a new `limits` field: code that builds one by hand adds `limits: OperationLimits::NONE`.

#### Let an operation refuse with a code and a wait

_Owner:_ Ifiok Jr. · _Introduced in:_ [bd68e95](https://github.com/leptoskit/leptoskit/commit/bd68e9525308319c899d7e4125b570cf2b0d905f) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

A query, mutation, or stream can now say why it refused, in a form a screen can match on without comparing sentences. `rpc::Error::rate_limited(wait)` answers `429` with a `Retry-After` header, and `rpc::Error::refused("notes_full", "Your notebook is full")` answers `409` with a code the app chose. Build `rpc::Error::Refused { code, message, status }` for another status.

The caller gets the new `FnError::Refused { status, code, message, retry_after }`, with `FnError::code()` and `FnError::retry_after()` as shortcuts. It arrives the same way over a plain call, the live socket, and a stream, on every platform. A refusal is never retried.

The generated Rust, TypeScript, Dart, Go, and Python clients read it too: each gains a `refused` kind with the code and the wait, and each `LiveError` carries them over the live connection.

Things to know when upgrading:

- `leptoskit_rpc::Error` and `FnError` each gained variants, and `leptoskit_rpc::live::WireError` gained the optional fields `code` and `retry_after`. Code that matches on them without a wildcard arm, or builds a `WireError` by hand, needs updating.
- The generated Rust client's `Error` gained a `Refused` variant, and its `LiveError` two fields.
- A client built or generated before this release reads a refusal as an `other` error whose text is the raw `Refused|{…}` body. Release clients before the server starts refusing this way.

#### Server-rendered queries hydrate without a mismatch

_Owner:_ Ifiok Jr. · _Introduced in:_ [c451911](https://github.com/leptoskit/leptoskit/commit/c451911f920e3f81df7154ede1e9cc0bff52ff10) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

A page that rendered a query on the server now hydrates as the same page in the browser. Before, only a query's data was carried, so a query that failed on the server started from "loading" in the browser, leptos reported a hydration mismatch, and the page stopped updating.

- `QueryScope::with_ssr_errors` (and `with_error_codec`) streams a server render's error alongside the data, so the browser shows the same error first. RPC queries and paginated queries opt in, and `FnError` is now `Serialize` and `Deserialize`.
- A query seeded from the server doesn't fetch while the page hydrates. Its mount refetch — stale data in the background, or a retry after an error — starts once hydration has finished, so the first render matches the server's HTML.
- On the server, reading a query that is still loading inside `<Suspense>` holds the boundary until it settles, as a leptos resource does, so the server renders the outcome it streams.
- Streamed payloads escape `<`, `>`, `&`, and U+2028/U+2029, so data and errors can't close the `<script>` they're embedded in.

Apps using `render = "ssr"` should read queries inside `<Suspense>`; outside a boundary the server renders whatever the query holds at that moment.

New apps put their web adapter inside that boundary, including the database and sign-in scaffolds. Existing portable apps should wrap the closure that calls `leptoskit::web::render` in the same way.

Generated browser entrypoints configure the RPC and auth clients inside the mount callback, after leptos has set up its executor and owner, so the live socket starts on the first page load. A query observer reads `enabled` without subscribing while it binds or runs its refetch interval, so an `enabled` closure that reads another query no longer logs a reactive-tracking warning on every page.

#### Serve streams from a server that has no database

_Owner:_ Ifiok Jr. · _Introduced in:_ [f7bf762](https://github.com/leptoskit/leptoskit/commit/f7bf762393787df34f5c07c85f9741e6cf6be5e9) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

A `#[rpc::stream]` used to need the full live server, which reads a database's change log, so a service with something to stream and no database could not serve one.

- **`rpc::StreamCx`** is a new context for a stream's body. It holds who is calling (`get`, `require`, `signed_in`, `identity`) and no database. A stream that takes it runs on any live server. A stream that reads the database keeps `rpc::QueryCx`.
- **`rpc::server::LiveStreams`** serves streams alone, on the same routes as `Live` (the WebSocket, its server-sent events, and their frame posts) with the same limits. It takes `identify`, `origin`, `for_service`, `rpc_config`, `stall_timeout`, and `drain`. `Live::streams_only()` returns one too. A query, mutation, action, or channel sent to it is answered with a `501` that says why.
- **`live-streams`** is a new feature of `leptoskit_rpc` (`rpc-live-streams` through `leptoskit`). It needs no database driver and opens no connection. `live` now includes it.

Nothing changes for a client: `use_stream` reads either server.

Things to know when upgrading:

- A stream with no context argument no longer requires a database driver in the build. It needs `live-streams` or a driver, and `rpc::cx()` inside it works only where the server has a database.
- `StreamOperation::pump` and `StreamRegistration::open` now take the hidden `rpc::server::StreamOpen` in place of a `QueryCx`. Code generated by `#[rpc::stream]` follows by itself; a registration built by hand needs the new type.
- `LiveStreams` keeps an identity until its lease expires or the connection ends. It can't watch the rows a lease reads, because it has no change log.

- **Jobs can carry process-local typed runtime state through `Jobs::state` and read it with `JobCx::state`.** This state stays separate from the durable job owner's authorization context and is never serialized. Notifications routes and workers now share an explicit push runtime. Queued push arguments contain only send and round IDs, keeping database URLs and credentials out of job metadata and allowing pending work to recover with a fresh runtime after restart. _Owner:_ Ifiok Jr. · _Introduced in:_ [b782f13](https://github.com/leptoskit/leptoskit/commit/b782f1372a8b11ae1338a003c937282609188021) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

### Fixes

- **A stream body that omits its context and reads it with `rpc::cx()` now sees the query context the server passed in, while it is constructed and while its items are polled.** Streams ran outside the query task, so `rpc::cx()` answered "outside a query" and the stream failed; the whole body now runs inside the context's task — constructing the stream and driving its items — the same as queries and mutations, so a lazily-polled stream keeps the context too. _Owner:_ Ifiok Jr. · _Introduced in:_ [8bd1891](https://github.com/leptoskit/leptoskit/commit/8bd1891b8d987c9abe19128343e7107d706ecd88) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **Stop live queries when their screen goes away.** Live query hooks now unsubscribe when their reactive owner is cleaned up or their arguments change. Buffered updates are cancelled too, so a removed screen cannot repopulate the query cache after an account change. _Owner:_ Ifiok Jr. · _Introduced in:_ [1bd0618](https://github.com/leptoskit/leptoskit/commit/1bd0618c284e4dff885524d3d6a23db9cfc668f8) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### Retries stop when a host cannot schedule the wait

_Owner:_ Ifiok Jr. · _Introduced in:_ [1bd0618](https://github.com/leptoskit/leptoskit/commit/1bd0618c284e4dff885524d3d6a23db9cfc668f8) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

A keyed HTTP mutation and `call_with_retry` now surface the last network error when the host has no usable timer, instead of waiting forever on a backoff that can never finish. This keeps a native app's Save button from staying on "Saving…" when its host predates the guest timer plugin or rejects the timer.

A live subscription created before the socket opens is sent once: the handshake records which connection delivered it, so the command that woke the connection no longer sends a duplicate `Sub` frame.

- **No dead-code warnings for a client-only wasm build.** A crate that turns on only `leptoskit_rpc`'s `client` feature and builds for `wasm32-unknown-unknown`, such as a shared types crate a dashboard compiles, no longer fails `clippy -D warnings` with `service_origin` and `at_service` "never used". Those helpers are now compiled only where something reaches a service: the browser (`web`), a native app (`guest`), and a server (`services`). Nothing changes for builds that use them. _Owner:_ Ifiok Jr. · _Introduced in:_ [784ba50](https://github.com/leptoskit/leptoskit/commit/784ba50c9e9009f79cbbe2b99e6d59c55c836ec8) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **Record server argument defaults in exported schemas without executing their default functions.** Strict Go, Rust and CLI generation now reports nullable arguments whose omission invokes a server default but whose explicit null cannot be represented by the generated client. Ordinary optional arguments remain accepted. Strict generation also rejects query/form parameters containing free-form JSON, whose empty arrays and objects cannot round-trip through that codec. Use JSON input encoding for those endpoints. Typed lists and maps remain supported. _Owner:_ Ifiok Jr. · _Introduced in:_ [0857012](https://github.com/leptoskit/leptoskit/commit/0857012d89f7a81925de440a09af034c95a2a4c1) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### Preserve null, empty collections and omitted arguments in generated SDK requests.

_Owner:_ Ifiok Jr. · _Introduced in:_ [51224bf](https://github.com/leptoskit/leptoskit/commit/51224bf974470ffc7ad6154c57e515f4f83556d3) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

Query and form encoders now match the server's serde_qs 1.1 protocol: explicit null is a bare key and an empty collection is `key=`. JSON and live encoders keep explicit null, and required nullable arguments in Go and Rust keep their keys. Python optional arguments use the exported `UNSET` for omission and `None` for explicit null. Generated Rust and CLI packages need `serde_qs` 1.1.3; update an existing package's manifest when regenerating its code.

Clients, OpenAPI, AsyncAPI and compatibility checks now follow each argument's `required` flag rather than inferring it from nullability. Specs from `#[api]` functions mark `Option` arguments optional, because the server reads a missing key as `None`. The spec format is now version 4; older specs still load, and their nullable arguments stay optional. A spec written by this version needs an equally new CLI to generate clients.

In regenerated Dart clients, `Option` arguments become optional `Presence<T?>` parameters instead of required `T?` ones. Omit them, or pass `Presence.present(value)`.

Strict diagnostics report a Go or Rust optional nullable argument only when its schema declares a default, and no longer report a Dart query/form limitation that the encoder now handles. Mandatory SDK acceptance decodes generated HTTP requests with the server codec.

## [0.3.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.3.0) (2026-11-06)

### Breaking changes

#### leptoskit_rpc: typed server operations

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #429](https://github.com/leptoskit/leptoskit/pull/429)

`leptoskit_rpc` is the boundary between an app's shared screens and its server. It adds retries and error classification to leptos server functions, and declares operations (`#[query]`, `#[mutation]`, `#[action]`) that run on the database as the signed-in caller and are called the same way from SSR, the browser, and a native guest through `client::call`.

The `live` feature serves queries over a WebSocket, with a server-sent events fallback, and pushes only what changed when a write commits; screens read them with `use_live`, and join channels with presence through `use_channel`. Live connections are bounded: a per-connection frame budget, a timeout for clients that stop reading, channel rooms tied to the arguments they were authorized for, and capped page sizes. `#[api]` publishes server functions so `leptoskit rpc generate` can write TypeScript, Python, Go, Rust, Dart, and command-line clients plus an OpenAPI document. Pick a database with the `postgres` or `sqlite` feature, and spread live updates across several servers with `relay`.

### Fixes

- **Correct README claims about generated renderers, accessibility, runtime plugin registration, password screens, RPC macros, and interpreter updates.** Share crate summaries with Rust documentation and derive MSRV badges from Cargo through MDT templates, with a documentation drift check. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #515](https://github.com/leptoskit/leptoskit/pull/515)

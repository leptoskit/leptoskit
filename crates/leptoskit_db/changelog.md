# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.5.3](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.3) (2026-12-27)

### Changed

- **No package-specific changes were recorded; `leptoskit_db` was updated to 0.5.3 as part of group `release`.**

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-26)

### Features

#### Per-environment Test & Seeding MCP for LeptosKit Cloud

_Owner:_ Ifiok Jr. · _Introduced in:_ [cc9c272](https://github.com/leptoskit/leptoskit/commit/cc9c2728b3d0298ce0fce95949cfca77edd29bbf)

LeptosKit Cloud deployments now provide a dedicated, per-environment Streamable HTTP MCP (`2026-07-28`) endpoint (`/api/{org}/{project}/{env}/test-mcp`) so AI agents and QA teams can create synthetic test users, sign in via one-time browser links or short-lived bearer tokens, read intercepted verification emails, seed backdated historical data with typed `#[mcp::fixture]` handlers, call app RPCs under real row-level security, and clean up entire test runs—while strictly isolating real customer accounts and keeping production locked behind a three-key defense.

- **`leptoskit_db`:** Added `Id::at(Timestamp)` for backdated UUIDv7 primary keys and `insert_row` / `insert_rows` for seeding rows with explicit IDs.
- **`leptoskit_config`:** Added `[cloud.test_mcp]`, `[cloud.test_mcp.production]`, and non-production `[cloud.environments.<name>].test_mcp` configuration with updated JSON schemas.
- **`leptoskit_auth`:** Added `auth.test_accounts` synthetic-user tracking, `Purpose::TestSignIn` one-time sign-in links (`/auth/test-sign-in`), in-memory `TestInterceptMailer` / `TestMailbox` isolation, fail-closed `TestEnvironmentKind` detection from `LEPTOSKIT_ENVIRONMENT_KIND`, and `/auth/test/*` platform endpoints that refuse real accounts (`403 not_synthetic_account`).
- **`leptoskit_mcp` & `leptoskit_mcp_macros`:** Added `#[mcp::fixture(canary = ..., environments = [...])]`, `FixtureCx` (`create_user`, `require_synthetic`, `backdate_days`/`backdate_hours`, `id_at`, `insert_row`/`insert_rows`, `as_synthetic`), and `TestHarness` (`/_leptoskit/test/*`).
- **`leptoskit_cloud`, `leptoskit_cli` & `leptoskit_cloud_app`:** Added `LEPTOSKIT_ENVIRONMENT_KIND` release injection, environment-bound `test_data` / `test_canary` API tokens, per-environment `EnvironmentTestPolicy` (`Disabled`, `Enabled`, time-boxed `Window`, bounded `Canary`) requiring Owner/Admin fresh-MFA on `Production`, the Streamable HTTP Test MCP server, `lk cloud test {status, enable, disable, token create, mcp-config}`, read-only `cloud_test_status` in `lk mcp`, and the Console UI Test & Seeding MCP card.

### Fixes

- **Keep writes after an abandoned transaction.** A request that was given up just as its transaction started, such as when a client disconnected, could hand its Postgres connection back to the pool still inside that transaction. A later write outside a transaction on that connection reported success but wasn't committed, and could be lost. The connection is now closed instead. An in-memory SQLite database no longer loses its tables the same way. _Owner:_ Ifiok Jr. · _Introduced in:_ [e5e8e5e](https://github.com/leptoskit/leptoskit/commit/e5e8e5e2ff4ef61bbeb6759ef3ebd35536d11f9d)

## [0.5.1](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.1) (2026-12-14)

### Changed

- **No package-specific changes were recorded; `leptoskit_db` was updated to 0.5.1 as part of group `release`.**

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-12)

### Features

#### Operators page through accounts and see the app at a glance

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1358](https://github.com/leptoskit/leptoskit/pull/1358)

`Operator::search_before` reads the next 50 accounts after the last one a search listed (`GET /auth/operator/accounts?q=&before=`). `Operator::sign_out_everywhere` ends every session an account has (`POST /auth/operator/accounts/{id}/sign-out`, `PlatformOperation::SignOut` for a platform). `Operator::summary` gives the app's sign-in at a glance (`GET /auth/operator/summary`, `AuthSummary`): its accounts, how many signed up and how many used a session in the last 30 days, and the ways in it offers.

`leptoskit_db` gains the `CountDistinct` total, `count(DISTINCT column)`, for `Query::aggregate`.

#### Add batch insert_many and SQLite/Postgres tuning

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1459](https://github.com/leptoskit/leptoskit/pull/1459)

Add `leptoskit_db::insert_many` to insert a batch of rows in insertion order with dialect-safe multi-row `INSERT … VALUES … RETURNING …` chunking (up to 900 bind parameters per statement on SQLite and 60,000 on Postgres, wrapped in a single transaction when multiple chunks are needed). Tables with hooks, slugs, audit logging, supertypes, or access policies run through the single-row insert path inside one transaction so every invariant is preserved.

File-backed SQLite connections now also set `PRAGMA temp_store = MEMORY` and `PRAGMA cache_size = -16000`, and pooled Postgres connections enable TCP keepalives (30s idle, 10s interval, 3 retries) matching dedicated session connections.

- **A request's transaction can act as the system.** `Tx::system(reason)` returns a `SystemTx`, which reads and writes in the same transaction while bypassing policies, as `Db::system` does for the pool. It's for the part of a request's work that its own checks allow but the request's rules wouldn't, such as keeping another pack's rows in step: that part commits or rolls back with the rest, and the audit log records the reason with the request's actor. Under row-level security, where Postgres filters the transaction as the request, it refuses. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1332](https://github.com/leptoskit/leptoskit/pull/1332)

#### Drop external Leptos stack in favor of owned runtime

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1220](https://github.com/leptoskit/leptoskit/pull/1220)

Completes the migration of the entire `leptoskit` workspace, CLI templates, examples, and docs off the external upstream Leptos stack (`leptos`, `leptos_axum`, `leptos_meta`, `leptos_router`, `tachys`, `reactive_graph`, `reactive_stores`, `hydration_context`, `any_spawner`, `typed-builder`, `server_fn`):

- **Owned Web & Reactive Core (`leptoskit_web`, `leptoskit_reactive`, `leptoskit`):** Removes the `leptos` feature and `leptos`/`leptos_axum`/`leptos_meta`/`leptos_router` re-exports from `leptoskit`, wiring `web`, `csr`, `hydrate`, `islands`, `ssr`, and `server` directly to `leptoskit_web` and `leptoskit_axum`. Removes the legacy `leptos-bridge` compatibility layer from `leptoskit_reactive` and moves web rendering out of `leptoskit_native` into `leptoskit_web`.
- **Owned Server Functions & Data (`leptoskit_rpc`, `leptoskit_rpc_macros`, `leptoskit_query`, `leptoskit_router`, `leptoskit_auth`, `leptoskit_idp`):** Provides owned `#[server]`, `ServerFn`, `ServerFnError`, HTTP codecs, `ArcAsyncDerived`, `Action`, and `SuspenseContext` with zero dependency on external `leptos` or `any_spawner`.
- **Owned HTML Tooling & UI (`leptoskit_docs`, `leptoskit_db`, `leptoskit_admin*`, `leptoskit_deploy_console`, `leptoskit_cli`):** Ports the docs generator, database studio, admin console, deploy console, project scaffolds (`leptoskit new` / `generate auth`), examples, and benchmarks onto `leptoskit_web` and `leptoskit_reactive`.

### Fixes

#### Readme link to the docs' Migrations page

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1446](https://github.com/leptoskit/leptoskit/pull/1446)

The readme's "migration windows" link now points at the docs' own Migrations page, which the database chapter's migration sections moved to.

## [0.4.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.4.0) (2026-12-02)

### Features

#### Control-plane scaling, HA sweeper, CA TLS, and billing

_Owner:_ Ifiok Jr. · _Introduced in:_ [713fddf](https://github.com/leptoskit/leptoskit/commit/713fddf6095efdf17fbbbbd7e6ea87d9c2d586a6) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

- `leptoskit_db` now supports custom Postgres CA PEM bundles via `sslrootcert=` or `PGSSLROOTCERT`, and adds session-scoped `Db::try_advisory_lock` for HA leader coordination.
- `update_environment` enforces plan scale limits (`max_size`, `max_replicas`, `require_sleep`, also exposed on `PlanLimits` and enforced on `rollback`) and queues an immediate live-scale cluster release when the caller holds `Permission::Deploy` (allowing scale-down even over spend cap, skipping no-op rollouts, honoring cluster facts, and preserving `schema_uncertain`). Forward deploys clear `scale_differs` once applied.
- Added `cluster_environments` worker RPC so restarted cluster workers immediately re-hydrate tracked environments for status, logs, and compute metering.
- `ShippingSettings` gains O(1)-tracked `organization_runtime_log_cap` (via `log_usage.runtime_bytes`), `run_sweeper` (`LEPTOSKIT_CLOUD_SWEEPER`), and Postgres advisory-lock sweeper leader election across HA replicas.
- Hardened `S3Store` (disabled redirects, bounded streaming hash concurrency, `400`/`403`/`501` checksum fallback, content-length check), `Stripe` (sanitized error telemetry and key length check), `subscriptions` (concurrent checkout customer conflict handling and overdue sweep rotation), and `bootstrap_operator` (concurrency-safe, checks disabled accounts, runs once per database and is not repeated after a revoke).
- `leptoskit_cloud_app` adds a `production = ["ssr", "postgres"]` feature flag.

#### Add cross-replica cloud coordination and rate limiting

_Owner:_ Ifiok Jr. · _Introduced in:_ [cb7f58a](https://github.com/leptoskit/leptoskit/commit/cb7f58aae38643d95e82173b0ed60fb3e77c3827)

Adds Postgres `LISTEN/NOTIFY` cross-replica worker wakeups and optional database-backed distributed rate limiting so multi-replica LeptosKit Cloud control planes stay responsive and enforce shared rate budgets across pods.

- **Postgres channel pub/sub (`leptoskit_db`):** adds `Db::notify_channel`, `Db::listen_channel`, and `ChannelListener` with validated channel names, TLS and TCP keepalives, exponential reconnect backoff, and SQLite no-op behaviour.
- **Cross-replica worker wakeups (`leptoskit_cloud`):** wakes workers waiting in `claim` across replicas over the `leptoskit_cloud_jobs` Postgres channel whenever jobs are queued or recovered, keeping the 1s `POLL` interval as a resilience fallback.
- **Distributed rate limiting (`leptoskit_cloud`, `leptoskit_cloud_app`):** adds the `rate_limit_windows` table (SQLite and Postgres migrations), `ControlConfig::distributed_throttle` (`LEPTOSKIT_CLOUD_DISTRIBUTED_THROTTLE`, default `false`) with local shard short-circuiting and atomic fixed-window upserts across HTTP, live WebSocket, and payment-page throttles, plus bounded expired-window pruning in `jobs::sweep`.

### Fixes

#### Refuse ambiguous consolidated rollback without panicking

_Owner:_ Ifiok Jr. · _Introduced in:_ [8051706](https://github.com/leptoskit/leptoskit/commit/8051706d7c9f9c655f5dc639b8acff2da3c2d47c) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

Rollback now returns a migration-history error when an adopted consolidation leaves more applied history rows than the current registry contains. It stops before reverse SQL or history changes instead of indexing beyond the registry. Ordinary rollback of an intact registry prefix is unchanged.

## [0.3.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.3.0) (2026-11-06)

### Breaking changes

#### leptoskit_db: tables as Rust structs

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #429](https://github.com/leptoskit/leptoskit/pull/429)

`leptoskit_db` is leptoskit's database layer: tables declared as Rust structs, typed IDs, client-safe public projections that leave out private and secret columns, typed queries and writes, links, access policies, and migrations.

Enable `db` on `leptoskit` for the client side, which has no database code, and `db-postgres` or `db-sqlite` on the server; `db-geo` and `db-vector` add geospatial and vector columns. `leptoskit db` diffs the tables and writes migrations, and `leptoskit db studio` browses the data in development. Auth and IDP build their schema packs on it.

### Fixes

- **Correct README claims about generated renderers, accessibility, runtime plugin registration, password screens, RPC macros, and interpreter updates.** Share crate summaries with Rust documentation and derive MSRV badges from Cargo through MDT templates, with a documentation drift check. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #515](https://github.com/leptoskit/leptoskit/pull/515)

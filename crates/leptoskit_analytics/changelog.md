# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.5.3](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.3) (2026-12-27)

### Changed

- **No package-specific changes were recorded; `leptoskit_analytics` was updated to 0.5.3 as part of group `release`.**

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-26)

### Changed

- **No package-specific changes were recorded; `leptoskit_analytics` was updated to 0.5.2 as part of group `release`.**

## [0.5.1](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.1) (2026-12-14)

### Changed

- **No package-specific changes were recorded; `leptoskit_analytics` was updated to 0.5.1 as part of group `release`.**

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-12)

### Fixes

#### Port reactive runtime and wire causal observability

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1173](https://github.com/leptoskit/leptoskit/pull/1173)

Core UI, routing, hooks, plugin, and app crates now run on `leptoskit_reactive` instead of `reactive_graph`, `reactive_stores`, and `any_spawner`, removing `wasm-bindgen` imports completely from native Wasm guests (verified on `hooks_guest_probe`, `agent_ui_guest_probe`, `soundboard_example`, and `leptoskit` with `guest,devtools`).

Causal reactive graph snapshots and zero-PII flight-recorder breadcrumbs are now wired end to end:

- `leptoskit_log` panic reports include recent reactive flight-recorder breadcrumbs with exact `file:line:col` call sites and zero signal values.
- `leptoskit_apm` snapshots carry zero-PII `ReactiveEvidence` breadcrumbs.
- `leptoskit_devtools_protocol`, `leptoskit_plugin_devtools`, and `leptoskit_devtools` expose live reactive graph nodes, edges, causal execution triggers, dependency cycles, disposal records, use-after-dispose violations, and flight-recorder trails.
- `leptoskit mcp` adds `inspect_reactive_graph`, `why_rendered`, and `flight_recorder` tools and surfaces reactive cycles and use-after-dispose faults in `runtime_errors`.
- `leptoskit_reactive` adds `ArcField<T>`, `From<T>` / `From<&str>` conversions on `Signal<T>`, callable write syntax on `WriteSignal` / `ArcWriteSignal`, and a transitional `leptos-bridge` feature (enabled only for web/query builds, never for native guests).

## [0.4.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.4.0) (2026-12-02)

### Breaking changes

#### Route metrics are now `leptoskit_apm`

_Owner:_ Ifiok Jr. · _Introduced in:_ [8c6fcd3](https://github.com/leptoskit/leptoskit/commit/8c6fcd3281c78e3b9a9839c3698803275e421676) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

In-process route metrics, request correlation, the browser module at `/_leptoskit/analytics.mjs`, and OTLP export now live in `leptoskit_apm`. The `leptoskit_analytics` crate now provides the product analytics client and service.

If you depend on `leptoskit_analytics` directly for route metrics, switch the dependency to `leptoskit_apm` and change imports such as `leptoskit_analytics::Analytics` to `leptoskit_apm::Analytics`. The `server` feature moved with the route metrics. Enable `leptoskit_apm`'s `server` feature and import `leptoskit_apm::server::mount` if you instrument Axum directly.

If you use the `leptoskit` facade, replace its `analytics` feature with `apm` and use `leptoskit::apm` for imports. The facade keeps its old feature and module aliases for this release. The endpoints, `[infra.plugins.analytics]`, and `lk infra analytics` are unchanged.

### Features

- **The insights engine (§10 of the analytics service design), in its first form.** A new `insights` feature holds the query types — trends, funnels, retention, the web overview, the events list, and the people behind any of their points — as plain serde values an app or an admin compiles without the service. With the `service` feature, the `run` operation plans each query into SQL for SQLite or Postgres and answers with the series, steps, grid, or page beside the SQL it ran, its bound parameters, and its timing (the Workings drawer's data). Property names travel as bound parameters and session columns come from an allow-list, so a name carrying SQL reads a property of that name instead of running it; every query resolves persons through `person_overrides`, so a merge applies to past events at once. Saved insights and dashboards are app-only CRUD over new `insights` and `dashboards` tables, with the default "Web overview" available as data. Live refresh: the batch writer bumps one live `ingest_ticks` row at most once per `refresh_seconds` (default 10, configurable), so watched insights re-run as events arrive without the events table being live. A minimal `live_events` stream tails the writer's last 10,000 events, filtered server-side and resumable, each item with the matched rate. The service's `routes` now also returns its live socket, which the binary starts. All query operations answer to the app's caller, like the person operations before them. _Owner:_ Ifiok Jr. · _Introduced in:_ [c7f6ab9](https://github.com/leptoskit/leptoskit/commit/c7f6ab90ecc33b4f84b76cd79b40e8e322cd3071) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### Call the analytics service without compiling it

_Owner:_ Ifiok Jr. · _Introduced in:_ [8791365](https://github.com/leptoskit/leptoskit/commit/87913657e98d39763ca47e2e60d4353e0999fb77)

`leptoskit_analytics` has a new `ops` feature: the service's reads without the service. It holds the operations in `service::query` and `service::read` (running queries, saved insights and dashboards, the live tail, people and their events and sessions) and the views they answer with, with no database and no operation bodies. Depend on it from an app's server that reads its own analytics, and call the operations with `AppCaller`:

```toml
leptoskit_analytics = { version = "0.3", features = ["ops"] }
```

`service::query::Tile` is where a dashboard's tile now lives. `service::tables::Tile` still names it when the `service` feature is on.

The admin now depends on `ops` instead of `service`, so building it no longer compiles the analytics service's storage and operation bodies.

#### Persons, groups, and sessions at the analytics service, and views the browser records on its own.

_Owner:_ Ifiok Jr. · _Introduced in:_ [93b1c47](https://github.com/leptoskit/leptoskit/commit/93b1c4715d67ee50c7cf1da9d84baad94f6b2561) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

The service now builds a person for every identified id and joins a visitor's made-up id to their real one when the app identifies them, so what someone did before and after signing in is one story. Person properties keep the value of the most recent event per property, whatever order events arrived in — an offline phone's late batch no longer overwrites what you learned later. Merging two already-identified persons is refused and counted, never guessed. Each visit becomes one session row with its entry and exit pages, duration, bounce, and how it arrived: the channel from the referrer and UTM parameters, and the device, browser, and operating system parsed from the user agent at the service, so clients stay small. The browser's client now records a `$pageview` on load and on history navigation and a `$pageleave` when the page goes, with the session's first view carrying its UTM parameters and referrer; `Options::pageviews` turns that off.

Your app's server can read and manage persons — list them, read one with their events and sessions, delete one and everything stored about them, or export one as JSON — and the service's `person_profiles` setting decides who gets a person at all.

The core browser client grows from 11,985 to 13,584 bytes for the automatic views, so its size budget changes from 12 KiB to 14 KiB, decided in the open as the analytics design's size rule requires.

#### Retention cohorts every period; event definitions

_Owner:_ Ifiok Jr. · _Introduced in:_ [60e11ae](https://github.com/leptoskit/leptoskit/commit/60e11ae75fdffff7d6da8bc30d4369aced2e9d41) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

- **Retention cohorts.** A retention query now answers one cohort for every period in its range, oldest first, even when nobody started in a period (its size is 0). `ActorPoint::RetentionCell { start_period, .. }` therefore indexes `cohorts` directly. Each cohort is followed for `periods` periods or until the range ends, so later cohorts have shorter `returns`. First-time cohorts look at the start event's whole history, so someone who first did it before the range doesn't count as new inside it.
- **Wire rename.** A retention query's first-time or recurring choice now travels as `retention_kind`. Before, it travelled as `kind`, which collided with `Query`'s own tag: saving a retention insight failed.
- **`event_definitions`.** This app-only operation lists every event name the service has seen, with:
  - its volume
  - when it was first and last seen
  - the fields of its registered Rust type, if it has one
  - the properties its recent events carried

  The admin's builders read it.

### Fixes

#### `lk` builds again outside the workspace

_Owner:_ Ifiok Jr. · _Introduced in:_ [9d442cf](https://github.com/leptoskit/leptoskit/commit/9d442cf88b91b74c33a35b82cb1575f37d6b6399)

`leptoskit_admin` asked `leptoskit_analytics` only for `ops`, but its Workings read the service's migrations and the wire format's typed events. In this repository other crates turned those on, so it built; installed on its own, as `cargo install leptoskit_cli` builds it, it didn't. The admin now asks for `typed` too, and reads the migrations' SQL from `leptoskit_analytics::service::MIGRATION_SQL`, which `ops` provides without the database. CI now checks `lk` on its own.

- **The server client builds without a warning.** An app's server that turned on `server-client` without `derive` got a warning that a field of the client was never read. That field is only for typed events, so it now exists only with `derive`. _Owner:_ Ifiok Jr. · _Introduced in:_ [ea27124](https://github.com/leptoskit/leptoskit/commit/ea27124d9da63fc72b80c159046ee87031a7e9c2)
- **Preserve typed fallback context and queue bounds.** Keyed retries of unknown typed schemas retain their original context, UUID and field precedence. Entries expanded past a batch or queue byte limit are dropped and counted, and total queue accounting includes retained contexts. Catalogue validation also checks known vector element types recursively. _Owner:_ Ifiok Jr. · _Introduced in:_ [807eb2f](https://github.com/leptoskit/leptoskit/commit/807eb2f61bfa8b3bd57a680ebcbf6443c7746ce5) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

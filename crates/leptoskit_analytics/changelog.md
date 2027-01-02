# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.6.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.6.0) (2027-01-02)

### Features

- **Choose crash reporting and usage analytics per Cloud project.** Organisation owners can approve or stop each stream in project settings or apply `[cloud.analytics]` and `[cloud.crashes]` with `lk cloud project collection`. New projects suggest both choices and wait for confirmation. Existing projects stay off. Usage events expire after 90 days by default. The managed collector counts events without charging, and crash reporting stays free on every plan. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1985](https://github.com/leptoskit/leptoskit/pull/1985)

#### Crash reports name the functions of a release build

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1961](https://github.com/leptoskit/leptoskit/pull/1961)

A release web build has no function names in it, so a crash report from a browser said `wasm-function[812]`. With this setting, the build writes the names to `dist/function-names`:

```toml
[bundle]
function_names = true
```

Your server sends the file to the analytics service when it starts, with `analytics.send_function_names(&site_root)`. Crash reports then name the functions, and a crash in one function is one issue in every version.

Browsers can't download the names: `leptoskit_axum::static_files` refuses the file. The client grows by about 30 bytes, which say which build it is.

#### The analytics service stores and groups crash reports

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1938](https://github.com/leptoskit/leptoskit/pull/1938)

The analytics service takes crash reports at `POST v1/crashes`, groups the ones with the same cause, and deletes each 90 days after it happened. `LEPTOSKIT_ANALYTICS_CRASH_DAYS` changes how long, and `0` turns crash reports off.

A report can't carry a crash's message, which often quotes what someone was doing. It has no field for free text, and the service refuses a report with a field it doesn't know. An event named `$exception` is refused too, because other libraries put the message in it.

The app's server reads and manages crashes with `crash_issues`, `crash_issue`, `set_crash_status`, and `delete_crash`. Resolving one takes the version with the fix, and it opens again when that version or a newer one crashes the same way.

The service adds two tables, `crash_issues` and `crash_reports`, when it starts.

#### Browsers and servers report their crashes

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1940](https://github.com/leptoskit/leptoskit/pull/1940)

`client::crashes` reports a web app's crashes to the analytics service: panics, errors nothing caught, and failed promises. Nothing is sent until the person agrees. The app decides when to ask, and passes the answer to `set_consent`, which remembers it:

```rust
crashes::init(crashes::Options {
	version: env!("CARGO_PKG_VERSION"),
	route: leptoskit_router::page_pattern::<Route>,
	..crashes::Options::default()
});
```

On a server, `Analytics::report_panics` reports panics in routes and background jobs.

A report says where a crash was and what kind it is, and never its message. The browser sends it without cookies and without the page's address.

#### Page views no longer store the page's address

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1936](https://github.com/leptoskit/leptoskit/pull/1936)

Product analytics kept the full address of every page view, with its query, its title, and the full address of the page someone came from. Those can hold ids, names, and what someone searched for. Now a view says which route was shown, such as `/notes/:note`, and nothing about which note.

Name the route when the client starts:

```rust
web::init(web::Options {
	route: leptoskit_router::page_pattern::<Route>,
	..web::Options::default()
});
```

Until an app does that, its views are counted without a page. The service also drops addresses that arrive from older clients and scripts, so updating the service is enough to stop storing them. A script that records pages sends the route's pattern as `$lk_route`. It is stored as `$pathname`, so saved insights and filters keep working.

**Addresses that are already stored stay as they are.** To remove them, run this on the analytics database. It can't be undone, and top pages from before then are lost. On SQLite:

```sql
UPDATE events SET properties = json_remove(properties, '$."$current_url"', '$."$pathname"', '$."$title"', '$."$referrer"');
UPDATE sessions SET entry_url = '', exit_url = '', entry_pathname = '', exit_pathname = '';
```

On Postgres:

```sql
UPDATE events SET properties = (properties::jsonb - '{$current_url,$pathname,$title,$referrer}'::text[])::text;
UPDATE sessions SET entry_url = '', exit_url = '', entry_pathname = '', exit_pathname = '';
```

One load of a page also counted as two views in an app that uses `leptoskit_router`, because the router rewrites the page's history entry when it starts. A view now counts when the path changes, so changing only the query is no longer a view either. Expect page view counts to fall by about half for such apps, and bounce rates to rise to what they really are.

`Href::pattern` and `leptoskit_router::page_pattern` name a route without its parameters.

### Fixes

#### Analytics charts work on Postgres

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #2011](https://github.com/leptoskit/leptoskit/pull/2011)

An analytics service on Postgres stored events but answered most questions about them with "the database couldn't run a query": trends, funnels, retention, the web overview, the next page of events, and the people behind a chart. They now answer as they do on SQLite, and so do filters on properties and sessions.

Three mistakes are fixed on SQLite too. The web overview can be filtered by an event's property. The events list shows a person's id as a UUID, and its next page no longer skips events that share an instant with the last one.

- **Limit event traffic per Cloud analytics collector.** Each collector instance for an environment accepts 200 events per second with a burst of 2,000 by default. Client and server events share this budget across JSON and binary requests. Replicas have independent budgets. Responses count dropped events in `rate_limited`. The managed writer caps its queue budget at 4 MiB and respects smaller limits. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1990](https://github.com/leptoskit/leptoskit/pull/1990)
- **Limit concurrent HTTP requests to managed analytics.** Managed collectors now ask clients to retry when a collector or its host process is busy. Crash reports keep their own capacity even during large batch or function-name uploads. Request bodies have 30 seconds to arrive once reading starts. Self-hosted collectors are unchanged. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1994](https://github.com/leptoskit/leptoskit/pull/1994)
- **Limit live frame uploads in managed analytics.** Managed collectors now handle up to two concurrent frame uploads to server-sent event sessions per collector and eight per process. Extra uploads receive HTTP 429 with a one-second retry delay, and each upload has 30 seconds to arrive. These slots are separate from live sessions and other requests. Self-hosted collectors are unchanged. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #2003](https://github.com/leptoskit/leptoskit/pull/2003)
- **Limit live sessions in managed analytics.** Managed collectors now allow up to four concurrent dashboard sessions per collector and 32 per process across WebSockets and server-sent events. Additional connections receive HTTP 429 with a one-second retry delay. Existing sessions can still send frames. Self-hosted collectors are unchanged. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1995](https://github.com/leptoskit/leptoskit/pull/1995)
- **Bound queued and live events across Cloud collectors.** Managed collectors in one process share 64 MiB for queued and in-flight event batches and 32 MiB for live event history. Each collector can use up to 4 MiB for each purpose, with smaller configured queue limits respected. A full queue asks clients to retry. A full live tail can omit events from the stream without affecting stored events. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1992](https://github.com/leptoskit/leptoskit/pull/1992)
- **Limit managed analytics storage per project.** Managed analytics defaults to 256 MiB of usage data per project. A write that exceeds the allowance returns HTTP 429. Crash reports, function names and retention cleanup remain available. Managed queued acknowledgements now wait for the storage check. Self-hosted services stay unlimited. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #2009](https://github.com/leptoskit/leptoskit/pull/2009)

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-27)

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

# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.6.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.6.0) (2027-01-02)

### Features

#### Multi-route failover, network metrics, and wire CI gates

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1888](https://github.com/leptoskit/leptoskit/pull/1888)

Adds ranked multi-route live failover with make-before-break upgrades, zero-packet egress IP change tracking, zero-PII APM network metrics, and automated RPC/wire byte-budget and resilience CI gates:

- **`leptoskit_rpc`**: Adds `client::routes` (`RouteKind::{Loopback, Lan, Tailnet, Public, Relay}`, `RouteEndpoint`, `RoutePolicy`, `RoutePreflight`, `PreflightResult`, `RouteMetrics`, `configure_routes`, `configure_routes_with_preflight`) with parallel bounded preflights, `expected_env_id` verification before sending credentials, `https -> http` downgrade refusal, sticky last-working route selection, exponential silence backoff (10 s to 30 min), and 5-minute anti-flap cooldown.
- **`leptoskit_rpc` live client**: Adds a dedicated make-before-break upgrade path on `LiveClient` that probes higher-ranked routes without tearing down the active fallback socket and defers cutover while at-most-once actions or non-resumable streams are active, plus zero-packet `detect_local_egress_ip()`, `EgressIpTracker`, `notify_network_change()`, `MultiRouteClients`, and the deterministic `rpc_wire_bench` example.
- **`leptoskit_apm`**: Adds zero-PII `NetworkEvidence` on `Snapshot` (`rx_bytes`, `tx_bytes`, `decoded_bytes`, `compression_ratio`, `failovers`, `route_upgrades`, `offline_queue_depth`, `offline_queue_max_depth`), recording helpers on `Analytics`, and OTLP metric export preserving `metrics[0]` compatibility.
- **CI (`performance.yml` and `benchmarks/`)**: Adds `benchmarks/scripts/rpc_bench.ts`, unit tests in `benchmarks/tests/rpc_bench_test.ts`, and a fast path-filtered Linux `rpc` job in `.github/workflows/performance.yml` reporting byte budgets and enforcing all zero-violation virtual-clock gates.

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-27)

### Changed

- **No package-specific changes were recorded; `leptoskit_apm` was updated to 0.5.2 as part of group `release`.**

## [0.5.1](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.1) (2026-12-14)

### Fixes

#### Cut Wasm bundle size and runtime overhead across crates

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1466](https://github.com/leptoskit/leptoskit/pull/1466)

Reduces Wasm binary size and runtime overhead across the LeptosKit stack:

- Removes `url` (`idna` / ICU tables) from `leptoskit_router` and `leptoskit_plugin_http` on `wasm32`, and removes `parking_lot` from `leptoskit_reactive` and `leptoskit_web` on `wasm32`.
- Gates `#[track_caller]`, `flight_recorder`, and arena tombstones in `leptoskit_reactive` behind the opt-in `diagnostics` feature, switches `SourceSite::file` to `Cow<'static, str>`, and avoids `Vec` allocations on `Store` field hits.
- Fixes `leptoskit_web` hydration SSR style duplication, latches `lift_splash_after_render`, gates `MemoryDom` out of `wasm32`, fixes `props_changed` / `bindings.text` / allocation-free hydration child walking, and outlines `Pattern::href` and high-fanout `Element` builders.
- Adds a release guest `Tailwind::from_guest_raw` fast path, drops workspace-wide `serde_json/float_roundtrip`, caches `leptoskit_skribble` rough drawings, inlines simple `leptoskit_l10n` plural rules, gates `leptoskit_agent_ui` prompt docs behind `reference`, and tightens `leptoskit_cli` release/guest profiles and `.ttf`/`.otf` precompression.

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-12)

### Features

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

### Features

#### The APM infra plugin is now `[infra.plugins.apm]`

_Owner:_ Ifiok Jr. · _Introduced in:_ [a2c1046](https://github.com/leptoskit/leptoskit/commit/a2c1046eefd13e501c0f9b8b0b0f6b8290ffb285)

Route metrics and product analytics shared the name "analytics". The infra plugin that turns on route metrics, its settings and its command now say `apm`, so "analytics" means product analytics only:

| Before                       | Now                    |
| ---------------------------- | ---------------------- |
| `[infra.plugins.analytics]`  | `[infra.plugins.apm]`  |
| plugin `leptoskit.analytics` | plugin `leptoskit.apm` |
| `LEPTOSKIT_ANALYTICS_*`      | `LEPTOSKIT_APM_*`      |
| `lk infra analytics`         | `lk infra apm`         |

Rename the table in `leptoskit.toml`, and rename `LEPTOSKIT_ANALYTICS_READ_KEY` and `LEPTOSKIT_ANALYTICS_WRITE_KEY` wherever you keep them, such as your CI secrets.

The old names keep working until the next release, and each one prints a warning naming the new one. Setting both tables is an error. Until then, generated deployments also give the app the old variable names, so an app still on the previous `leptoskit_apm` keeps reporting. The generated CI workflow reads each key from its new secret name, or else its old one.

`leptoskit_config::infra::InfraAnalytics` is now `InfraApm`. The old name is a deprecated alias. Read the plugin with `InfraPlugins::apm()`, which takes either table.

### Fixes

- **Compare the fleet's measurements.** `Window`, `HostSample` and `ExportHealth` derive `PartialEq`, so a page model that carries them can be compared. _Owner:_ Ifiok Jr. · _Introduced in:_ [2a3d73d](https://github.com/leptoskit/leptoskit/commit/2a3d73dfcf478704fd3576501b7c98a8ca4eb7a5) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

## [0.3.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.3.0) (2026-11-06)

### Breaking changes

#### leptoskit_analytics: see which routes fail or slow down

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #513](https://github.com/leptoskit/leptoskit/pull/513)

`leptoskit_analytics` keeps bounded, in-memory request and browser measurements for a leptoskit app, so you can see which routes fail or slow down without running a separate observability service.

Enable `analytics` alongside `server` on the `leptoskit` dependency. The `server` feature instruments Axum, continues W3C `traceparent` correlation, and serves a protected JSON evidence API at `/_leptoskit/analytics` plus a same-origin browser module at `/_leptoskit/analytics.mjs`. The browser module honors Global Privacy Control and Do Not Track, and collects no user or session ID, cookie, query string, or page content. Each replica reports its own snapshot; connect the deployment service (`lk console serve`) for durable fleet history, or export OTLP/HTTP metrics.

### Fixes

- **Correct README claims about generated renderers, accessibility, runtime plugin registration, password screens, RPC macros, and interpreter updates.** Share crate summaries with Rust documentation and derive MSRV badges from Cargo through MDT templates, with a documentation drift check. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #515](https://github.com/leptoskit/leptoskit/pull/515)

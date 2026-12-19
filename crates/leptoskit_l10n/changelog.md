# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-19)

### Changed

- **No package-specific changes were recorded; `leptoskit_l10n` was updated to 0.5.2 as part of group `release`.**

## [0.5.1](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.1) (2026-12-14)

### Features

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

### Changed

#### No package-specific changes were recorded; `leptoskit_l10n` was updated to 0.4.0 as part of group `release`.

## [0.3.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.3.0) (2026-11-06)

### Breaking changes

#### leptoskit_l10n: typed translations

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #429](https://github.com/leptoskit/leptoskit/pull/429)

`leptoskit_l10n` provides typed translations in the style of Flutter's `gen_l10n`: locales, negotiation, and plural rules behind a generated messages module.

Messages live in one ARB file per locale; `leptoskit l10n` writes the typed module, and app code calls getters instead of parsing ARB at runtime. It works in SSR, the browser, and native guests.

### Fixes

- **Correct README claims about generated renderers, accessibility, runtime plugin registration, password screens, RPC macros, and interpreter updates.** Share crate summaries with Rust documentation and derive MSRV badges from Cargo through MDT templates, with a documentation drift check. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #515](https://github.com/leptoskit/leptoskit/pull/515)

# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.5.3](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.3) (2026-12-27)

### Changed

- **No package-specific changes were recorded; `leptoskit_plugin_location` was updated to 0.5.3 as part of group `release`.**

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-26)

### Changed

- **No package-specific changes were recorded; `leptoskit_plugin_location` was updated to 0.5.2 as part of group `release`.**

## [0.5.1](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.1) (2026-12-14)

### Changed

- **No package-specific changes were recorded; `leptoskit_plugin_location` was updated to 0.5.1 as part of group `release`.**

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-12)

### Features

#### Opt-in foreground-only mode for the location plugin

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1190](https://github.com/leptoskit/leptoskit/pull/1190)

Apps that only need location while they are in use can now opt in to foreground-only host generation under `[native.plugin-options.location]`:

```toml
[native]
plugins = ["location"]

[native.plugin-options.location]
foreground-only = true
```

When `foreground-only = true` is set, the iOS host requires only `NSLocationWhenInUseUsageDescription` and does not add `location` to `UIBackgroundModes`, and the Android manifest omits `ACCESS_BACKGROUND_LOCATION` and `FOREGROUND_SERVICE_LOCATION` (keeping only `ACCESS_COARSE_LOCATION` and `ACCESS_FINE_LOCATION`). At runtime in a foreground-only host, `request_background_permission` and `start_updates` with `background: true` return `Unavailable` explicitly instead of silently doing nothing or raising an OS exception, while all foreground permission, fix, and update paths work unchanged.

When the setting is omitted (or `foreground-only = false`), generated output and runtime behaviour stay unchanged.

### Fixes

- **Compile the location plugin in generated Android hosts.** The manifest lookup added with foreground-only mode returned the platform's `Array<out String!>` where `Array<String>` was declared, so a generated Android host that selected the location plugin failed to compile. The lookup now copies the declared permissions into an `Array<String>`. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1191](https://github.com/leptoskit/leptoskit/pull/1191)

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

#### Location: continuous background updates

_Owner:_ Ifiok Jr. · _Introduced in:_ [a51c332](https://github.com/leptoskit/leptoskit/commit/a51c332f201e582ab58bcd8fb966cef5405442b9) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`leptoskit_plugin_location` grows from foreground reads into a continuous background stream, the shape a life-logging app needs for a constant record of the owner's location.

`request_background_permission` upgrades the foreground grant exactly as each platform requires: iOS asks for "Always" on top of "When In Use", and Android 10+ requests `ACCESS_BACKGROUND_LOCATION` as its own separate step after the fine-location grant; earlier Android versions grant background access implicitly and the call only reports it. The reply is the background scope on its own, so a denied background with a granted foreground reads as denied without wiping the foreground's accuracy report.

`start_updates(UpdateOptions)` starts continuous updates: an accuracy request (best, navigation or balanced), a distance filter in metres (0–10,000), an interval hint in milliseconds (1–3,600,000), a background flag, and iOS's automatic-pause and background-indicator settings. `stop_updates` stops every source without discarding buffered fixes. `next_updates` is a cancellable wait that returns one batch: the fixes buffered since the last call, oldest first, with a `dropped` count for the fixes the bounded native buffer (64) discarded when it was full. An empty batch means no source is running and nothing is buffered: the stream has ended.

iOS also gains `start_visits`, which buffers each visit as a fix at its coordinate timestamped at arrival and, once the visit ends, at departure, and `start_significant_changes`, the low-power source that relaunches a killed app. Both are `Unavailable` on Android, macOS and the browser. After a relaunch the app must start its sources again at startup; iOS then delivers the event that woke it to the new listener.

Android background updates require the `background` plugin's location-typed foreground service (bit 3 of its service-type mask); `start_updates(background: true)` fails with a clear error when it is not running. iOS background updates require the "Always" grant and the `location` background mode. The plugin's registry metadata now requires the app's `NSLocationWhenInUseUsageDescription` and `NSLocationAlwaysAndWhenInUseUsageDescription` purpose strings, adds `location` to `UIBackgroundModes`, and declares `ACCESS_BACKGROUND_LOCATION` and `FOREGROUND_SERVICE_LOCATION` in the Android manifest.

## [0.3.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.3.0) (2026-11-06)

### Breaking changes

#### leptoskit_plugin_location: foreground location

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #429](https://github.com/leptoskit/leptoskit/pull/429)

`leptoskit_plugin_location` is the leptoskit plugin for foreground location permission and cancellable bounded fixes through CoreLocation, Android LocationManager, or browser Geolocation.

Add `leptoskit_plugin_location` as a direct dependency and select the `location` plugin in `native.plugins`; the generated host discovers it from Cargo metadata, so registration is automatic. Guests enable the `guest` feature and reuse `guest::Location` rather than resolving the plugin on every call. Native reads never prompt; request permission as a separate, intentional action, and the app supplies its usage description and manifest permissions. iOS, macOS, Android, and the browser are supported; Windows and Linux have no location backend yet, and there is no background tracking or geofencing.

### Fixes

- **Correct README claims about generated renderers, accessibility, runtime plugin registration, password screens, RPC macros, and interpreter updates.** Share crate summaries with Rust documentation and derive MSRV badges from Cargo through MDT templates, with a documentation drift check. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #515](https://github.com/leptoskit/leptoskit/pull/515)

# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.6.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.6.0) (2027-01-02)

### Fixes

#### Run local Android apps with apksim

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #2007](https://github.com/leptoskit/leptoskit/pull/2007)

With Google’s Android CLI on an Apple Silicon Mac or x86-64 Linux, `lk dev --platform android` and `lk device boot` can start one APK without a VM. Screenshots, input, snapshots, hot reload and DevTools use the running instance. Use `--android-runtime emulator` for a full Android virtual device.

You can switch projects without shutting down apksim. Starting a different app stops the previous one. Debug Android builds for arm64 on Apple Silicon Macs use mio’s pipe waker so DevTools can finish a hot reload.

`lk test run` runs self-terminating test APKs in apksim. Standalone test programs still need a device or emulator with a shell.

**Breaking Rust API change.** Add `android_runtime: None` to `cli::Command::Dev`, `dev::Options`, `testing::RunArgs`, `device::DeviceCommand::Boot` and `control::Step::StartEmulator`. Wrap an existing boot ID in `Some`, or use `None` for local Android. Handle `inventory::DeviceKind::AndroidApksim` in exhaustive matches.

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-27)

### Features

#### Review the native app on a phone

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1643](https://github.com/leptoskit/leptoskit/pull/1643)

`lk review --phone` builds the native app of both versions for the LeptosKit app on your phone. Scan the code, and the app in your hand switches between before and after when you or the agent do so on the computer, and stays on the screen you were on.

The phone tells the review what it shows. The page follows it from screen to screen, lists what is different there, and outlines it in the native app. Press **Comment** on the computer and tap an element on the phone to say something about it.

Away from your network, `lk review --host my-mac.tail1234.ts.net` puts your computer's Tailscale name in the link. The LeptosKit app takes addresses of a Tailscale network now.

A server that offers development guests can name a DevTools hub with each one, in the `leptoskit-devtools` header (`leptoskit_codepush::dev::HUB_HEADER`). An app reports to it while it runs that guest, through `Reporter::source_to`. It has to be a path on the server the guest came from. Debug builds of an app with the `dev-client` plugin include the reporter.

#### Guided reviews of a change with `lk review`

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1640](https://github.com/leptoskit/leptoskit/pull/1640)

`lk review` runs your app before and after a change, side by side, and shows you around. Both versions are the app itself: tap through either one, and the other follows. The page lists what is different on the screen you have open and outlines it in both.

```sh
lk review --open       # this branch, with the edits you haven't committed
lk review --pr 42      # a pull request, without touching your files
lk review --expose     # also on your phone, with a code to scan
```

Press **Comment** and tap an element to say something about it. An agent gets your words with the element, the screen, and the line of code, through `lk review wait` or the new MCP tools `review_status`, `review_wait`, `review_act`, and `review_plan`. When it changes the code, the page in front of you loads the new build.

A tour says what changed and what to try, step by step. It is a small TOML or JSON file, or a code block marked `leptoskit-review` in a pull request's description.

The new `leptoskit_review` crate holds the tour, the conversation, and the comparison of two element trees. Apps report one more DevTools capability, `Annotations`, and draw labelled outlines when they get `Command::Annotate`.

#### Outline every change in a native app

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1657](https://github.com/leptoskit/leptoskit/pull/1657)

A guided review on a phone outlined one element and said nothing about it. iOS, Android, and macOS apps now outline everything that changed on the screen, up to twelve elements, with the same colors and words as in the browser: "New", "Changed text, background", "Gone after".

A platform host reads what to draw with the new `lk_devtools_overlay`, next to `lk_devtools_highlight`.

#### Lead a guided review from the phone

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1664](https://github.com/leptoskit/leptoskit/pull/1664)

`leptoskit review --phone` now shows a card over the app on your phone, so you don't need the computer beside you. It says what changed at each step and what to try there, switches between **Before** and **After**, and takes comments: press **Comment**, tap an element, and write what should be different. After the last step you can approve the change or ask for more.

**Hide** folds the card away, and it can be dragged to the top of the screen. It follows dark mode and the text size of the phone.

The review decides what the card says and what its buttons do, with the new `Command::Panel` and `Event::Pressed`. The LeptosKit app on your phone needs to be built once with this version.

### Fixes

#### DevTools shows pages the server rendered

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1640](https://github.com/leptoskit/leptoskit/pull/1640)

DevTools showed an empty element tree for an app whose first page came from its server, which includes every app `lk new` makes. The page now carries each element's source line, component, and key after it hydrates, so the tree, the inspector, and picking work there.

New apps also tell DevTools about their router, so the route panel can open a screen. In an app that doesn't, DevTools loads the address instead of refusing. Reloading a page no longer leaves its old session in the list for a minute.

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

#### Drop external Leptos stack in favor of owned runtime

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1220](https://github.com/leptoskit/leptoskit/pull/1220)

Completes the migration of the entire `leptoskit` workspace, CLI templates, examples, and docs off the external upstream Leptos stack (`leptos`, `leptos_axum`, `leptos_meta`, `leptos_router`, `tachys`, `reactive_graph`, `reactive_stores`, `hydration_context`, `any_spawner`, `typed-builder`, `server_fn`):

- **Owned Web & Reactive Core (`leptoskit_web`, `leptoskit_reactive`, `leptoskit`):** Removes the `leptos` feature and `leptos`/`leptos_axum`/`leptos_meta`/`leptos_router` re-exports from `leptoskit`, wiring `web`, `csr`, `hydrate`, `islands`, `ssr`, and `server` directly to `leptoskit_web` and `leptoskit_axum`. Removes the legacy `leptos-bridge` compatibility layer from `leptoskit_reactive` and moves web rendering out of `leptoskit_native` into `leptoskit_web`.
- **Owned Server Functions & Data (`leptoskit_rpc`, `leptoskit_rpc_macros`, `leptoskit_query`, `leptoskit_router`, `leptoskit_auth`, `leptoskit_idp`):** Provides owned `#[server]`, `ServerFn`, `ServerFnError`, HTTP codecs, `ArcAsyncDerived`, `Action`, and `SuspenseContext` with zero dependency on external `leptos` or `any_spawner`.
- **Owned HTML Tooling & UI (`leptoskit_docs`, `leptoskit_db`, `leptoskit_admin*`, `leptoskit_deploy_console`, `leptoskit_cli`):** Ports the docs generator, database studio, admin console, deploy console, project scaffolds (`leptoskit new` / `generate auth`), examples, and benchmarks onto `leptoskit_web` and `leptoskit_reactive`.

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

#### No package-specific changes were recorded; `leptoskit_devtools` was updated to 0.4.0 as part of group `release`.

## [0.3.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.3.0) (2026-11-06)

### Breaking changes

#### leptoskit_devtools: the DevTools agents

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #429](https://github.com/leptoskit/leptoskit/pull/429)

`leptoskit_devtools` contains the agents that report a running app to the local DevTools hub: the web page, the native host, and the Wasm guest.

Under `leptoskit dev`, the CLI starts the hub and these agents open sessions, mirror trees, and carry commands back. Hooks expose the route, named state, forms, and query caches that only the app knows.

### Fixes

- **Correct README claims about generated renderers, accessibility, runtime plugin registration, password screens, RPC macros, and interpreter updates.** Share crate summaries with Rust documentation and derive MSRV badges from Cargo through MDT templates, with a documentation drift check. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #515](https://github.com/leptoskit/leptoskit/pull/515)

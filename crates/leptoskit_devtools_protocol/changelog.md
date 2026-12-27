# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.5.3](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.3) (2026-12-27)

### Changed

- **No package-specific changes were recorded; `leptoskit_devtools_protocol` was updated to 0.5.3 as part of group `release`.**

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-26)

### Features

#### Guided reviews of a change with `lk review`

_Owner:_ Ifiok Jr. · _Introduced in:_ [9dbb975](https://github.com/leptoskit/leptoskit/commit/9dbb9752b553415a562823fd0bd9be99b5faa358)

`lk review` runs your app before and after a change, side by side, and shows you around. Both versions are the app itself: tap through either one, and the other follows. The page lists what is different on the screen you have open and outlines it in both.

```sh
lk review --open       # this branch, with the edits you haven't committed
lk review --pr 42      # a pull request, without touching your files
lk review --expose     # also on your phone, with a code to scan
```

Press **Comment** and tap an element to say something about it. An agent gets your words with the element, the screen, and the line of code, through `lk review wait` or the new MCP tools `review_status`, `review_wait`, `review_act`, and `review_plan`. When it changes the code, the page in front of you loads the new build.

A tour says what changed and what to try, step by step. It is a small TOML or JSON file, or a code block marked `leptoskit-review` in a pull request's description.

The new `leptoskit_review` crate holds the tour, the conversation, and the comparison of two element trees. Apps report one more DevTools capability, `Annotations`, and draw labelled outlines when they get `Command::Annotate`.

#### Lead a guided review from the phone

_Owner:_ Ifiok Jr. · _Introduced in:_ [466f549](https://github.com/leptoskit/leptoskit/commit/466f5492f0413fb74be54c61b188db7a84c37d58)

`leptoskit review --phone` now shows a card over the app on your phone, so you don't need the computer beside you. It says what changed at each step and what to try there, switches between **Before** and **After**, and takes comments: press **Comment**, tap an element, and write what should be different. After the last step you can approve the change or ask for more.

**Hide** folds the card away, and it can be dragged to the top of the screen. It follows dark mode and the text size of the phone.

The review decides what the card says and what its buttons do, with the new `Command::Panel` and `Event::Pressed`. The LeptosKit app on your phone needs to be built once with this version.

## [0.5.1](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.1) (2026-12-14)

### Changed

- **No package-specific changes were recorded; `leptoskit_devtools_protocol` was updated to 0.5.1 as part of group `release`.**

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-12)

### Features

- **Plugin calls say how they failed.** `CallRecord` has a new `error` field: for a plugin call that answered with an error, its message, such as "permission denied". The bridge fills it in, including for an answer that became an error because its grant was revoked, so DevTools shows why a call failed rather than only that it did. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1449](https://github.com/leptoskit/leptoskit/pull/1449)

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

#### No package-specific changes were recorded; `leptoskit_devtools_protocol` was updated to 0.4.0 as part of group `release`.

## [0.3.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.3.0) (2026-11-06)

### Breaking changes

#### leptoskit_devtools_protocol: the DevTools wire format

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #429](https://github.com/leptoskit/leptoskit/pull/429)

`leptoskit_devtools_protocol` holds the versioned serde messages shared by the DevTools agents, hub, interface, and MCP tools.

It has no platform code: the browser, native host, guest, and front end all speak the same protocol. A version mismatch is refused and both versions are named.

### Fixes

- **Correct README claims about generated renderers, accessibility, runtime plugin registration, password screens, RPC macros, and interpreter updates.** Share crate summaries with Rust documentation and derive MSRV badges from Cargo through MDT templates, with a documentation drift check. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #515](https://github.com/leptoskit/leptoskit/pull/515)

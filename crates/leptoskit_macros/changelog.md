# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-12)

### Features

#### Add Props, slot, Store, Patch, island, and lazy macros

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1162](https://github.com/leptoskit/leptoskit/pull/1162)

Adds the core component, props, slots, store, and code-splitting macros to `leptoskit_macros` and re-exports them through `leptoskit`:

- `#[derive(Props)]` generates compile-time-checked builders for explicit prop structs with required/optional/default/`into`/single & repeated `#[prop(slot)]` fields and `.child(...)`/`.children(...)` helpers without `typed-builder`.
- `#[slot]` declares Leptos-style slot structs with typed builders and the `Slot` marker trait.
- `#[component]` supports uppercase explicit prop-struct components (`fn Card(props: CardProps)` and destructured `fn Card(CardProps { .. }: CardProps)`), `#[component(props)]`, `#[component(island)]`, `#[component(island, lazy)]`, and the `#[island]` shorthand.
- `#[derive(Store)]` and `#[derive(Patch)]` target `leptoskit_reactive::store` for zero-capture `Subfield` getters and path-minimal `.patch(next)` diffing.
- `#[lazy]` provides unified fallible-by-default Wasm code splitting through `wasm_split_helpers` (`leptoskit::split::SplitLoaderError`).

#### Remove `rstml` and `leptoskit::view!` in favor of builders

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1168](https://github.com/leptoskit/leptoskit/pull/1168)

- Removes `rstml`, `proc-macro2-diagnostics`, and the `leptoskit::view!` markup macro from `leptoskit_macros`, `leptoskit`, `leptoskit_fmt`, `leptoskit_lint`, and `leptoskit_docs`.
- Converts all workspace examples, tests, playground starters, and documentation snippets to typed uppercase builder calls (`View()`, `Text(…)`, `Button(…)`, `#[component]`, `#[derive(Props)]`, and `#[slot]`).
- Simplifies `leptoskit_fmt` to delegate directly to parallel cached `rustfmt` with no markup parser.
- Defaults `[lint] markup` in `leptoskit_config` to `"builder"` and replaces `rstml` in `leptoskit_lint` with a lightweight `proc_macro2` root-tag check.

## [0.4.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.4.0) (2026-12-02)

### Changed

#### No package-specific changes were recorded; `leptoskit_macros` was updated to 0.4.0 as part of group `release`.

## [0.3.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.3.0) (2026-11-06)

### Breaking changes

#### leptoskit_macros: view!

and #[component]

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #429](https://github.com/leptoskit/leptoskit/pull/429)

`leptoskit_macros` provides the `view!` markup macro and `#[component]` attribute that expand into the same builders a hand-written tree uses.

Use them through `leptoskit::prelude`. The macro parses rstml markup and emits builder calls, so markup and builder code produce one element tree and neither is a second-class path.

### Fixes

- **Correct README claims about generated renderers, accessibility, runtime plugin registration, password screens, RPC macros, and interpreter updates.** Share crate summaries with Rust documentation and derive MSRV badges from Cargo through MDT templates, with a documentation drift check. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #515](https://github.com/leptoskit/leptoskit/pull/515)

# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-05)

### Breaking changes

#### Drop external Leptos stack in favor of owned runtime

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1220](https://github.com/leptoskit/leptoskit/pull/1220)

Completes the migration of the entire `leptoskit` workspace, CLI templates, examples, and docs off the external upstream Leptos stack (`leptos`, `leptos_axum`, `leptos_meta`, `leptos_router`, `tachys`, `reactive_graph`, `reactive_stores`, `hydration_context`, `any_spawner`, `typed-builder`, `server_fn`):

- **Owned Web & Reactive Core (`leptoskit_web`, `leptoskit_reactive`, `leptoskit`):** Removes the `leptos` feature and `leptos`/`leptos_axum`/`leptos_meta`/`leptos_router` re-exports from `leptoskit`, wiring `web`, `csr`, `hydrate`, `islands`, `ssr`, and `server` directly to `leptoskit_web` and `leptoskit_axum`. Removes the legacy `leptos-bridge` compatibility layer from `leptoskit_reactive` and moves web rendering out of `leptoskit_native` into `leptoskit_web`.
- **Owned Server Functions & Data (`leptoskit_rpc`, `leptoskit_rpc_macros`, `leptoskit_query`, `leptoskit_router`, `leptoskit_auth`, `leptoskit_idp`):** Provides owned `#[server]`, `ServerFn`, `ServerFnError`, HTTP codecs, `ArcAsyncDerived`, `Action`, and `SuspenseContext` with zero dependency on external `leptos` or `any_spawner`.
- **Owned HTML Tooling & UI (`leptoskit_docs`, `leptoskit_db`, `leptoskit_admin*`, `leptoskit_deploy_console`, `leptoskit_cli`):** Ports the docs generator, database studio, admin console, deploy console, project scaffolds (`leptoskit new` / `generate auth`), examples, and benchmarks onto `leptoskit_web` and `leptoskit_reactive`.

### Features

#### Remove `rstml` and `leptoskit::view!` in favor of builders

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1168](https://github.com/leptoskit/leptoskit/pull/1168)

- Removes `rstml`, `proc-macro2-diagnostics`, and the `leptoskit::view!` markup macro from `leptoskit_macros`, `leptoskit`, `leptoskit_fmt`, `leptoskit_lint`, and `leptoskit_docs`.
- Converts all workspace examples, tests, playground starters, and documentation snippets to typed uppercase builder calls (`View()`, `Text(…)`, `Button(…)`, `#[component]`, `#[derive(Props)]`, and `#[slot]`).
- Simplifies `leptoskit_fmt` to delegate directly to parallel cached `rustfmt` with no markup parser.
- Defaults `[lint] markup` in `leptoskit_config` to `"builder"` and replaces `rstml` in `leptoskit_lint` with a lightweight `proc_macro2` root-tag check.

## [0.4.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.4.0) (2026-12-02)

### Features

#### CanvistEditor: a place for a canvist text editor

_Owner:_ Ifiok Jr. · _Introduced in:_ [5c71502](https://github.com/leptoskit/leptoskit/commit/5c71502b830239c1bcbf9301497142aa2003aa9a) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`CanvistEditor(id)` is a new element, with its own `NativeKind::CanvistEditor`, that marks where a [canvist](https://github.com/canvist/canvist) text editor shows. The app owns the editor through a state handle and gives the element the handle's id, so the document never travels through props. `placeholder`, `read_only`, and an accessible label work as on a `TextArea`, and the element must have a name like any text field.

This change adds only the place. On the web the element renders an empty `<div data-lk-canvist-editor="id">` that the editor's host looks for, and a server-rendered page names the browser's own editor on it when it hydrates; the host is the experimental, unpublished `leptoskit_canvist` crate, and the `leptoskit` component that joins the two comes next. macOS, iOS, Android, Linux, and Windows show an empty view, the terminal a dim block, and the watch surfaces refuse the element. The Swift and Kotlin renderers that generated apps use show an empty view too; the Swift ones used to stop on a kind they did not know.

The wire name is `canvist_editor`, appended last in the wire kind table, so existing codes keep their meaning.

- **Generate llms.txt, llms-full.txt, and Markdown chapters.** `leptoskit_docs::Site::build` now emits `llms.txt` (structured chapter index), `llms-full.txt` (concatenated single-file reference), and cleaned `.md` chapter copies beside each HTML page. The site packager and Axum router expose `/llms.txt` and `/llms-full.txt` at the domain root as well as under `/docs/`, and `skills/leptoskit` now ships a `references/platforms.md` catalog for coding agents. _Owner:_ Ifiok Jr. · _Introduced in:_ [42d6745](https://github.com/leptoskit/leptoskit/commit/42d6745bd392ec5ba225794fc9fbd8f7ca2c434f) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### TextArea: a field for several lines of text

_Owner:_ Ifiok Jr. · _Introduced in:_ [ce9d470](https://github.com/leptoskit/leptoskit/commit/ce9d470863cd327cdd87a36a12738c0fd356986c) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`TextArea()` is a new component, with its own `NativeKind::TextArea`, for notes, comments and messages. Enter adds a line instead of submitting, long lines wrap, and the field scrolls its own content. It is controlled like `TextInput`: `on_change` receives the proposed text with lines separated by `\n`, and `placeholder`, `read_only`, `max_length`, `capitalize`, `autocorrect` and `autocomplete` apply. It never raises `Submit`.

The web renders a `<textarea>`; macOS an `NSTextView` in an `NSScrollView`; iOS a `UITextView`; Android a multi-line `EditText`; Linux a `gtk::TextView` in a `gtk::ScrolledWindow`; Windows a multi-line `EDIT` control; the terminal a wrapping editor with line-wise arrow keys. The Swift and Kotlin renderers that generated apps use draw it too. GTK and Windows show no placeholder, and HarmonyOS and the watch surfaces do not draw the component.

`aria_multiline(true)` on a `TextInput` or `PasswordInput` now fails validation, because a single-line field that calls itself multi-line misreports itself to assistive technology. Use `TextArea` instead.

### Fixes

- **Social images accept absolute URLs.** `Site::social_image` uses an absolute URL as it is instead of joining it onto the site's address, so a docs site can serve its social card from object storage. A relative path still joins the site URL as before. The leptoskit docs host their social card on Backblaze, which keeps the image out of the repository. _Owner:_ Ifiok Jr. · _Introduced in:_ [8f27e1f](https://github.com/leptoskit/leptoskit/commit/8f27e1f4cb00fc54c8b749d537b3bf8a31bd535d) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### Modal and Popover show content above the screen

_Owner:_ Ifiok Jr. · _Introduced in:_ [08a70cb](https://github.com/leptoskit/leptoskit/commit/08a70cb0dbd8a153b2b8eb285099920fb6d2252c) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`Modal(open)` blocks the screen until it is answered, and `Popover(anchor, open)` hangs from the element with that `id`. Both stay in the tree while closed. `.on_dismiss(...)` hears Escape and a press outside as a request to close, and the overlay closes when the next build says so. `.initial_focus(id)` names what takes focus on opening, and `.placement(Placement::BelowEnd)` picks a popover's side. In `view!` they are `<Modal open=…>` and `<Popover anchor=… open=…>`.

On the web a `Modal` is a `<dialog>` opened with `showModal()` and a `Popover` uses the `popover` attribute, so the browser supplies the top layer, the inert page, the focus trap and focus restore. The terminal draws overlays last, keeps Tab inside an open modal, and gives focus back on close.

macOS, iOS, Android, Linux and Windows draw an overlay as a layer in the right place for now. Nothing asks to dismiss it there, focus is not moved or kept inside, and a parent that clips or scrolls cuts it off.

For backend authors: `NativeKind` gains `Modal` and `Popover`, `NativeEvent` gains `Dismiss`, and `NativeProps` gains `overlay`. A backend that returns `true` from the new `NativeBackend::presents_overlays` is told the real kinds and given open overlays' frames in viewport coordinates. Every other backend is given a `View` with a frame relative to its parent. The guest event ABI gains kind 9 (dismiss), and the bridge event codes gain 10.

## [0.3.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.3.0) (2026-11-06)

### Breaking changes

#### leptoskit_docs: documentation sites

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #429](https://github.com/leptoskit/leptoskit/pull/429)

`leptoskit_docs` turns Markdown with leptos components into a static site with navigation, search, highlighting, and checked links.

The leptoskit book is built with it, and apps can use the same generator for their own docs. It is MDX-shaped but Rust-native: components are leptos components, and mistakes fail the build with a location.

### Fixes

- **Correct README claims about generated renderers, accessibility, runtime plugin registration, password screens, RPC macros, and interpreter updates.** Share crate summaries with Rust documentation and derive MSRV badges from Cargo through MDT templates, with a documentation drift check. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #515](https://github.com/leptoskit/leptoskit/pull/515)

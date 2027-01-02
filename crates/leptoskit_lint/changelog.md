# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.6.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.6.0) (2027-01-02)

### Features

- **Add lk cms CLI, MCP tools, and slot inventory.** Adds the `lk cms` command group (`init`, `audit`, `list`, `get`, `set`, `publish`, `rollback`, `export`, `import`), six developer MCP tools (`cms_audit`, `cms_list`, `cms_get`, `cms_set_draft`, `cms_publish`, `cms_rollback`) in `lk mcp`, and `leptoskit_lint::discover_cms_slots` for pre-deploy typed-slot audits and orphaned store-key detection. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1924](https://github.com/leptoskit/leptoskit/pull/1924)

#### Add `[cms]` settings, CMS lint rules, and an agent skill

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1918](https://github.com/leptoskit/leptoskit/pull/1918)

Adds the `[cms]` configuration table (`mode`, `studio_enabled`, `studio_path`, `space`, `locales`, `default_locale`, `strict_keys`, `[cms.workflow]`, `[cms.media]`, `[cms.cache]` with `default_freshness` / `client_persist` / `loading_delay_ms` / `live_only_slots`, `[cms.environments]`, and `[cms.sites.<name>]`) with full validation and updated JSON Schema contracts (`leptoskit.v0.schema.json`).

Adds four pre-deploy CMS content-safety rules to `leptoskit lint`:

- `cms_no_raw_key` (elevated to `deny` when `[cms] strict_keys = true`): rejects raw magic-string slot keys and directs authors to typed `#[derive(cms::Slots)]` enum variants.
- `cms_unused_slot`: cross-file check flagging declared `#[derive(cms::Slots)]` variants never referenced anywhere in the project.
- `cms_deprecated_slot`: flags references to deprecated slot variants before deployment.
- `cms_missing_fallback`: requires `.fallback(...)`, `.empty_if_unpublished()`, `#[cms(fallback = "...")]`, or (for `live-only` slots) `.unavailable(...)` / `.pending(...)` on CMS slot, image, region, zone, and document views.

Updates the public documentation (`guide/48-cms.md`, `guide/03-configuration.md`, `guide/23-linting.md`) and embeds the new `cms-and-content` reference inside `lk skill`.

#### Audit a project with `lk verify audit`

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1796](https://github.com/leptoskit/leptoskit/pull/1796)

Add anti-obfuscation lint rules, project safety auditor (`lk verify audit`), verification MCP tools, and agent auditing skill reference:

- `leptoskit_lint`: implements six opt-in anti-obfuscation rules (`no_dynamic_eval`, `no_opaque_inline_js`, `no_unpinned_external_assets`, `no_raw_env_secret`, `no_response_cloaking`, `no_opaque_build_script`) wired to `[lint].auditability`, plus the explicit `AuditMachine` project auditor (`audit_project`) that cross-checks `Cargo.lock` telemetry crates against `[verify.capabilities].tracking`.
- `leptoskit_cli`: adds `lk verify audit`, adds four verification MCP tools (`verify_live_site`, `verify_deployment_policy`, `audit_project_safety`, `verify_receipt`), and embeds the new `verification-and-auditing` reference in `lk skill`.

### Fixes

- **Speed up verification auditing, crypto, and live checks.** Fuses parallel directory walking with per-file auditing in `leptoskit_lint`, adds an ASCII SIMD pre-filter with localized escape decoding, and introduces a zero-allocation Rust lexical `unsafe` counter that skips full `syn` parsing on `unsafe`-only files with automatic fallback. Eliminates intermediate heap allocations across `leptoskit_codepush` Merkle proof verification, manifest digesting, and HTTP receipts, uses zero-copy `HeaderValue` transfer in `leptoskit_axum` and zero-allocation `HashMap` origin lookups in `leptoskit_cloud`, collapses `lk verify live` into two network RTTs, and overlaps local workspace auditing with remote live probes in `lk verify score`. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1893](https://github.com/leptoskit/leptoskit/pull/1893)
- **Speed up audit pre-filtering and receipt verification.** Replaces multi-pass `RegexSet` pre-filtering in `leptoskit_lint` with a single-pass Teddy SIMD scanner and in-place call-site guards for `build.rs`, `RawHtml::trusted`, `.attr`, `env::var`, and doc-comment lines, cutting full-workspace release auditing by another ~1.5x with exact `syn` AST parity. Adds zero-clone `ReceiptMachine::into_report` and direct byte-slice RFC 9421 signature formatting in `leptoskit_codepush`. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1897](https://github.com/leptoskit/leptoskit/pull/1897)
- **Speed up full-stack verification and auditing.** `MerkleLog` now maintains an aligned power-of-two subtree cache so root hashes, inclusion proofs, and consistency proofs run in O(log N) time with wire-identical serialization. `leptoskit_lint::audit_project` and `audit_project_with_signals` parallelize Rust file scanning with Rayon, combine anti-obfuscation and `unsafe` walks, and use a sound pre-filter with single-pass Trust Score signal collection. `leptoskit_axum` and `leptoskit_cloud` serve verification endpoints as pre-serialized zero-copy `Bytes`, and `lk verify live`, `lk verify score`, and bundle hashing parallelize independent HTTP fetches and SHA-256/SHA-384 hashing. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1885](https://github.com/leptoskit/leptoskit/pull/1885)

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-27)

### Changed

- **No package-specific changes were recorded; `leptoskit_lint` was updated to 0.5.2 as part of group `release`.**

## [0.5.1](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.1) (2026-12-14)

### Changed

- **No package-specific changes were recorded; `leptoskit_lint` was updated to 0.5.1 as part of group `release`.**

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-12)

### Features

#### Add --workspaces and --suggest-components to lint

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1324](https://github.com/leptoskit/leptoskit/pull/1324) · _Closed issues:_ [#636](https://github.com/leptoskit/leptoskit/issues/636), [#644](https://github.com/leptoskit/leptoskit/issues/644)

- Add `leptoskit_lint::discover_projects` and `leptoskit lint --workspaces` (plus `leptoskit-lint --workspaces`) to discover every `leptoskit.toml` under a monorepo root, apply each project's own `[lint]` config, and print one aggregated summary for CI.
- Add `leptoskit_lint::suggest_components` and `--suggest-components` to list `snake_case` free functions returning views (`IntoView`, `AnyView`, `Element`, `Fragment`) alongside their suggested PascalCase `#[component]` names and any borrowed parameters, while skipping `impl` trait methods such as `LazyRoute::view`.

#### Remove `rstml` and `leptoskit::view!` in favor of builders

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1168](https://github.com/leptoskit/leptoskit/pull/1168)

- Removes `rstml`, `proc-macro2-diagnostics`, and the `leptoskit::view!` markup macro from `leptoskit_macros`, `leptoskit`, `leptoskit_fmt`, `leptoskit_lint`, and `leptoskit_docs`.
- Converts all workspace examples, tests, playground starters, and documentation snippets to typed uppercase builder calls (`View()`, `Text(…)`, `Button(…)`, `#[component]`, `#[derive(Props)]`, and `#[slot]`).
- Simplifies `leptoskit_fmt` to delegate directly to parallel cached `rustfmt` with no markup parser.
- Defaults `[lint] markup` in `leptoskit_config` to `"builder"` and replaces `rstml` in `leptoskit_lint` with a lightweight `proc_macro2` root-tag check.

#### Retained Canvas element, LK2D protocol & WebGL2 portability

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1383](https://github.com/leptoskit/leptoskit/pull/1383)

- Add `NativeKind::Canvas`, `Element::canvas(CanvasId)`, and the `Canvas(CanvasId)` component builder (rendering `<canvas data-lk-canvas="id">` on web with accessible `role="img"` / `aria-label` or `aria-hidden` semantics), plus the `canvas` and `canvas-renderer` features on `leptoskit`.
- Add the compact binary `LK2D` retained display-list protocol (`CanvasId`, `PathId`, `ImageId`, `PictureId`, `CanvasOp`, `RetainedCanvas`, `encode_ops`/`decode_ops`) and `CanvasHub` sharing `leptoskit_gpu::GpuHub::global()`.
- Replace storage buffers in `leptoskit_canvas/src/shader.wgsl` with a universal `Rgba32Float` 2D paint texture, switch stencil attachments to `Depth24PlusStencil8` with dynamic `1×`/`4×` MSAA probing, and validate shader translation across MSL, SPIR-V, HLSL, and GLSL ES 3.0 (WebGL2) via `naga`.
- Add a reusable `TessellatorPool` with a collision-free bounded LRU path tessellation cache, hardware `set_scissor_rect` fast-path and culling for axis-aligned rectangular clips, clip-bounded layer texture allocation and compositing, final-pass `StoreOp::Discard` for TBDR GPUs, and render-pass state deduplication.

### Fixes

#### Overhaul docs, MDT reuse, offline CLI skill, and site

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1438](https://github.com/leptoskit/leptoskit/pull/1438)

- Embed the complete `leptoskit` agent skill (root `SKILL.md` plus all 13 domain references) directly inside `leptoskit_cli`, adding offline `lk skill list`, `lk skill show <topic>`, and `lk skill install`, alongside agent-discoverable `lk --help` output.
- Upgrade `leptoskit_docs` with breadcrumb navigation, Copy Markdown / View Markdown / `llms.txt` page actions, language-labelled code block headers with non-overlapping Copy controls, collapsible nested sidebar branches, a mobile collapsible table of contents, a single-pass search highlighter fix, quick-jump search links, and Latin font subset loading (39 KB vs. 616 KB initial font transfer).
- Unify all 191 crate READMEs, crate `//!` module docs, root `readme.md`, public book chapters, and agent skill references under single-source MDT templates (`.templates/*.t.md`), removing migration guides and outdated version notes across the documentation.
- Fix `leptoskit_lint` to walk closures, iterators, conditionals, and non-tree arguments inside builder trees so nested lint violations (such as missing `Image` accessibility labels) are caught reliably.
- Preserve custom AI client deeplink schemes (such as `cursor://` and `vscode:`) in `leptoskit_mcp_ui::ConnectAi` when an explicit `.on_open_url(...)` handler is attached.

- **The lint knows the Form and HiddenInput components.** `Form` and `HiddenInput` are on the lint's list of built-in components, so the rules treat them like `View` and `Button` instead of as unknown names. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1349](https://github.com/leptoskit/leptoskit/pull/1349)

## [0.4.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.4.0) (2026-12-02)

### Features

#### CanvistEditor: a place for a canvist text editor

_Owner:_ Ifiok Jr. · _Introduced in:_ [5c71502](https://github.com/leptoskit/leptoskit/commit/5c71502b830239c1bcbf9301497142aa2003aa9a) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`CanvistEditor(id)` is a new element, with its own `NativeKind::CanvistEditor`, that marks where a [canvist](https://github.com/canvist/canvist) text editor shows. The app owns the editor through a state handle and gives the element the handle's id, so the document never travels through props. `placeholder`, `read_only`, and an accessible label work as on a `TextArea`, and the element must have a name like any text field.

This change adds only the place. On the web the element renders an empty `<div data-lk-canvist-editor="id">` that the editor's host looks for, and a server-rendered page names the browser's own editor on it when it hydrates; the host is the experimental, unpublished `leptoskit_canvist` crate, and the `leptoskit` component that joins the two comes next. macOS, iOS, Android, Linux, and Windows show an empty view, the terminal a dim block, and the watch surfaces refuse the element. The Swift and Kotlin renderers that generated apps use show an empty view too; the Swift ones used to stop on a kind they did not know.

The wire name is `canvist_editor`, appended last in the wire kind table, so existing codes keep their meaning.

#### TextArea: a field for several lines of text

_Owner:_ Ifiok Jr. · _Introduced in:_ [ce9d470](https://github.com/leptoskit/leptoskit/commit/ce9d470863cd327cdd87a36a12738c0fd356986c) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`TextArea()` is a new component, with its own `NativeKind::TextArea`, for notes, comments and messages. Enter adds a line instead of submitting, long lines wrap, and the field scrolls its own content. It is controlled like `TextInput`: `on_change` receives the proposed text with lines separated by `\n`, and `placeholder`, `read_only`, `max_length`, `capitalize`, `autocorrect` and `autocomplete` apply. It never raises `Submit`.

The web renders a `<textarea>`; macOS an `NSTextView` in an `NSScrollView`; iOS a `UITextView`; Android a multi-line `EditText`; Linux a `gtk::TextView` in a `gtk::ScrolledWindow`; Windows a multi-line `EDIT` control; the terminal a wrapping editor with line-wise arrow keys. The Swift and Kotlin renderers that generated apps use draw it too. GTK and Windows show no placeholder, and HarmonyOS and the watch surfaces do not draw the component.

`aria_multiline(true)` on a `TextInput` or `PasswordInput` now fails validation, because a single-line field that calls itself multi-line misreports itself to assistive technology. Use `TextArea` instead.

### Fixes

- **Builder lint keeps the SSR shell; apps pin Rust.** `markup = "builder"` no longer reports ordinary HTML tags in the SSR document `shell` (`<html>`, `<head>`, …)—only leptoskit component trees. The agent skill and linting guide say the same. Deploy generation names `--sdk-path` when a path dependency sits outside the workspace. (New apps already pin `rust-toolchain.toml` from the matching scaffold work.) _Owner:_ Ifiok Jr. · _Introduced in:_ [d6f5489](https://github.com/leptoskit/leptoskit/commit/d6f5489be53cd5b202bfd0f8476839a9ce508d41) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **`lk lint` knows the plugin surface tags.** `lk lint` now counts the plugin surfaces `Video`, `Camera`, `Map`, and `LivePhoto` among leptoskit's built-in components, so the markup-style rule checks trees that use them like any other built-in tag. _Owner:_ Ifiok Jr. · _Introduced in:_ [b4efffc](https://github.com/leptoskit/leptoskit/commit/b4efffc4eb47c86b523454bfc2508c0fcd97a1e1) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### Modal and Popover show content above the screen

_Owner:_ Ifiok Jr. · _Introduced in:_ [08a70cb](https://github.com/leptoskit/leptoskit/commit/08a70cb0dbd8a153b2b8eb285099920fb6d2252c) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`Modal(open)` blocks the screen until it is answered, and `Popover(anchor, open)` hangs from the element with that `id`. Both stay in the tree while closed. `.on_dismiss(...)` hears Escape and a press outside as a request to close, and the overlay closes when the next build says so. `.initial_focus(id)` names what takes focus on opening, and `.placement(Placement::BelowEnd)` picks a popover's side. In `view!` they are `<Modal open=…>` and `<Popover anchor=… open=…>`.

On the web a `Modal` is a `<dialog>` opened with `showModal()` and a `Popover` uses the `popover` attribute, so the browser supplies the top layer, the inert page, the focus trap and focus restore. The terminal draws overlays last, keeps Tab inside an open modal, and gives focus back on close.

macOS, iOS, Android, Linux and Windows draw an overlay as a layer in the right place for now. Nothing asks to dismiss it there, focus is not moved or kept inside, and a parent that clips or scrolls cuts it off.

For backend authors: `NativeKind` gains `Modal` and `Popover`, `NativeEvent` gains `Dismiss`, and `NativeProps` gains `overlay`. A backend that returns `true` from the new `NativeBackend::presents_overlays` is told the real kinds and given open overlays' frames in viewport coordinates. Every other backend is given a `View` with a frame relative to its parent. The guest event ABI gains kind 9 (dismiss), and the bridge event codes gain 10.

## [0.3.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.3.0) (2026-11-06)

### Breaking changes

#### leptoskit_lint: project conventions

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #429](https://github.com/leptoskit/leptoskit/pull/429)

`leptoskit_lint` contains the rules behind `leptoskit lint`: components carry `#[component]`, and component trees follow the markup style `leptoskit.toml` selects.

rustc and clippy check Rust; these rules check the conventions a leptoskit project relies on, with diagnostics that name the file, line, and fix.

### Fixes

- **Correct README claims about generated renderers, accessibility, runtime plugin registration, password screens, RPC macros, and interpreter updates.** Share crate summaries with Rust documentation and derive MSRV badges from Cargo through MDT templates, with a documentation drift check. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #515](https://github.com/leptoskit/leptoskit/pull/515)

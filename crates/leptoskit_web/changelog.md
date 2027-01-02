# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.6.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.6.0) (2027-01-02)

### Features

#### Verify a live site with `lk verify live`

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1795](https://github.com/leptoskit/leptoskit/pull/1795)

Add end-to-end live web verification, Subresource Integrity (SRI), strict CSP, well-known verification routes, and RFC 9421 / RFC 9530 signed HTTP receipts:

- `leptoskit_codepush::verify::receipts`: `wasm32`-compatible RFC 9530 `Content-Digest` and RFC 9421 Ed25519 HTTP Message Signatures with request-nonce binding and the explicit fail-closed `ReceiptMachine` state machine.
- `leptoskit_web`: Subresource Integrity (`integrity="sha384-..."`, `crossorigin="anonymous"`, and SRI-checked Wasm `fetch`) on `ShellOptions`, plus the deterministic strict `ContentSecurityPolicy` builder.
- `leptoskit_axum`: `verification_router` serving `/.well-known/leptoskit/*`, `strict_csp_from_capabilities` / `strict_csp_layer`, and `signed_receipts_middleware` (`ReceiptSigner`).
- `leptoskit_cli`: `lk verify live <origin>` verifying signed policies, Merkle transparency proofs, live served frontend asset hashes, HTML CSP/SRI posture, capability manifests, and signed HTTP receipts.

### Fixes

#### Default Axum compression, smart static caching, and web SSR

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1898](https://github.com/leptoskit/leptoskit/pull/1898)

Turns on dynamic Brotli/Gzip compression and tuned HTTP/2 windows by default for Axum servers, upgrades static and SPA caching, shrinks SSR HTML/CSS/hydration payloads, adds LIS keyed DOM reconciliation, and re-exports `leptoskit::wire`:

- **`leptoskit_axum`**: Auto-mounts `compression_layer()` in `serve_listener_with` (skipping `1xx`/`204`/`304`, `Content-Digest`, and already-compressed responses), configures 2 MiB stream / 4 MiB connection / 64 KiB frame HTTP/2 windows, adds `is_content_hashed_asset` + `StaticCacheControl` (`immutable` for hashed assets, `must-revalidate` for unhashed assets), and upgrades `SpaFallback` to async cached `index.html` + `.br`/`.gz` serving with weak `ETag`, `304`, and `HEAD` body suppression.
- **`leptoskit_web`**: Embeds non-string JSON hydration payloads directly without double-encoding/`\"` escaping (with backward-compatible zero-dependency parsing in `dom.rs`), omits duplicate inline Tailwind CSS on SSR when `static_tailwind` is enabled, deduplicates multi-native stylesheets, trims CSS `f32` precision noise to 4 decimal places, caches release `theme_head` reads via `OnceLock`, uses `O(N log N)` LIS keyed list reconciliation, and batches overlay layout reads/writes with rAF-throttled scroll teardown.
- **`leptoskit` and `leptoskit_cli`**: Re-exports `leptoskit_wire` as `leptoskit::wire` (`wire` and `rpc` features), routes `leptoskit serve` proxies through `leptoskit_axum::serve_listener`, and applies `CARGO_PROFILE_RELEASE_PANIC=abort` and `CARGO_PROFILE_RELEASE_STRIP=symbols` (preserving build-override strip safety) on default release Wasm builds.

#### Show styled text runs under a strict style policy

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1863](https://github.com/leptoskit/leptoskit/pull/1863)

Runs of a paragraph, `Text("").spans([…])`, looked plain in a browser when the site's policy has `style-src-attr 'none'`, because they carried a `style` attribute and that policy ignores those. A styled run now has a class with a rule in the page's stylesheet, as every other element does, and runs that look the same share one rule. Links in a run and the check of their addresses are as they were.

A stylesheet of your own that is more specific than one class, such as `.article a { color: … }`, now wins over the colour of a run, as it does for any other element.

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-27)

### Features

#### Lay out right-to-left languages from the root

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1564](https://github.com/leptoskit/leptoskit/pull/1564)

Set the direction once, on the outermost element, and everything inside follows: `View().direction(l10n.locale().direction())`. Before, an Arabic or Hebrew screen had to set `Direction::Rtl` on every element. `Locale::direction` says which way a language runs.

Tailwind's logical utilities work on every platform: `ms-*`, `me-*`, `ps-*`, `pe-*`, `start-*`, `end-*`, `border-s`, `border-e`, and `rounded-s`, `-e`, `-ss`, `-se`, `-es`, `-ee`. The `ltr:` and `rtl:` variants apply a class in one direction only.

On the web, an element that sets its direction gets the HTML `dir` attribute instead of the CSS `direction` property.

`Direction` is in the prelude, and has a third value, `Inherit`, and it is the default. A `match` over it needs one more arm; `Direction::is_rtl` is usually shorter.

#### Say which language a screen is in

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1634](https://github.com/leptoskit/leptoskit/pull/1634)

`Element::language` names the language of an element and everything inside it, so a screen reader speaks Arabic with an Arabic voice instead of an English one. Set it on the outermost element, beside the direction:

```rust
View().language(l10n.locale()).direction(l10n.locale().direction())
```

On the web it is HTML's `lang` attribute, and the outermost element's is also the `lang` of a server-rendered page. VoiceOver and TalkBack get it in generated iOS and Android apps. Words in another language can name their own.

#### Tooltips, hover styles and right-clicks in desktop windows

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1533](https://github.com/leptoskit/leptoskit/pull/1533)

- `Element::tooltip("Rename")` shows the platform's own tooltip: `title` in a browser, and the system tooltip in macOS, Windows, and Linux windows.
- `hover:` classes now apply in macOS, Windows, and Linux windows, as they do on the web. The window restyles the element itself, so moving the pointer never runs the app. `NativeSurface::hover` and `NativeSurface::hovered` do the same for a custom host.
- `Element::on_hover` and `Element::on_context_menu` report from macOS, Windows, and Linux windows, which ignored them before. On Windows the menu key reports as well, and on a Mac so does a Control-click.
- `DirectHost` now applies `active:` and `hover:` classes too, and `WidgetTester` has `hover` and `leave`.
- Only elements that use one of these are tracked (`RareProps::tracks_hover`, `tracks_context_menu`, and `tooltip`), and phones and watches are never sent them.

#### Mirror controls, grids, and sideways scrolling

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1567](https://github.com/leptoskit/leptoskit/pull/1567)

In a right-to-left language, sliders and progress bars fill from the right on every platform, the web's `Switch` turns on towards the left, and the left arrow key raises a slider. Grids place their columns from the right on native platforms, as they do in a browser.

A sideways `ScrollView` starts at its right end and reaches everything in it. Its `scroll_offset` and its scroll events count from there too, so a sideways `VirtualList`, `DynamicVirtualList`, or `VirtualGrid` works in either direction without changes.

Generated Android apps declare `android:supportsRtl="true"`, without which Android ignores an app's direction. Set it to `false` in your own manifest to opt out. HarmonyOS apps align and shape right-to-left text.

The terminal now scrolls to a `ScrollView`'s `scroll_offset` and to a revealed element, and so do apps built on the `leptoskit_android` backend.

#### Build-time static Tailwind CSS and slimmer Wasm bundles

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1485](https://github.com/leptoskit/leptoskit/pull/1485)

- Extract static Tailwind utilities at build time into `pkg/leptoskit-tailwind.css` for release web and browser extension builds, stripping the runtime Tailwind parser, palette tables, and CSS emitter from the `.wasm` binary while automatically falling back when dynamic class parsing (`try_class`, `Tailwind::parse`, `leptoskit_agent_ui`, `leptoskit_auth_ui`) is used.
- Target-gate `leptoskit_yoga`'s layout solver, `leptoskit_native`'s `NativeSurface` / gesture arena, and `leptoskit`'s `config` / `plugin` crates off `wasm32` targets, and parse SSR hydration payloads without pulling `serde_json` into browser clients.
- Gate `--emit-relocs` on actual `#[lazy]` / `wasm_split` usage, make `schemars` optional behind `server` in scaffolded `shared` crates, and count `pkg/*.css` honestly in `BundleReport` and `size_bench.ts`.

#### Web pages draw their first frame in the app's fonts

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1559](https://github.com/leptoskit/leptoskit/pull/1559)

A page that uses `[theme.fonts]` is drawn in those fonts from its first frame. Before, text showed in a system font until the font file arrived, then changed and moved. There is nothing to change in an app.

The build cuts each family's upright faces nearest weight 400 and 700 down to the Latin letters, digits, and punctuation, about 20 KB for one weight, and puts them in the page's styles. A browser fetches the font file only for other characters or another face. A page carries up to 96 KB of letters, and preloads the file of a body face that doesn't fit. A Content Security Policy has to allow `font-src data:`, or the text waits for the file as before.

Text that does wait for a file no longer moves when it arrives. The build reads each face's letter widths and line height, and declares a fallback of the same size after it: Arial for most fonts, bold Arial from weight 600, and Courier New for a monospace font. The variable that names the family, such as `--hand`, includes the fallback.

The new `preload` key changes how a family loads. Set it to `true` when your pages are in another script, such as Greek or Japanese, to fetch the whole file along with the page too. Set it to `false` for a family that only some pages use, to do neither:

```toml
[theme.fonts.display]
preload = false
faces = [{ file = "fonts/Display.ttf" }]
```

Server-rendered pages now get their `[theme]` colors, lengths, and fonts. Before, only `index.html` linked them, so a server-rendered app drew `font-[var(--hand)]` in the system font and `bg-brand` without a color unless it served and linked both stylesheets itself. The build writes them to `leptoskit-head.html`, and `ShellOptions::from_env()` puts them inline at the start of every document's `<head>`. If your app links `leptoskit-theme.css` or `leptoskit-fonts.css` by hand, remove those links.

A server that builds its own `ShellOptions` names the file with `theme_head_file`, and one that writes its own document includes `ShellOptions::theme_head()`. `ShellOptions` has a new public field, so code that lists every field needs `theme_head_file` or `..ShellOptions::default()`.

### Fixes

#### The caret stays at the text being typed

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1595](https://github.com/leptoskit/leptoskit/pull/1595)

When your app replaces the text of a field someone is typing in, the caret now stays before the same text as it was. A field that groups the digits of a number keeps the caret at the digit just typed, and picking a suggestion puts it behind the suggestion. On Linux, Windows and in the terminal, and in a Rust app that hosts `leptoskit_android` itself, the caret kept its old distance from the start: typing 12345 into a field that shows 12,345 gave 12,354. On the web it jumped to the end, also when the person was correcting a letter in the middle. Generated iOS and Android apps already did this.

A backend of your own can use the same rule: `leptoskit_native::caret_in_new_text`.

#### Shrink Element, NativeProps, WireNode, and VNode layouts

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1483](https://github.com/leptoskit/leptoskit/pull/1483)

- Expose `leptoskit_yoga::Style::DEFAULT` and introduce `leptoskit_native::LayoutStyle` (`Option<Box<Style>>`, 1 word) for `Element.style` and `WireNode.style`, eliminating ~256 bytes of inline default-style traffic on every declarative node and making default checks/equality O(1).
- Move 9 cold/large fields (`source`, `accessibility_label`, `aria`, `id`, `border_width`, `border_color`, `opacity`, `line_height`, `font_family`) from `NativeProps` into `RareProps` (still accessible by name via `Deref`/`DerefMut` and serialized identically on the wire), preserving `LogBudget`'s O(1) fast path for ARIA rows.
- Box cold `Element` interactive metadata (`handlers`, `gesture`, `bindings`, `region`) into `ElementExtras` and simplify `Element::owns_nothing`, cutting `Element` by ~3.6× on 64-bit (~4.2× on `wasm32`) and cutting Wasmtime AOT guest instruction counts by ~50% and `native.build-1000` by 67% (3× faster).
- Box `VNode::Island(Box<VIsland>)` in `leptoskit_web` (cutting `VNode` from 112 B to 32 B on 64-bit), outline generic UI kit builders in `components/kit.rs`, and add unit tests locking in `Element`, `NativeProps`, `LayoutStyle`, and `VNode` size bounds.

#### DevTools shows pages the server rendered

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1640](https://github.com/leptoskit/leptoskit/pull/1640)

DevTools showed an empty element tree for an app whose first page came from its server, which includes every app `lk new` makes. The page now carries each element's source line, component, and key after it hydrates, so the tree, the inspector, and picking work there.

New apps also tell DevTools about their router, so the route panel can open a screen. In an app that doesn't, DevTools loads the address instead of refusing. Reloading a page no longer leaves its old session in the list for a minute.

#### Keep typed text in fields without a value

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1581](https://github.com/leptoskit/leptoskit/pull/1581)

A text field that you give no `value` now keeps what the person types on every platform. Before, it lost each letter on the web, in the terminal, and on Linux and Windows as soon as the app redrew the screen, for example to show how many letters were typed. Generated iOS, Android, and macOS apps lost the text when anything else about the field changed.

A field with a `value` works as before: it goes back to the value you render. When you take the value away, the field empties once and then belongs to the person typing in it.

`NumberInput` now takes typed numbers in the terminal, where only the Up and Down keys worked, and it shows its value and reports changes on Windows, where it did neither. `NativeKind::is_text_field` tells a backend which kinds a person types into.

On HarmonyOS, submitting a field without a `value` now sends the text in it instead of nothing.

Backends can ask `NativeProps::field_text` and `NativeProps::field_text_after` what to write into a field.

#### `remember` keeps its value inside `Show` and `For`

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1593](https://github.com/leptoskit/leptoskit/pull/1593)

A value remembered inside `Show`, `For`, `Suspense` or `ErrorBoundary` started over each time that part of the screen updated on its own, and in the browser each time the screen was rebuilt. A press inside a `Show` that counted, opened something or moved focus could lose its effect at once. Such a part now keeps what was remembered inside it, until it stops asking for it.

This also covers what is built on `remember`: a `FocusRequest`, a `RevealRequest`, `use_shortcut`, and the `Tabs`, `RadioGroup`, `Menu` and `ComboBox` of `leptoskit_aria`.

In a `For`, a remembered value now follows its row when rows move, as `remember_keyed` does. Before, it stayed at its position.

#### Fine-grained web regions and fast browser DOM patching

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1484](https://github.com/leptoskit/leptoskit/pull/1484)

- Keep deferred reactive regions (`For`, `Show`, `ErrorBoundary`, and `Suspense`) isolated in their own child `RenderEffect`s in both `MemoryDom` and browser CSR/hydration, so signal updates inside a region patch only that container without rebuilding the enclosing screen and incrementally adopt newly discovered CSS scopes.
- Replace intermediate `NodePatch`/`ChildOp`/`VNode::clone()` browser diff allocations with single-pass in-place DOM patching (`patch_browser_node` / `patch_browser_children_keyed`), `DocumentFragment` batch appends, O(1) `textContent = ""` clears, cached inline text-node `CharacterData.data` mutations, and a compact `fast_dom` inline JS bridge that collapses styled `div`/`span` creation and append into one call with zero `instanceof` or `try/catch` overhead.
- Add per-render scope caching in `leptoskit_web::vdom` for plain `View` and `Text` elements, cache `RootStyles` base stylesheet generation against `Theme::generation()`, short-circuit `Tailwind::arranges_children()` on `FLAG_ARRANGES`, eliminate unnecessary `Element` clones in `mount_html_to_body`/`hydrate_html_body`, and add regression tests locking in zero-rebuild reactive region updates and disposal cleanup.

#### Keep reordered lists and changing selects right on the web

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1534](https://github.com/leptoskit/leptoskit/pull/1534)

- A keyed list that moved rows and gained a new last row in the same update stopped the page with "the node before which the new node is to be inserted is not a child of this node". The new row is now added first.
- A `Select` whose options changed together with its value kept showing the option the person had picked before. It now shows its value once the options are in place.

#### Web text follows the browser's font size

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1606](https://github.com/leptoskit/leptoskit/pull/1606)

Text without a size of its own, and text sized in code with `font` or a `TextSpan`, now grows with the font size people set in their browser, as text sized with a class such as `text-sm` already did. The page writes these sizes, and line heights set in code, in `rem` instead of `px`. Nothing changes for someone who left the setting alone.

A size you write in pixels, such as `text-[15px]`, stays as it is.

## [0.5.1](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.1) (2026-12-14)

### Features

#### Cut Wasm bundle size and runtime overhead across crates

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1466](https://github.com/leptoskit/leptoskit/pull/1466)

Reduces Wasm binary size and runtime overhead across the LeptosKit stack:

- Removes `url` (`idna` / ICU tables) from `leptoskit_router` and `leptoskit_plugin_http` on `wasm32`, and removes `parking_lot` from `leptoskit_reactive` and `leptoskit_web` on `wasm32`.
- Gates `#[track_caller]`, `flight_recorder`, and arena tombstones in `leptoskit_reactive` behind the opt-in `diagnostics` feature, switches `SourceSite::file` to `Cow<'static, str>`, and avoids `Vec` allocations on `Store` field hits.
- Fixes `leptoskit_web` hydration SSR style duplication, latches `lift_splash_after_render`, gates `MemoryDom` out of `wasm32`, fixes `props_changed` / `bindings.text` / allocation-free hydration child walking, and outlines `Pattern::href` and high-fanout `Element` builders.
- Adds a release guest `Tailwind::from_guest_raw` fast path, drops workspace-wide `serde_json/float_roundtrip`, caches `leptoskit_skribble` rough drawings, inlines simple `leptoskit_l10n` plural rules, gates `leptoskit_agent_ui` prompt docs behind `reference`, and tightens `leptoskit_cli` release/guest profiles and `.ttf`/`.otf` precompression.

### Fixes

#### Opt-in host features and wasm32 parking_lot removal

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1465](https://github.com/leptoskit/leptoskit/pull/1465)

- **`leptoskit_bridge_ffi`**: Split the `app` feature into `app-core` plus opt-in `updates`, `codepush-http`, `dev-reload`, `rive`, `detailed-errors`, and `wat` features. Existing callers enabling `features = ["app"]` keep identical behavior, while slim native hosts can enable `app-core` (and combine it with `async-host` or `compiled`) without pulling in `leptoskit_codepush`, `ureq`/`rustls`, the native C++ Rive runtime, `wasmi/wat`, or `serde_path_to_error`. Disabled `lk_updates_*`, `lk_bundle_entry`, and `lk_dev_*` C ABI functions still export stubs returning clear diagnostics so Swift and Kotlin hosts link unchanged.
- **`leptoskit_wasm`**: Gate `serde_path_to_error` (`detailed-errors`) and `wasmi/wat` (`wat`) behind default features so callers using `default-features = false` can omit both in release hosts that only load binary `.wasm` guests.
- **`leptoskit_reactive` and `leptoskit_web`**: Scope `parking_lot` to non-single-threaded-`wasm32` targets and use a lightweight `std::sync::Mutex` wrapper on single-threaded `wasm32`, removing `parking_lot` and its transitive crates from single-threaded Wasm guest and browser builds.

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-12)

### Features

#### Cross-platform pointer, layout, gesture, and boundary APIs

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1371](https://github.com/leptoskit/leptoskit/pull/1371)

`Element` gains unified `on_pointer`, `on_hover`, `on_wheel`, `on_context_menu`, and `on_layout` listeners across web and native platforms, with bubbling for pointer/wheel/context-menu events and target-only delivery for hover and layout notifications.

`Gesture` trees now serialize across the Wasm guest boundary via `GestureSpec` with bounded nesting depth and node counts so the host gesture arena drives guest gesture callbacks deterministically without requiring closures in Wasm host code. `WasmHost::pointer` and `WasmHost::advance_gestures` feed the arena and forward recognized callbacks to the guest, and `on_layout` notifications flow back to guests with bounded recursion depth.

`leptoskit_native` and `leptoskit::prelude` add fallible `Result`-based `ErrorBoundary` and `Suspense` builders that recover reactively on both web (`wasm32` with `panic = "abort"`) and native surfaces. The generated macOS, iOS, and Android native renderers now forward keyboard events through the bridge FFI (`kind = 11`) with normalized W3C key names and modifiers, and the bridge FFI event decoder supports append-only kinds `11..=16` (`Key`, `Pointer`, `Hover`, `Wheel`, `ContextMenu`, `Layout`).

#### Drop external Leptos stack in favor of owned runtime

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1220](https://github.com/leptoskit/leptoskit/pull/1220)

Completes the migration of the entire `leptoskit` workspace, CLI templates, examples, and docs off the external upstream Leptos stack (`leptos`, `leptos_axum`, `leptos_meta`, `leptos_router`, `tachys`, `reactive_graph`, `reactive_stores`, `hydration_context`, `any_spawner`, `typed-builder`, `server_fn`):

- **Owned Web & Reactive Core (`leptoskit_web`, `leptoskit_reactive`, `leptoskit`):** Removes the `leptos` feature and `leptos`/`leptos_axum`/`leptos_meta`/`leptos_router` re-exports from `leptoskit`, wiring `web`, `csr`, `hydrate`, `islands`, `ssr`, and `server` directly to `leptoskit_web` and `leptoskit_axum`. Removes the legacy `leptos-bridge` compatibility layer from `leptoskit_reactive` and moves web rendering out of `leptoskit_native` into `leptoskit_web`.
- **Owned Server Functions & Data (`leptoskit_rpc`, `leptoskit_rpc_macros`, `leptoskit_query`, `leptoskit_router`, `leptoskit_auth`, `leptoskit_idp`):** Provides owned `#[server]`, `ServerFn`, `ServerFnError`, HTTP codecs, `ArcAsyncDerived`, `Action`, and `SuspenseContext` with zero dependency on external `leptos` or `any_spawner`.
- **Owned HTML Tooling & UI (`leptoskit_docs`, `leptoskit_db`, `leptoskit_admin*`, `leptoskit_deploy_console`, `leptoskit_cli`):** Ports the docs generator, database studio, admin console, deploy console, project scaffolds (`leptoskit new` / `generate auth`), examples, and benchmarks onto `leptoskit_web` and `leptoskit_reactive`.

#### Float controls on glass

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1345](https://github.com/leptoskit/leptoskit/pull/1345) · _Closed issues:_ [#1305](https://github.com/leptoskit/leptoskit/issues/1305)

`Element::backdrop(Backdrop::glass())` shows a material behind an element's content: what is behind it, blurred and brightened, for toolbars, sidebars, and floating buttons. On the web it is a CSS `backdrop-filter`; on macOS 26 and iOS 26 it is the system's Liquid Glass (`NSGlassEffectView`, `UIGlassEffect`), in the backdrop's style and tint and rounded like the element; earlier macOS and iOS get the system's blur material. Other platforms draw only the element's background for now. `Backdrop::clear()` blurs less, and `.blur`, `.saturation`, and `.tint` tune either.

`leptoskit_skribble` adds `WiredGlass`, skribble's hand-drawn glass: a frosted pane on a backdrop with a rough ink rim and two brush-stroke glints, in `GlassVariant::Regular`, `Clear`, `Tinted`, or `Prominent` for the one loud action. Leave `corner_radius` unset for a capsule bar or button, or set it for a panel such as a sidebar.

On macOS, a `rounded-full` view (a capsule button or chip) no longer vanishes: AppKit now keeps the corner radius to half the view's shorter side, as UIKit already did, because a masked layer with a larger radius draws nothing.

#### Sticky layout, scoped themes, 2D grids & virtual tables

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1377](https://github.com/leptoskit/leptoskit/pull/1377)

- Added `PositionType::Sticky`, per-axis `overflow-x`/`overflow-y`, `z-index` (clamped `-100_000..=100_000`), `CornerRadii` (`rounded-{t,r,b,l,tl,tr,br,bl}-*`), and `BoxShadow` (`shadow-*`) across `leptoskit_yoga`, `leptoskit_native` Tailwind/wire, `leptoskit_bridge_ffi`, and `leptoskit_web`.
- Added semantic light/dark theme tokens (`Theme::set_semantic_color`) and panic-safe scoped sub-themes (`ThemeScope`, `ThemeOverrides`) with strict CSS custom-property validation against injection, plus rich `TextSpan` `font_size`, `underline`, and XSS-filtered `href`.
- Added `DynamicVirtualList` (automatic variable-height measurement via `Element::on_layout`) and 2D `VirtualGrid` to `leptoskit_virtual`.
- Added custom `Element` cell renderers (`Column::cell_view`), multi-column sorting (`for_multi_header_press`, `TableState::extra_sorts`), sticky headers (`DataTableOptions::sticky_header`), and `VirtualizedDataTable` to `leptoskit_table`.

#### Add `leptoskit_web` zero-Tachys DOM, SSR, and Axum runtime

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1176](https://github.com/leptoskit/leptoskit/pull/1176)

Introduces `leptoskit_web` as the owned web runtime for `leptoskit`, with zero dependency on `leptos`, `tachys`, `leptos_meta`, `leptos_axum`, `reactive_graph`, `hydration_context`, or `any_spawner`:

- **DOM & Reconciliation (`dom`, `vdom`, `semantics`, `styles`):** Compiles `leptoskit_native::Element` directly to semantic HTML, ARIA attributes, `<label for>`, inline SVG drawings, and deterministic scoped Tailwind CSS with a keyed LIS reconciler, `Element::memo` subtree short-circuiting, controlled input restoration, and both a browser `web_sys` backend (`csr`/`hydrate`) and a host-testable `MemoryDom` driver.
- **Async SSR & Hydration (`ssr`, `suspense`, `html`):** Provides XSS-safe HTML/attribute/JSON script escaping, `ShellOptions` with CSP nonces, `MetaContext`, `SuspenseContext` + `ErrorBoundary`, `MemorySharedContext::wait_idle()` settling, and single-pass hydration with `FlightRecorder` mismatch breadcrumbs.
- **Islands & Code Splitting (`islands`, `split`):** Global island registry, `<lk-island>` SSR serialization, eager and lazy hydration, and fallible `SplitLoaderError` helpers.
- **Axum 0.8 Integration (`axum`):** Direct `ResponseOptions`, `RequestParts`, `redirect`, `render_app_async`, and `LeptoskitRoutes` without `leptos_axum`.

#### Show agent interfaces inside AI chat apps

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1430](https://github.com/leptoskit/leptoskit/pull/1430)

An agent connected over MCP can now show the person the same interfaces it writes in your app: figures, charts, and sliders that explore a what-if, drawn inside the conversation by any MCP Apps host.

- `leptoskit_mcp`'s new `agent-ui` feature (`mcp-agent-ui` in `leptoskit`) adds `AgentUiViews`. `ServerBuilder::agent_ui` registers its widget and render tool, `.ui(views.uri())` links a tool to it, and `AgentUiViews::result` builds the tool's result. The server renders the document to HTML, because these hosts do not run WebAssembly, and the widget asks it to render again when the person changes an input. Buttons with `action="ask"` send their value to the conversation. The HTML travels in the result's `_meta`, which hosts keep out of the model's context, and problems in the document go back to the agent in the result's text.
- The widget completes the MCP Apps handshake (`ui/initialize`, then `ui/notifications/initialized`), follows the host's light or dark theme and its colour variables, and reports its height with `ui/notifications/size-changed`.
- `DynamicTool::visibility(ToolVisibility::App)` sends `_meta.ui.visibility: ["app"]`, so hosts keep a tool that only a widget calls out of the model's list.
- `format="money"` no longer assumes dollars: `<Stat>`, `<Chart>`, `<Slider>`, `<Stepper>`, `<Progress>` and `<DataTable>` take a `symbol` prop, such as `symbol="£"`, so a chart of pounds says so on its axis.
- `AgentUi::set_input` sets an input variable as a control would, and `Value::to_json` writes a value as JSON.
- Controls in agent documents name what they change in `data-agent-bind`, `data-agent-set`, `data-agent-to`, `data-agent-action`, and `data-agent-value`, which `Element::data` adds to server-rendered HTML. Native backends and the wasm client leave them out.

#### Add native Form, HiddenInput, and named form controls

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1254](https://github.com/leptoskit/leptoskit/pull/1254) · _Closed issues:_ [#763](https://github.com/leptoskit/leptoskit/issues/763)

Adds first-class cross-platform form primitives and HTML form attributes so forms round-trip cleanly through web SSR/CSR (including progressive enhancement without JavaScript) and coordinate submission natively:

- `Form()` (`NativeKind::Form`) renders `<form>` on web with safe `action`, `method` (`FormMethod`), `enctype` (`FormEnctype`), `novalidate`, and `on_submit` (preventing default only when handled). On native surfaces, pressing a descendant `Button::submit()` dispatches `NativeEvent::Submit` to the enclosing `Form`.
- `HiddenInput(name, value)` (`NativeKind::HiddenInput`) renders `<input type="hidden">` on web and stays non-visual on native hosts.
- `Button::submit()` / `Button::button_type(ButtonType::{Button, Submit, Reset})` and `name`/`value` support on `Button`.
- `.name(...)`, `.required(...)`, `.pattern(...)`, `.value(...)` (for `Checkbox`, `Radio`, `Switch`, `HiddenInput`, `Button`, including checkbox groups like `repositories[]`), and `.indeterminate(...)` on `Checkbox` (`aria-checked="mixed"` + live DOM `.indeterminate`).
- Upgrades `leptoskit_form` (`input`, `submit_button`, and new `form_element`) to emit named, required inputs, `<button type="submit">`, and `<form>`.

#### Add NumberInput, FileInput, ColorPicker, and date pickers

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1304](https://github.com/leptoskit/leptoskit/pull/1304)

Adds first-class cross-platform HTML input controls and builder helpers:

- New primitives: `NumberInput()` (`NativeKind::NumberInput`), `FileInput()` (`NativeKind::FileInput`), and `ColorPicker()` (`NativeKind::ColorPicker`), plus `.step(...)` and `.accept(...)` builders.
- Ergonomic date/time builders: `DatePicker()`, `TimePicker()`, and `DateTimePicker()`.
- Web (`leptoskit_web`): renders native `<input type="number|file|color|date|time|datetime-local">` with `<label for>`, bounds/step/accept/multiple attributes, controlled listeners, and browser-safe `FileList` filename reading.
- Native & TUI: wired across wire ABI (codes 29–31), terminal keyboard/mouse stepping, and desktop/mobile backends and bridge renderers.

#### Retained Canvas element, LK2D protocol & WebGL2 portability

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1383](https://github.com/leptoskit/leptoskit/pull/1383)

- Add `NativeKind::Canvas`, `Element::canvas(CanvasId)`, and the `Canvas(CanvasId)` component builder (rendering `<canvas data-lk-canvas="id">` on web with accessible `role="img"` / `aria-label` or `aria-hidden` semantics), plus the `canvas` and `canvas-renderer` features on `leptoskit`.
- Add the compact binary `LK2D` retained display-list protocol (`CanvasId`, `PathId`, `ImageId`, `PictureId`, `CanvasOp`, `RetainedCanvas`, `encode_ops`/`decode_ops`) and `CanvasHub` sharing `leptoskit_gpu::GpuHub::global()`.
- Replace storage buffers in `leptoskit_canvas/src/shader.wgsl` with a universal `Rgba32Float` 2D paint texture, switch stencil attachments to `Depth24PlusStencil8` with dynamic `1×`/`4×` MSAA probing, and validate shader translation across MSL, SPIR-V, HLSL, and GLSL ES 3.0 (WebGL2) via `naga`.
- Add a reusable `TessellatorPool` with a collision-free bounded LRU path tessellation cache, hardware `set_scissor_rect` fast-path and culling for axis-aligned rectangular clips, clip-bounded layer texture allocation and compositing, final-pass `StoreOp::Discard` for TBDR GPUs, and render-pass state deduplication.

#### Add RichText sanitized HTML and Link target/rel support

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1306](https://github.com/leptoskit/leptoskit/pull/1306) · _Closed issues:_ [#766](https://github.com/leptoskit/leptoskit/issues/766), [#767](https://github.com/leptoskit/leptoskit/issues/767)

Resolves #766 and #767:

- `RichText(html)` / `SanitizedHtml(html)` (`NativeKind::RichText`, wire code 32): sanitizes HTML fragments via a built-in allow-list sanitizer (stripping `<script>`, `<iframe>`, `on*` handlers, and unsafe URLs), renders sanitized HTML on web SSR & CSR, and automatically extracts clean, entity-decoded plain text on native desktop, mobile, and terminal backends.
- Link `target` & `rel`: adds `Element::rel(...)`, `Element::target_name(...)`, `LinkTarget::{Parent, Top}`, and ergonomic `Link(label, href)` while always preserving `noopener noreferrer` on `target="_blank"` anchors.

#### Add cross-platform `Select` component with optgroups

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1255](https://github.com/leptoskit/leptoskit/pull/1255) · _Closed issues:_ [#763](https://github.com/leptoskit/leptoskit/issues/763)

Adds a first-class `Select()` (`NativeKind::Select`) dropdown/picker control and `SelectOption`:

- Builders: `Select()`, `.option(value, label)`, `.option_item(SelectOption::new(v, l).group(...).disabled(...))`, `.options(...)`, `.multiple(bool)`, alongside `.name(...)`, `.value(...)`, `.placeholder(...)`, `.required(...)`, and `.on_change(...)`.
- Web (`leptoskit_web`): renders native `<select>` with `<option>`, `<optgroup>`, `<label for>` auto-wiring, live `HtmlSelectElement.value` syncing, and controlled `"change"` event dispatch (supporting both JS-enhanced reactive selection and no-JS SSR form submission).
- Terminal (`leptoskit_tui`): keyboard-focusable selector rendering `[ selected v ]` with Up/Down/Left/Right/Enter/Space and click option cycling.
- Wired across wire ABI (code 28), native backends, and Swift/Kotlin bridge renderers.

#### The web renderer keeps memoized rows

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1236](https://github.com/leptoskit/leptoskit/pull/1236)

A browser screen built again keeps every `Element::memo` subtree it already shows when its dependencies are unchanged, as the native guest does. It neither builds, compiles nor compares the subtree. A scrolled virtual list now does the work of the rows that scroll in rather than of every row it shows: in the web arena's autoscroll, script time is down 31% and total time 11%.

A subtree tied to the rest of the screen is always built: one holding a value bound with `text_from`, an id, a text field or other input, a focus, scroll or reveal request, or an overlay. So is one whose parent now disables or hides it. A memoized element that a disabled or hidden parent wraps now shows that state, which it did not when only its dependencies were compared.

Only an element that can scroll listens for scroll events, rather than every element inside one with a scroll handler. Scroll events reach only the element that scrolls, so every row of a list attached and detached a listener it never used.

`leptoskit_native::memo` is public for renderers that keep what they show. `memo::keep` opens a render that skips the elements it names, and `memo::release` closes it. `Element::shown_memo` names an element for the next render. `Tailwind::may_scroll` is now public.

- **Web style scopes are classes.** An element's style scope is now a class (`class="… lk-<hash>"`), and its rules select `.lk-<hash>`. `data-lk-style` stays on every styled element as a bare marker. A browser that adopts a sheet of new attribute rules restyles every element with that attribute, while new class rules restyle only the elements with those classes. A scrolled list adds a sheet for the rows that scroll in, so it restyled the whole screen on every step: in the web arena's autoscroll, style time is down 32% and total time 6%. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1252](https://github.com/leptoskit/leptoskit/pull/1252)

### Fixes

- **Web renders allocate less per element.** A browser render builds each element's class attribute (its utilities, then its style scope) in one allocation, writing the scope straight into it. It writes each element's base declarations into one buffer reused across the render, keeps an element's children without copying them when it has no text of its own, and reserves room for the attributes most elements get. In the web arena's ticker, which rebuilds 300 labels per frame, script time is down about 10%. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1351](https://github.com/leptoskit/leptoskit/pull/1351)

#### Restore browser overlays, focus, and radio scoping

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1253](https://github.com/leptoskit/leptoskit/pull/1253)

`leptoskit_web`'s browser renderer now executes the post-commit pass flagged by `TreeScan` after every mount, hydration, and reactive patch:

- `Modal` dialogs open and close in the browser's top layer (`showModal()` / `close()`), trap Tab focus inside the dialog, focus `initial_focus` elements, and dispatch `NativeEvent::Dismiss` on Escape (`cancel`), browser-initiated `close`, and backdrop clicks.
- `Popover` surfaces synchronize with `showPopover()` / `hidePopover()`, position beside their anchor with RTL mirroring and viewport scroll/resize tracking, bind anchor buttons with `popoverTargetAction="hide"`, and dispatch `NativeEvent::Dismiss` on light-dismiss `toggle`.
- `focused`, `focus_request`, `scroll_offset`, and `reveal` directives run in browser post-commit passes, respecting `prefers-reduced-motion`.
- Unnamed `Radio` inputs carrying `data-lk-radio-group` receive per-root scoped `name` attributes and restore sibling checked state on controlled updates, while preserving any explicit `name` attribute.

- **Fix Web reactive bindings, hydration arms, and island leaks.** Subscribe `leptoskit_web` (`MemoryDom` and browser `web_sys`) directly to `Element` fine-grained `Bindings` so `Text(move || ...)` and the expanded `bind_*` builders (`bind_text`, `bind_background`, `bind_color`, `bind_opacity`, `bind_value`, `bind_checked`, `bind_enabled`, `bind_hidden`) update leaf DOM nodes in place without rebuilding the enclosing screen. Also add browser hydration arms for `VNode::Fragment`, `VNode::Island`, `VNode::RawHtml`, and `RichText`, skip redundant listener patches when handler slices are pointer-identical, preserve stylesheets in `register_element_island`, and manage hydrated island handles without leaking via `std::mem::forget`. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1359](https://github.com/leptoskit/leptoskit/pull/1359)

#### Web labels lay out as blocks

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1233](https://github.com/leptoskit/leptoskit/pull/1233)

A `Text` holding only its own words now renders with `display:block` instead of as a flex container, unless something arranges its words: a typed or utility flex direction, wrap, gap, justification, child or content alignment, or a grid. As a flex container its words sat in an anonymous flex item, one more layout object for every label. The two lay out the same, because that item stretched across the label as a block's lines do. A screen of changing labels now lays out a third faster: in the web arena's ticker, layout time is down 33% and total time 17%, level with React Native Web's layout.

`Tailwind::arranges_children` tells whether any utility in a class list arranges an element's children rather than the element itself.

- **Late-mounted layout reports and scroller-only reveals.** An element whose layout listener attaches before it joins the document (as one a rebuild mounts does) now reports its laid-out rectangle on the next animation frame as well, so a pane mounted later is measured. Revealing an element scrolls only its nearest scroller on each axis (or the page), rather than every ancestor: `scrollIntoView` also scrolled panes with `overflow: hidden`, hiding what sat above the target, such as a toolbar, for good. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1449](https://github.com/leptoskit/leptoskit/pull/1449)
- **Smaller browser code for scroll, reveal and focus.** Scroll offsets, reveal requests and focus requests are now applied after a render by a small inline script instead of `web_sys` calls, which takes about 1.5 KiB (brotli) off every browser app's initial download. What they do is unchanged. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1451](https://github.com/leptoskit/leptoskit/pull/1451)

#### Browser renders add only new styles and keep listeners

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1230](https://github.com/leptoskit/leptoskit/pull/1230)

A browser root mounted with `mount_element_to`, `mount_element_to_body`, or `hydrate_element_body` no longer rewrites the whole `<style data-lk-styles>` element on every render. Each style scope is parsed once: the scopes a render adds go into one new constructed stylesheet adopted after the others, and a render skips building CSS for scopes the page already has. The root keeps the scope it first rendered with, so its base defaults no longer change, and restyle the whole page, when a scope comes or goes. A browser without constructed stylesheets still gets one `<style data-lk-styles>` element.

Elements keep their DOM listeners across renders: a render that brings new handlers swaps what the listeners call instead of removing and adding them. Children are only reordered when a render moved or inserted one.

In the web arena against the previous renderer, autoscroll spends 60% less time on style and 20% less in total, and the ticker 11% less in script.

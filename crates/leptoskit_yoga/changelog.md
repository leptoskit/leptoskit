# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.5.3](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.3) (2026-12-27)

### Changed

- **No package-specific changes were recorded; `leptoskit_yoga` was updated to 0.5.3 as part of group `release`.**

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-26)

### Features

#### Lay out right-to-left languages from the root

_Owner:_ Ifiok Jr. · _Introduced in:_ [bcf6a14](https://github.com/leptoskit/leptoskit/commit/bcf6a14c3c00a863fc8ae62199aaaf688b0ffdbe)

Set the direction once, on the outermost element, and everything inside follows: `View().direction(l10n.locale().direction())`. Before, an Arabic or Hebrew screen had to set `Direction::Rtl` on every element. `Locale::direction` says which way a language runs.

Tailwind's logical utilities work on every platform: `ms-*`, `me-*`, `ps-*`, `pe-*`, `start-*`, `end-*`, `border-s`, `border-e`, and `rounded-s`, `-e`, `-ss`, `-se`, `-es`, `-ee`. The `ltr:` and `rtl:` variants apply a class in one direction only.

On the web, an element that sets its direction gets the HTML `dir` attribute instead of the CSS `direction` property.

`Direction` is in the prelude, and has a third value, `Inherit`, and it is the default. A `match` over it needs one more arm; `Direction::is_rtl` is usually shorter.

#### Mirror controls, grids, and sideways scrolling

_Owner:_ Ifiok Jr. · _Introduced in:_ [f788362](https://github.com/leptoskit/leptoskit/commit/f788362c5fc3e41cfba380dfadc617628db8c82c)

In a right-to-left language, sliders and progress bars fill from the right on every platform, the web's `Switch` turns on towards the left, and the left arrow key raises a slider. Grids place their columns from the right on native platforms, as they do in a browser.

A sideways `ScrollView` starts at its right end and reaches everything in it. Its `scroll_offset` and its scroll events count from there too, so a sideways `VirtualList`, `DynamicVirtualList`, or `VirtualGrid` works in either direction without changes.

Generated Android apps declare `android:supportsRtl="true"`, without which Android ignores an app's direction. Set it to `false` in your own manifest to opt out. HarmonyOS apps align and shape right-to-left text.

The terminal now scrolls to a `ScrollView`'s `scroll_offset` and to a revealed element, and so do apps built on the `leptoskit_android` backend.

#### Build-time static Tailwind CSS and slimmer Wasm bundles

_Owner:_ Ifiok Jr. · _Introduced in:_ [bd885d3](https://github.com/leptoskit/leptoskit/commit/bd885d3673faa92a41c0b22df3813f08a82fd065)

- Extract static Tailwind utilities at build time into `pkg/leptoskit-tailwind.css` for release web and browser extension builds, stripping the runtime Tailwind parser, palette tables, and CSS emitter from the `.wasm` binary while automatically falling back when dynamic class parsing (`try_class`, `Tailwind::parse`, `leptoskit_agent_ui`, `leptoskit_auth_ui`) is used.
- Target-gate `leptoskit_yoga`'s layout solver, `leptoskit_native`'s `NativeSurface` / gesture arena, and `leptoskit`'s `config` / `plugin` crates off `wasm32` targets, and parse SSR hydration payloads without pulling `serde_json` into browser clients.
- Gate `--emit-relocs` on actual `#[lazy]` / `wasm_split` usage, make `schemars` optional behind `server` in scaffolded `shared` crates, and count `pkg/*.css` honestly in `BundleReport` and `size_bench.ts`.

### Fixes

- **Auto margins center an absolute box.** An absolutely positioned element that is held on both sides and has `auto` margins, such as `absolute inset-x-0 mx-auto w-80`, sat at the left edge in native and terminal apps, and is in the middle now, as in a browser. One `auto` margin takes all the free space. Children of a grid did this already. _Owner:_ Ifiok Jr. · _Introduced in:_ [2001bc0](https://github.com/leptoskit/leptoskit/commit/2001bc007a375ddaa4e64d14edc1d05edda270f2)

#### Shrink Element, NativeProps, WireNode, and VNode layouts

_Owner:_ Ifiok Jr. · _Introduced in:_ [3f1c53e](https://github.com/leptoskit/leptoskit/commit/3f1c53e11b281d1694aa32a19e42cc24c9a5afb1)

- Expose `leptoskit_yoga::Style::DEFAULT` and introduce `leptoskit_native::LayoutStyle` (`Option<Box<Style>>`, 1 word) for `Element.style` and `WireNode.style`, eliminating ~256 bytes of inline default-style traffic on every declarative node and making default checks/equality O(1).
- Move 9 cold/large fields (`source`, `accessibility_label`, `aria`, `id`, `border_width`, `border_color`, `opacity`, `line_height`, `font_family`) from `NativeProps` into `RareProps` (still accessible by name via `Deref`/`DerefMut` and serialized identically on the wire), preserving `LogBudget`'s O(1) fast path for ARIA rows.
- Box cold `Element` interactive metadata (`handlers`, `gesture`, `bindings`, `region`) into `ElementExtras` and simplify `Element::owns_nothing`, cutting `Element` by ~3.6× on 64-bit (~4.2× on `wasm32`) and cutting Wasmtime AOT guest instruction counts by ~50% and `native.build-1000` by 67% (3× faster).
- Box `VNode::Island(Box<VIsland>)` in `leptoskit_web` (cutting `VNode` from 112 B to 32 B on 64-bit), outline generic UI kit builders in `components/kit.rs`, and add unit tests locking in `Element`, `NativeProps`, `LayoutStyle`, and `VNode` size bounds.

- **Keep `flex-1` in a column as tall as its content.** On a native host, a child with `flex-1` or `grow` in a column with no height of its own grew to the height of the window, so one card in a list could fill many screens. A browser gives such a column the height of what it holds, and native hosts now do the same. Content that does not fit still shrinks and scrolls, and the root still fills its window. _Owner:_ Ifiok Jr. · _Introduced in:_ [a394d29](https://github.com/leptoskit/leptoskit/commit/a394d29006073cfb776553016c73a6f3ee30c981)

#### Windows pages leave room for their scroll bar

_Owner:_ Ifiok Jr. · _Introduced in:_ [3625eec](https://github.com/leptoskit/leptoskit/commit/3625eec1e9b953294139d4a3aa4062ca62509f3d)

A page that scrolls was laid out as wide as its window, so the scroll bar covered its right edge and a second bar came up below it to reach what was covered. As in a browser, the content now takes the width beside the bar.

A backend of your own whose bars take room from the content says how much with `NativeBackend::scroll_bar_width`.

## [0.5.1](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.1) (2026-12-14)

### Changed

- **No package-specific changes were recorded; `leptoskit_yoga` was updated to 0.5.1 as part of group `release`.**

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-12)

### Features

- **Encode guest elements without comparing whole styles.** `Style::is_default` says whether a style is the default by comparing each field with a constant, and a native guest now asks it of each element it sends instead of comparing the whole style with a default copy, which cost about 4,000 host instructions per element inside the interpreter. The guest's encoder also skips the rarely set props in one check when an element sets none, and `Rare::get_if_set` gives other code the same check. In the native benchmark's screen guest, a ticker frame costs 6.1% fewer host CPU instructions, creating 1,000 cards 8.0%, updating them 5.8%, a jump to an unrelated scroll offset 4.1%, fling scrolling 2.0%, and drag scrolling and mounting about 1%. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1165](https://github.com/leptoskit/leptoskit/pull/1165)

#### Sticky layout, scoped themes, 2D grids & virtual tables

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1377](https://github.com/leptoskit/leptoskit/pull/1377)

- Added `PositionType::Sticky`, per-axis `overflow-x`/`overflow-y`, `z-index` (clamped `-100_000..=100_000`), `CornerRadii` (`rounded-{t,r,b,l,tl,tr,br,bl}-*`), and `BoxShadow` (`shadow-*`) across `leptoskit_yoga`, `leptoskit_native` Tailwind/wire, `leptoskit_bridge_ffi`, and `leptoskit_web`.
- Added semantic light/dark theme tokens (`Theme::set_semantic_color`) and panic-safe scoped sub-themes (`ThemeScope`, `ThemeOverrides`) with strict CSS custom-property validation against injection, plus rich `TextSpan` `font_size`, `underline`, and XSS-filtered `href`.
- Added `DynamicVirtualList` (automatic variable-height measurement via `Element::on_layout`) and 2D `VirtualGrid` to `leptoskit_virtual`.
- Added custom `Element` cell renderers (`Column::cell_view`), multi-column sorting (`for_multi_header_press`, `TableState::extra_sorts`), sticky headers (`DataTableOptions::sticky_header`), and `VirtualizedDataTable` to `leptoskit_table`.

- **Write a style as compact bytes.** `Style::write_packed` appends a field mask and only the fields that differ from `Style::default`, with a rect writing only the edges that differ from its field's default; `Style::read_packed` reads them back and fills the rest from the default. A style with grid properties has no packed form, and `write_packed` returns `false` without writing. Malformed bytes are refused with a `PackedStyleError`. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1165](https://github.com/leptoskit/leptoskit/pull/1165)

### Fixes

- **Resolve a box's padding and size limits once per style.** Layout resolves each node's padding, border, size, and size limits several times a pass: as an item of its parent while finding its flex base and cross size, and again as a box of its own. Without a percentage among them they cannot depend on the containing block, which holds for nearly every node (99.5% of those the native benchmark's screen lays out), so they are now resolved when the style is set and read from it after. On the native benchmark's screen this costs 2.3% to 4% fewer host instructions on the compiled engine and 1.3% to 2.1% fewer interpreted: a ticker frame 4.0% (2.1%), jumping through the feed 3.0% (1.7%), flinging 3.0% (1.4%), creating 1,000 cards 2.7% (1.5%), and dragging 2.3% (1.3%). _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1185](https://github.com/leptoskit/leptoskit/pull/1185)
- **Build the default style from one constant.** `Style::default` now copies one constant instead of setting each field. Inside a wasm interpreter, such as the native guest's, one bulk copy costs less than a store per field, and every element builds a default style. In the native benchmark's screen guest, a ticker frame and updating 1,000 cards cost 1.9% fewer host CPU instructions, drag scrolling 2.2%, fling scrolling and creating 1,000 cards 1.5%, and a jump to an unrelated scroll offset 0.6%; mounting the feed costs 0.7% more, in the interpreter's one-time compilation of the changed code. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1165](https://github.com/leptoskit/leptoskit/pull/1165)
- **Stop checking a style at its first non-default field.** `Style::is_default` returns at the first field that differs from the default instead of comparing every field before deciding. In the native benchmark's screen guest, replacing every row of a list costs 0.9% fewer host instructions, and the other scenarios 0.2% to 0.7% fewer. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1165](https://github.com/leptoskit/leptoskit/pull/1165)
- **Lay out text with a decided size without measuring it.** A text leaf whose width and height are both decided by its style or its parent (a fixed-size badge, a stretched label in a sized row) now takes that size without calling the text measurer, since the measured size could not change it. The cards scenario measures about 0.4% fewer host instructions on the compiled engine. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1183](https://github.com/leptoskit/leptoskit/pull/1183)
- **Generational NodeId recycling for native surfaces.** Long-running native apps that replace views or scroll dynamic lists now recycle torn-down `leptoskit_yoga` and `NativeSurface` arena slots with incremented generations instead of leaking shadow slots until `MAX_RENDER_ALLOCATED_NODES` traps the guest. Stale `NodeId` handles are rejected by generation checks across layout, surface inspection, and event dispatch while keeping dense integer wire serialization unchanged. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1362](https://github.com/leptoskit/leptoskit/pull/1362)
- **Skip placing flex items when only measuring.** A flex container measured for its size, as a parent sizing its children does before placing them, no longer lays out and positions its own items at their final sizes; the run that commits the layout does that once. Yoga skips positioning the same way when it is not performing layout. On the native benchmark's screen this costs 3.8% fewer host instructions to create 1,000 cards on the compiled engine (2.2% interpreted), and 2.1% fewer for a jump through the feed (1.2% interpreted). _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1183](https://github.com/leptoskit/leptoskit/pull/1183)
- **Write packed styles against the default constant.** `Style::write_packed` compares each field with the default style constant in place instead of a copy of it, and writes each edge of a rectangle with a direct call. A build that puts the default style and the writer in separate codegen units no longer copies the default for every packed style: in the native benchmark's screen guest built with sixteen codegen units, replacing every row of a list costs 1.0% fewer host instructions. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1165](https://github.com/leptoskit/leptoskit/pull/1165)
- **A native guest sends only the style fields it changed.** With the `serde` feature, a `Style` now writes only the fields that differ from `Style::default()`, and reading one fills the missing fields from the default, as it already did. A native guest sends each styled element's layout style this way, so a virtual list row that sets a position, an offset, and a size sends those fields instead of all twenty-seven, and the host parses as little. In the native screen benchmark this cuts host CPU instructions by 28% for a scroll jump, 10% for mounting the feed and for a fling step, and 5% for a drag step. Ticker frames and cards, which style through classes, are unchanged. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1145](https://github.com/leptoskit/leptoskit/pull/1145)
- **Compare a style's rectangles in place.** `Style`'s equality compares the edges of its gap, inset, margin, padding, and border in place instead of calling a comparison for each rectangle. In the native benchmark's screen guest, scrolling costs 0.8% to 2.2% fewer host instructions and a ticker frame 1.9% to 2.7% fewer, while the first showing of a screen, which translates the larger comparison once, costs 0.7% to 1.0% more. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1165](https://github.com/leptoskit/leptoskit/pull/1165)

## [0.4.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.4.0) (2026-12-02)

### Fixes

#### Compact layouts, fast Yoga, streaming diff & O(log N) hit

_Owner:_ Ifiok Jr. · _Introduced in:_ [3677b62](https://github.com/leptoskit/leptoskit/commit/3677b6245db20cc2387b3f547855364c319db735) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

- Box cold `Style.grid`, `Element.gesture`, and `Element.bindings` fields, pack `Tailwind` into a single `Option<Arc<TailwindInner>>`, gate DevTools-only `#[track_caller]` behind `devtools`, and fuse `Element::validate()` into a single pass.
- Optimize `leptoskit_yoga` with contiguous flex-line ranges, empty/measured leaf fast paths, direct in-flow child iteration, inline `LayoutCache`, and `subtree_pass` dirty pruning.
- Stream `NativeSurface` reconciliation directly without cloning a resolved intermediate tree, prune clean subtrees in `collect_frames`/`place`, binary-search monotonic hit-test siblings in O(log N), switch `Flattener` to a dense zero-clone arena, and encode FFI mutation props by reference without cloning `NativeProps`.

#### Faster Wasm host, external measure & in-place guest tree

_Owner:_ Ifiok Jr. · _Introduced in:_ [53e3f0e](https://github.com/leptoskit/leptoskit/commit/53e3f0e757532c73ef87282497e75c28e7df0fde) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

- Consolidate `leptoskit_wasm`'s `HostState` into a single `FastHash` node map with dense `wire_by_node` lookups, bool-deduped dirty lists, cached `TypedFunc` Wasm exports, and O(1) tail detachment in `HostState::detach`.
- Add `Yoga::set_measured` and `Yoga::calculate_layout*_with_measure` so `NativeSurface` measures text via an inline `Copy` `TextMeasureCache` reading `&shadow.props` directly instead of allocating per-node `Arc<RwLock<_>>` closures and cloning strings.
- Add `NativeBackend::apply_owned` so `HeadlessBackend` moves `MutationList` without cloning every `NativeProps`, share a static default `ApproxTextMeasurer`, and accelerate `LogBudget::admit` with exact fast-path JSON byte accounting.
- Reconcile `guest::tree::Tree::update` in place with a leaf fast path, immediate subtree eviction reusing a single DFS stack, and reverse build-order deletions (leaves and trailing siblings first).

## [0.3.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.3.0) (2026-11-06)

### Breaking changes

#### leptoskit_yoga: flexbox and CSS grid layout

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #429](https://github.com/leptoskit/leptoskit/pull/429)

`leptoskit_yoga` is a from-scratch layout engine that turns one `Style` into flexbox or CSS grid geometry, with no C dependencies and no platform lock-in.

`leptoskit_native` calls it for every commit; backends only apply the frames it returns. It is also usable on its own when a Rust tool needs React Native-style layout or a CSS grid implementation without a browser.

### Fixes

- **Correct README claims about generated renderers, accessibility, runtime plugin registration, password screens, RPC macros, and interpreter updates.** Share crate summaries with Rust documentation and derive MSRV badges from Cargo through MDT templates, with a documentation drift check. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #515](https://github.com/leptoskit/leptoskit/pull/515)
- **Blink f32 leftover-carry for flexible tracks.** Flexible grid tracks now distribute free space with binary32 flex shares, flooring each share to a 1/64 CSS-pixel layout unit and carrying the truncated fraction into the next track—matching Chrome’s `getBoundingClientRect` for equal and weighted `fr` rows/columns. Non-integral percentages such as `w-1/3` floor into a layout unit; whole-number percentages stay exact. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #541](https://github.com/leptoskit/leptoskit/pull/541)
- **Yoga LayoutUnit rounding for Chrome grid parity.** Fractional grid tracks and percentage lengths resolve through Blink-style 1/64 CSS-pixel layout units, so Yoga frames match Chrome `getBoundingClientRect` for the shared Tailwind class trees. The grid parity probe covers nested grids, dense auto-flow, minmax, flex edges, absolute insets, percentages, and overflow. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #540](https://github.com/leptoskit/leptoskit/pull/540)

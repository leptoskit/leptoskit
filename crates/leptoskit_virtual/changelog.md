# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.5.3](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.3) (2026-12-27)

### Changed

- **No package-specific changes were recorded; `leptoskit_virtual` was updated to 0.5.3 as part of group `release`.**

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-26)

### Features

#### Mirror controls, grids, and sideways scrolling

_Owner:_ Ifiok Jr. · _Introduced in:_ [f788362](https://github.com/leptoskit/leptoskit/commit/f788362c5fc3e41cfba380dfadc617628db8c82c)

In a right-to-left language, sliders and progress bars fill from the right on every platform, the web's `Switch` turns on towards the left, and the left arrow key raises a slider. Grids place their columns from the right on native platforms, as they do in a browser.

A sideways `ScrollView` starts at its right end and reaches everything in it. Its `scroll_offset` and its scroll events count from there too, so a sideways `VirtualList`, `DynamicVirtualList`, or `VirtualGrid` works in either direction without changes.

Generated Android apps declare `android:supportsRtl="true"`, without which Android ignores an app's direction. Set it to `false` in your own manifest to opt out. HarmonyOS apps align and shape right-to-left text.

The terminal now scrolls to a `ScrollView`'s `scroll_offset` and to a revealed element, and so do apps built on the `leptoskit_android` backend.

## [0.5.1](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.1) (2026-12-14)

### Changed

- **No package-specific changes were recorded; `leptoskit_virtual` was updated to 0.5.1 as part of group `release`.**

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-12)

### Features

#### Sticky layout, scoped themes, 2D grids & virtual tables

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1377](https://github.com/leptoskit/leptoskit/pull/1377)

- Added `PositionType::Sticky`, per-axis `overflow-x`/`overflow-y`, `z-index` (clamped `-100_000..=100_000`), `CornerRadii` (`rounded-{t,r,b,l,tl,tr,br,bl}-*`), and `BoxShadow` (`shadow-*`) across `leptoskit_yoga`, `leptoskit_native` Tailwind/wire, `leptoskit_bridge_ffi`, and `leptoskit_web`.
- Added semantic light/dark theme tokens (`Theme::set_semantic_color`) and panic-safe scoped sub-themes (`ThemeScope`, `ThemeOverrides`) with strict CSS custom-property validation against injection, plus rich `TextSpan` `font_size`, `underline`, and XSS-filtered `href`.
- Added `DynamicVirtualList` (automatic variable-height measurement via `Element::on_layout`) and 2D `VirtualGrid` to `leptoskit_virtual`.
- Added custom `Element` cell renderers (`Column::cell_view`), multi-column sorting (`for_multi_header_press`, `TableState::extra_sorts`), sticky headers (`DataTableOptions::sticky_header`), and `VirtualizedDataTable` to `leptoskit_table`.

- **Add `MemoVirtualList`, which skips a kept window whole.** `MemoVirtualList` is a `VirtualList` that takes each item's dependencies. A scroll that leaves the same items in the window, with the same dependencies, skips the window without calling the item builder or building anything for its rows; an item that scrolled in, or whose dependencies changed, is built as before. In the native benchmark's feed, a dragged scroll step costs about 13% less than with memoized items in a `VirtualList`, and first showing the feed about 5% less. The benchmark screen and the arena's feed now use it. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1166](https://github.com/leptoskit/leptoskit/pull/1166)
- **Add `Virtualizer::range` to compare scroll windows.** `Virtualizer::range` returns the indexes `items` would return, without building them. Compare it across a scroll to skip rebuilding a screen whose window kept every row: in the native benchmark's feed, where a slow drag keeps its window on two of every three steps, a slow drag costs about 20% less. The benchmark screen and the arena's feed now skip those scrolls. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1166](https://github.com/leptoskit/leptoskit/pull/1166)

### Fixes

- **A scrolled virtual list keeps the rows it still shows.** When a `VirtualList`'s items come from `Element::memo`, each row's container is now kept with its item while the row stays at the same place in the list. A scroll step in a native app no longer builds, compares, and drops a container for every row it shows. In the native benchmark's 10,000-item feed this cuts host CPU instructions by 23% for a dragged scroll step and 12% for a flung one; a jump to an unrelated offset, where every row is new, costs 1.2% more. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1154](https://github.com/leptoskit/leptoskit/pull/1154)
- **Skip a virtual list's window when a scroll keeps every row.** A `VirtualList` whose items are memoized now keeps its whole window when a scroll leaves the same items in it: the guest no longer matches a stand-in for every row it shows. A dragged scroll step costs about 8% less in the native guest; a hard fling, whose window changes on every frame, about 0.6% more. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1166](https://github.com/leptoskit/leptoskit/pull/1166)
- **`VirtualList` adds its rows in one call.** `VirtualList` added each row to its content with its own `child` call, moving the content element in and out of every call and growing its child list one row at a time. It now hands all of the window's rows to one `children` call, which reserves the list once. A drag scroll step of the native benchmark's 10,000-item feed takes 1.7% fewer CPU instructions. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1133](https://github.com/leptoskit/leptoskit/pull/1133)

## [0.4.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.4.0) (2026-12-02)

### Features

#### Keyed children, and a virtual list that recycles its rows

_Owner:_ Ifiok Jr. · _Introduced in:_ [69b6b77](https://github.com/leptoskit/leptoskit/commit/69b6b7749c0bee5e552be3ec864bcc166e851878)

`Element::key` names a child among its siblings, so a rebuild that moves it keeps its widget and everything inside it. Children without a key still match by position. Give the rows of a list that reorders or gains rows at the top the key of what they show, and a rebuild sends only the rows that arrived or left, moving the rest:

```rust
View().children(messages.iter().map(|message| MessageRow(message).key(message.id)))
```

`Element::recycle_children` goes further for lists that show content rather than keep state: when a rebuild drops some keyed children and adds others, the new ones take over the widgets of the ones that left, the way `RecyclerView` and `FlashList` reuse their cells. A move puts back only the children that changed order, so a window that shifted by a row moves one row.

`VirtualList` now does both: each row is keyed by its index and the list recycles. Scrolling rewrites only the rows that scrolled in, on widgets that already exist, and creates nothing however long the list is. On the 10,000-item feed benchmark a fling step sends 15 mutations instead of 99 and takes less than half the time on Linux, and a drag step sends 4 instead of 29. Since a row's widget can move to another item, keep per-item state in the screen's data rather than in the row.

Native apps that run their UI as a Wasm guest get the same matching: the host keys each node by the guest's own identity for it, so a row the guest moved keeps its widget on the device.

#### A moving virtual list builds ahead of the scroll

_Owner:_ Ifiok Jr. · _Introduced in:_ [7fab053](https://github.com/leptoskit/leptoskit/commit/7fab053f40989cefc7fcf82600756ed31883047a)

A scroll view moves its content before the app hears of the move, so a virtual list built only for the offset it was told shows blank space for a frame whenever a fling outruns its overscan. A `Virtualizer` kept from one scroll to the next now remembers how far the last `scroll_to` moved and builds that far past the viewport in the same direction, so the next frame lands on items that already exist. The side the list moves away from keeps one item of overscan, enough for a turn back, so the extra rows ahead are mostly paid for by fewer rows behind. While it moves, a list of one item size also keeps its window one size, so a recycling list moves a row from edge to edge instead of creating and deleting one on alternate frames. A move longer than the viewport is a jump and builds nothing extra, and a list at rest renders exactly the window it did before.

In the browser benchmark, a 20,000 px/s flick of the 10,000-item feed left blank space in 75 of 120 frames; it now leaves none, and drag and fling steps cost a little less than before on the web and on the native guest. Keep the virtualizer in the screen's state, rather than building it on every render, to get this.

### Fixes

#### A fixed-size virtual list finds its window in constant time

_Owner:_ Ifiok Jr. · _Introduced in:_ [55702fd](https://github.com/leptoskit/leptoskit/commit/55702fdd8c01f573f8048d608a6f488922231167)

A `Virtualizer` built with `VirtualOptions::fixed` now places its window arithmetically until an item is measured at a different size. Before, every new virtualizer built a table of every item's position and allocated two buffers the length of the list, so a 10,000-row list rebuilt on each scroll step did 10,000 rows of work to show twenty. A measurement equal to the fixed size keeps the list on the fast path; any other measurement switches it to the table as before, and windows, total sizes, and scroll targets are unchanged.

On the native guest, a scroll step of the 10,000-item feed benchmark takes 29–42% fewer CPU instructions on the host, and mounting it 13% fewer; the guest's fuel falls 33–41% and 25%.

## [0.3.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.3.0) (2026-11-06)

### Breaking changes

#### leptoskit_virtual: headless virtualization

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #429](https://github.com/leptoskit/leptoskit/pull/429)

`leptoskit_virtual` is headless list virtualization in the style of TanStack Virtual: fixed or measured sizes, overscan, aligned scroll targets, and a window over the shared renderer.

It decides which items a viewport intersects so a ten-thousand-row list only builds the visible rows, on web and native alike. Feed a `Virtualizer` the viewport size and scroll offset, render the window with `VirtualList` (vertical or horizontal), and hand back real sizes with `measure` as items are laid out.

### Fixes

- **Correct README claims about generated renderers, accessibility, runtime plugin registration, password screens, RPC macros, and interpreter updates.** Share crate summaries with Rust documentation and derive MSRV badges from Cargo through MDT templates, with a documentation drift check. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #515](https://github.com/leptoskit/leptoskit/pull/515)

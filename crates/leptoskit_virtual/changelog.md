# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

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

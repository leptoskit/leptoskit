# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.5.3](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.3) (2026-12-27)

### Changed

- **No package-specific changes were recorded; `leptoskit_table` was updated to 0.5.3 as part of group `release`.**

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-26)

### Features

#### Tables say more to screen readers

_Owner:_ Ifiok Jr. · _Introduced in:_ [d633164](https://github.com/leptoskit/leptoskit/commit/d63316407e7434fefd350ebe1d5d71d680dca417)

The button of a sorted column in a `DataTable` now says which way it sorts, on every platform. Before, only `aria-sort` did, which reaches the web alone and not every browser's screen reader. The words are `ascending` and `descending` in `TableLabels`. An app that names every field of `TableLabels` has to add the two, or end with `..TableLabels::default()`.

In a generated Android app TalkBack knows how many rows and columns a table or grid has, and where each cell is.

The rows of a `VirtualizedDataTable` were items of a list to a screen reader, not rows of the table. They are rows now, and each says which one it is with `aria-rowindex`.

## [0.5.1](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.1) (2026-12-14)

### Changed

- **No package-specific changes were recorded; `leptoskit_table` was updated to 0.5.1 as part of group `release`.**

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-12)

### Features

#### Sticky layout, scoped themes, 2D grids & virtual tables

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1377](https://github.com/leptoskit/leptoskit/pull/1377)

- Added `PositionType::Sticky`, per-axis `overflow-x`/`overflow-y`, `z-index` (clamped `-100_000..=100_000`), `CornerRadii` (`rounded-{t,r,b,l,tl,tr,br,bl}-*`), and `BoxShadow` (`shadow-*`) across `leptoskit_yoga`, `leptoskit_native` Tailwind/wire, `leptoskit_bridge_ffi`, and `leptoskit_web`.
- Added semantic light/dark theme tokens (`Theme::set_semantic_color`) and panic-safe scoped sub-themes (`ThemeScope`, `ThemeOverrides`) with strict CSS custom-property validation against injection, plus rich `TextSpan` `font_size`, `underline`, and XSS-filtered `href`.
- Added `DynamicVirtualList` (automatic variable-height measurement via `Element::on_layout`) and 2D `VirtualGrid` to `leptoskit_virtual`.
- Added custom `Element` cell renderers (`Column::cell_view`), multi-column sorting (`for_multi_header_press`, `TableState::extra_sorts`), sticky headers (`DataTableOptions::sticky_header`), and `VirtualizedDataTable` to `leptoskit_table`.

## [0.4.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.4.0) (2026-12-02)

### Changed

#### No package-specific changes were recorded; `leptoskit_table` was updated to 0.4.0 as part of group `release`.

## [0.3.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.3.0) (2026-11-06)

### Breaking changes

#### leptoskit_table: headless tables

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #429](https://github.com/leptoskit/leptoskit/pull/429)

`leptoskit_table` is headless tables in the style of TanStack Table: typed columns, sorting, filtering, pagination, and a renderable grid of ARIA roles.

It computes the model, filtering, then sorting, then paginating, while the screen owns the state: store what `for_header_press`, `for_filter`, and `for_page` propose and rebuild. Render the grid with `DataTable`, or read `rows` and draw your own with leptoskit components; either way it behaves the same on web and native.

### Fixes

- **Correct README claims about generated renderers, accessibility, runtime plugin registration, password screens, RPC macros, and interpreter updates.** Share crate summaries with Rust documentation and derive MSRV badges from Cargo through MDT templates, with a documentation drift check. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #515](https://github.com/leptoskit/leptoskit/pull/515)

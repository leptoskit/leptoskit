---
"leptoskit_yoga": minor
"leptoskit_native": minor
"leptoskit_web": minor
"leptoskit_virtual": minor
"leptoskit_table": minor
"leptoskit": minor
---

# Sticky layout, scoped themes, 2D grids & virtual tables

- Added `PositionType::Sticky`, per-axis `overflow-x`/`overflow-y`, `z-index` (clamped `-100_000..=100_000`), `CornerRadii` (`rounded-{t,r,b,l,tl,tr,br,bl}-*`), and `BoxShadow` (`shadow-*`) across `leptoskit_yoga`, `leptoskit_native` Tailwind/wire, `leptoskit_bridge_ffi`, and `leptoskit_web`.
- Added semantic light/dark theme tokens (`Theme::set_semantic_color`) and panic-safe scoped sub-themes (`ThemeScope`, `ThemeOverrides`) with strict CSS custom-property validation against injection, plus rich `TextSpan` `font_size`, `underline`, and XSS-filtered `href`.
- Added `DynamicVirtualList` (automatic variable-height measurement via `Element::on_layout`) and 2D `VirtualGrid` to `leptoskit_virtual`.
- Added custom `Element` cell renderers (`Column::cell_view`), multi-column sorting (`for_multi_header_press`, `TableState::extra_sorts`), sticky headers (`DataTableOptions::sticky_header`), and `VirtualizedDataTable` to `leptoskit_table`.

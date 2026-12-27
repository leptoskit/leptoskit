---
"leptoskit_bridge_ffi": patch
"leptoskit_table": minor
---

# Tables say more to screen readers

The button of a sorted column in a `DataTable` now says which way it sorts, on every platform. Before, only `aria-sort` did, which reaches the web alone and not every browser's screen reader. The words are `ascending` and `descending` in `TableLabels`. An app that names every field of `TableLabels` has to add the two, or end with `..TableLabels::default()`.

In a generated Android app TalkBack knows how many rows and columns a table or grid has, and where each cell is.

The rows of a `VirtualizedDataTable` were items of a list to a screen reader, not rows of the table. They are rows now, and each says which one it is with `aria-rowindex`.

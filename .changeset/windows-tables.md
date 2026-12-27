---
"leptoskit_windows": patch
---

# Tell Windows screen readers about tables

An element with the role `table`, `grid` or `treegrid` now answers UI Automation's questions about a table: how many rows and columns it has, which cell is where, and which header stands over a cell. Narrator and NVDA use the answers to move through a table by row and column and to say the header when the column changes. `aria-rowindex`, `aria-colindex`, `aria-rowcount` and `aria-colcount` count for a table that has only some of its rows. A cell without a label is named by the text inside it.

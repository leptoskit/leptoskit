---
"leptoskit_windows": patch
---

# Read a table without empty stops on Windows

A screen reader that goes through a table on Windows stopped at every row and said "data item" without a word, and read each cell twice: once as the cell and once as the text in it. A row that says nothing itself is now passed over, and a text that is all of its cell is no longer a stop of its own. A row with a label or `aria_selected` stays one.

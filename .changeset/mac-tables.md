---
"leptoskit_bridge_ffi": patch
"leptoskit_cli": patch
---

# Read tables with VoiceOver on macOS

A `Table` in a generated Mac app was a table by name only: VoiceOver found neither its rows and columns nor the header over a cell. It now tells how large the table is, where each cell is, and which column and row headers belong to it, as it already does on iOS. A `grid` or `treegrid` counts as a table too.

---
"leptoskit_tui": patch
---

# Widget text can no longer carry terminal escape sequences

Text a terminal app shows — a label, a field's value, anything from a sandboxed Wasm guest or other untrusted data — could reach the host terminal as raw bytes, so a string ending in an escape character could assemble an ANSI, OSC, or CSI sequence with the cells painted next to it: clipboard writes and reads through OSC 52, device queries whose replies came back as typed keystrokes, title and mode changes. The renderer now strips control characters where text becomes cells, so every path that measures, paints, or streams a string treats one as occupying no cell at all and the cell grid is the only channel between widget text and the terminal. Terminal titles are stripped the same way before they ride into their own sequence, and a reply a terminal sends to a query is swallowed instead of decoded as keystrokes. The trade: `Alt+]` opens such a swallow rather than reaching the app as a key, and a control character in displayed text renders as nothing where the measurer counted no cell.

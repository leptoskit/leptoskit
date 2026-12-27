---
"leptoskit_tui": minor
---

# The terminal's cursor follows focus

Screen readers in a terminal read the text where the cursor is. It was hidden except in a text field, and stayed wherever the last change was drawn, so moving through buttons, checkboxes and list rows with Tab said nothing about them. Each frame now leaves it at the start of the focused control, still hidden.

`Buffer::hidden_cursor` and `Buffer::set_hidden_cursor` hold the place.

---
"leptoskit_gtk": patch
---

# Readable plain controls on Linux

A `TextInput`, `TextArea` or `Button` without a background of its own took the text color of the page but kept the fill of the desktop's theme. On a dark page under a light theme that was white text on white, and black on black the other way round. The page now shows through, as in the browser, and the control keeps a thin border in the text color.

Selected text in a `TextInput` keeps the field's text color. The theme's own color for it was too dark to read on a dark field, whether or not the field had a background.

A `Button` with only a border or rounded corners no longer has the theme's button drawn behind them.

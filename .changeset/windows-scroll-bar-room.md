---
"leptoskit_native": patch
"leptoskit_windows": patch
"leptoskit_yoga": patch
---

# Windows pages leave room for their scroll bar

A page that scrolls was laid out as wide as its window, so the scroll bar covered its right edge and a second bar came up below it to reach what was covered. As in a browser, the content now takes the width beside the bar.

A backend of your own whose bars take room from the content says how much with `NativeBackend::scroll_bar_width`.

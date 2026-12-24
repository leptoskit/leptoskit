---
"leptoskit_devtools": minor
"leptoskit_bridge_ffi": minor
---

# Outline every change in a native app

A guided review on a phone outlined one element and said nothing about it. iOS, Android, and macOS apps now outline everything that changed on the screen, up to twelve elements, with the same colors and words as in the browser: "New", "Changed text, background", "Gone after".

A platform host reads what to draw with the new `lk_devtools_overlay`, next to `lk_devtools_highlight`.

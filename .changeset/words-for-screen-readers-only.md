---
"leptoskit_native": minor
"leptoskit_cli": patch
---

# `sr-only` leaves words to screen readers

The class `sr-only` takes an element out of sight and out of the layout, and screen readers still get it, on every platform. `not-sr-only` shows it again, as in `sr-only md:not-sr-only`. Both were refused as unknown classes.

`ToastViewport` uses it for the words it has screen readers announce. They used to show as plain text in the corner of the screen, beside the toast itself.

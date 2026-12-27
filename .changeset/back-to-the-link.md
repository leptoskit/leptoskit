---
"leptoskit_router": patch
"leptoskit_native": minor
"leptoskit_cli": patch
---

# Going back leads to the link that was opened

In a native app, going back moved a screen reader's cursor to the heading of the screen, and someone in a long list had to find their place again. It now moves to the link they had followed, or to the heading when the link is gone. Links in a `For` are built later, and there it is still the heading.

`Arrival::lead_to` is new, for an app with a router of its own.

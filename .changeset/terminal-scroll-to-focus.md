---
"leptoskit_tui": patch
---

# Scroll a terminal page to the control with focus

Tab moved the focus to a control below the edge of a `ScrollView` and the page stayed where it was, so the control that would answer the keys could not be seen. Every page around the control now scrolls as little as it takes to show it, also when the app moves the focus or sends the reader to a heading. A click leaves the page alone.

Focus that moves in a commit from a timer or a finished call is also reported at once. Before, its `Blur` and `Focus` events waited for the next key.

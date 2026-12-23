---
"leptoskit_native": minor
---

# Hear focus come and go with `on_focus` and `on_blur`

`on_focus` runs when focus comes to an element or to one inside it, and `on_blur` when it leaves. Both take a closure, like `on_press`, so a field can check what was typed once the person is done with it. Before, this took `.on(NativeEventSlot::Blur, ..)` and an `EventOutcome`, which still work.

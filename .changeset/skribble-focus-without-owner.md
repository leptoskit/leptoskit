---
"leptoskit_skribble": patch
---

# Build Skribble controls outside a reactive owner

A focusable Skribble control (`WiredButton`, `WiredCheckbox`, `WiredRadio`, `WiredSwitch`, `WiredInput`, a pressable map pin, or a `FocusOutline` of your own) built outside any reactive owner no longer panics with "the `sandboxed-arenas` feature is active, but no Arena is active". Such a build happens when a test renders a control once, and the panic came whenever leptos' `sandboxed-arenas` feature was on, which a server build that links `leptos_axum` turns on. `FocusOutline` now keeps its focus state in a reference-counted signal, which needs no arena; under a screen it still remembers that state across rebuilds as before.

---
"leptoskit_native": minor
"leptoskit_web": patch
---

# `remember` keeps its value inside `Show` and `For`

A value remembered inside `Show`, `For`, `Suspense` or `ErrorBoundary` started over each time that part of the screen updated on its own, and in the browser each time the screen was rebuilt. A press inside a `Show` that counted, opened something or moved focus could lose its effect at once. Such a part now keeps what was remembered inside it, until it stops asking for it.

This also covers what is built on `remember`: a `FocusRequest`, a `RevealRequest`, `use_shortcut`, and the `Tabs`, `RadioGroup`, `Menu` and `ComboBox` of `leptoskit_aria`.

In a `For`, a remembered value now follows its row when rows move, as `remember_keyed` does. Before, it stayed at its position.

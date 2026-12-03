---
"leptoskit_native": minor
---

# Build a native screen once per event, or not at all

Inside an event handler, or a task the runtime polls, `leptoskit::guest::render()` now asks for one build when the turn ends instead of building at once, however many times it is called. A handler that renders by hand on a screen that keeps its state in plain values used to build it twice, and a task spawned from a handler now settles with the handler's turn rather than in the middle of it.

The new `leptoskit::guest::unchanged()` tells the runtime that the event being handled changed nothing the screen shows, so a screen that keeps its state in plain values is not built again for it. A signal the handler wrote still updates what reads it.

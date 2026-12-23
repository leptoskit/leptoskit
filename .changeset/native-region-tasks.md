---
"leptoskit_native": patch
---

# Let a list's row ask for a render while it is built

A component or a row of a `For` that called `guest::render`, `guest::flush` or `guest::poll` while it was built stopped a native app. The runtime was still changing the tree the call wanted to read. The call now waits: the row is shown, its tasks run, and the view is built again before the turn ends.

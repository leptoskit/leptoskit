---
"leptoskit_native": patch
---

# Let a region start a task while it is built in a native app

A `For` or `Show` whose content called `guest::spawn` or `guest::render` as it was first built stopped an iOS, Android or desktop app with "RefCell already mutably borrowed", for example a page that asks for its data there. The task now runs once the region is in the tree, as it does in a browser, and what it writes is shown.

---
"leptoskit_native": patch
---

# Commit a native screen once however many lists changed

Each `For` or `Show` that changed was a commit of its own, and the host read the whole screen for every one after the first. A press that changed many of them on a large screen ended in "render work limit exceeded; reload the guest", and the window went empty. The runtime now commits once at the end of the turn, which is also less work for a small screen.

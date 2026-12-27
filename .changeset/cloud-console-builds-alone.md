---
"leptoskit_cloud_app": patch
---

# Build the Cloud console crate without its web feature

`leptoskit_cloud_app` failed to compile with its default features, because the sign-in screen's timers called the web runtime without asking for it. It builds on its own again.

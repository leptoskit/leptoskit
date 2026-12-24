---
"leptoskit_cli": patch
---

# `lk dev` keeps the app running while it rebuilds

`lk dev` used to stop the app's server before it built a change, so the page stopped answering until the build was done, and stayed down when the build failed. The version you have now keeps running until the next one is ready. On Windows, where a running program can't be replaced, it still stops first.

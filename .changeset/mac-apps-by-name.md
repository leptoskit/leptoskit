---
"leptoskit_cli": patch
"leptoskit_testing": patch
---

# Mac apps are found by name on another Mac too

`--app TextEdit` and `lk device open TextEdit` now also work on a Mac that you reach with `--remote`, where only the bundle id did. `lk device apps --kind macos` lists the apps of a Mac. A name that no app has is an error that lists the choices. Before, macOS asked the person at the Mac to pick an app, and the command waited for that.

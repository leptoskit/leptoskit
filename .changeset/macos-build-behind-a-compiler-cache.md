---
"leptoskit_cli": patch
---

# Build Mac apps behind a compiler cache

`lk build --platform macos` now tells the compiler where Apple's SDK is. When a compiler cache stood in for Xcode's compiler, a build used to stop with `'os/log.h' file not found` unless you set `SDKROOT` yourself. A value you set still wins.

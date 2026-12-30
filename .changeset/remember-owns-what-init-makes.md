---
"leptoskit_native": patch
"leptoskit_reactive": patch
---

# Keep what a remembered value is made from

A `Memo`, a signal or an effect created inside the closure of `remember` or `remember_keyed` now lives exactly as long as the remembered value. In the browser it was disposed the next time the screen was built, so an app that kept the handle stopped with a use-after-dispose error. In a native app it was never disposed, and an effect kept running after its screen was gone.

---
"leptoskit_bridge_ffi": minor
"leptoskit_cli": minor
"leptoskit_platform_harmonyos": minor
---

# Run app-owned Rust services on HarmonyOS

HarmonyOS apps run app-owned Rust services (`rust-service-factory`), which the build used to leave out with a warning. The generated page starts the service before the guest, pumps when the service has an answer, and lets its work finish after the page closes. A project with its own `Index.ets` adds one line before `runtime.start`:

```ts
runtime.activate(() => this.wake());
```

`wake` is the current template's method that pumps and publishes. Starting the guest without it now fails with "the app's Rust service must be activated before the guest starts" on every platform, where the message used to blame the viewport.

---
"leptoskit_native": minor
---

# Run toasts in web and native apps

A `Toaster` moved on with `poll`, which takes an `Instant`. Web apps and generated native apps run as Wasm, where `Instant::now` panics, so no toast could open or leave there by itself.

`Toaster::poll_at` takes the time on any clock as a `Duration`, for example `Duration::from_millis(leptoskit::query::now_ms())`. It returns how long to wait until the next call, so an app sleeps instead of asking again and again. `pause_at` does the same for `pause`. `poll` stays for hosts that have an `Instant`, and returns the wait too.

[Toasts](https://leptoskit.dev/docs/guide/33-toasts.html) shows a screen that runs them.

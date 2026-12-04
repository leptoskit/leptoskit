---
"leptoskit_bridge_ffi": minor
"leptoskit_cli": patch
---

# Give Linux apps the display frame clock

`leptoskit::guest::next_frame` answered `Unavailable` on Linux, because the GTK runner offered no frame clock, so an app animating there could only follow a timer. `PluginHost` now offers one: `enable_frames` registers it, `wants_frame` says whether the guest waits for a frame, and `frame` resolves every wait and lets the guest render inside the same callback. `Frame` is re-exported from `leptoskit_bridge_ffi::app`.

The Linux runner that `leptoskit new` writes turns it on and drives it from the window's GTK frame clock, only while the guest waits, so an idle app draws no frames. An existing Linux runner gets it by calling `plugins.enable_frames(&mut host)?` after `generated::plugins` and running `PluginHost::frame` from a tick callback while `wants_frame` holds; see the runner template's `GuestWake`.

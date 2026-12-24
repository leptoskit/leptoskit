---
"leptoskit_native": minor
"leptoskit_wasm": patch
"leptoskit_gtk": patch
"leptoskit_windows": patch
"leptoskit_tui": patch
---

# Scroll an open popover with its anchor

On Linux, on Windows and in the terminal an open `Popover` or `Tooltip` stayed where it was when the page behind it scrolled, so a menu ended up beside something else. It now moves with the element it hangs from, as it already did on macOS, iOS and Android.

A backend whose platform doesn't move popovers itself says so with `NativeBackend::popovers_stay_put`, and a host that owns a `NativeSurface` calls `NativeSurface::follow_scroll` after a scroll. Apps don't need to change anything.

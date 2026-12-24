---
"leptoskit_appkit": patch
"leptoskit_bridge_ffi": patch
"leptoskit_native": patch
"leptoskit_wasm": patch
---

# Leave room for scroll bars on a Mac with a mouse

With a mouse, or with "Show scroll bars: Always" in System Settings, macOS puts a bar beside the content instead of over it. A page was laid out as if the bar weren't there, so it covered the right edge, and a second bar came up below for what was hidden. Generated Mac apps also showed empty bars around everything that could scroll.

The layout now leaves the bar's width free while there is more content than fits, as a browser does. A generated app follows the setting while it runs, such as when a mouse is plugged in. A bar without anything to scroll is hidden.

`HeadlessBackend::set_scroll_bar_width`, `NativeSurface::scroll_bars_changed` and `lk_app_set_scroll_bar_width` are new, for hosts that draw the widgets themselves.

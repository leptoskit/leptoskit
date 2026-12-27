---
"leptoskit_bridge_ffi": minor
"leptoskit_cli": minor
"leptoskit_config": minor
---

# Drop a macOS app's interface down from the menu bar

`[native.panel]` with `mode = "menu-bar"` shows a macOS app in a panel that slides down from its menu-bar item, instead of in a window opened from a menu:

```toml
[native]
mode = "menu-bar"

[native.panel]
width = 360
height = 480
symbol = "waveform"
```

A second click, a click elsewhere, Escape, or another app or Space puts it away. It takes the keyboard without bringing the app forward, stays inside the screen, and fades instead of sliding with Reduce Motion. An app with its own Swift host uses the same class, `MacStatusPanel`, with any view controller, and the build warns when such a host leaves `[native.panel]` unused.

`ConfigError` gains `InvalidPanel`.

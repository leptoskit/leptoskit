---
"leptoskit_appkit": minor
"leptoskit_bridge_ffi": minor
"leptoskit_cli": patch
"leptoskit_gtk": minor
"leptoskit_native": minor
"leptoskit_testing": minor
"leptoskit_wasm": minor
"leptoskit_web": minor
"leptoskit_windows": minor
---

# Tooltips, hover styles and right-clicks in desktop windows

- `Element::tooltip("Rename")` shows the platform's own tooltip: `title` in a browser, and the system tooltip in macOS, Windows, and Linux windows.
- `hover:` classes now apply in macOS, Windows, and Linux windows, as they do on the web. The window restyles the element itself, so moving the pointer never runs the app. `NativeSurface::hover` and `NativeSurface::hovered` do the same for a custom host.
- `Element::on_hover` and `Element::on_context_menu` report from macOS, Windows, and Linux windows, which ignored them before. On Windows the menu key reports as well, and on a Mac so does a Control-click.
- `DirectHost` now applies `active:` and `hover:` classes too, and `WidgetTester` has `hover` and `leave`.
- Only elements that use one of these are tracked (`RareProps::tracks_hover`, `tracks_context_menu`, and `tooltip`), and phones and watches are never sent them.

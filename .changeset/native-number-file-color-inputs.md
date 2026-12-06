---
"leptoskit_native": minor
"leptoskit_web": minor
"leptoskit": minor
"leptoskit_tui": minor
"leptoskit_gtk": patch
"leptoskit_appkit": patch
"leptoskit_uikit": patch
"leptoskit_windows": patch
"leptoskit_android": patch
"leptoskit_bridge_ffi": patch
"leptoskit_watch": patch
---

# Add NumberInput, FileInput, ColorPicker, and date pickers

Adds first-class cross-platform HTML input controls and builder helpers:

- New primitives: `NumberInput()` (`NativeKind::NumberInput`), `FileInput()` (`NativeKind::FileInput`), and `ColorPicker()` (`NativeKind::ColorPicker`), plus `.step(...)` and `.accept(...)` builders.
- Ergonomic date/time builders: `DatePicker()`, `TimePicker()`, and `DateTimePicker()`.
- Web (`leptoskit_web`): renders native `<input type="number|file|color|date|time|datetime-local">` with `<label for>`, bounds/step/accept/multiple attributes, controlled listeners, and browser-safe `FileList` filename reading.
- Native & TUI: wired across wire ABI (codes 29–31), terminal keyboard/mouse stepping, and desktop/mobile backends and bridge renderers.

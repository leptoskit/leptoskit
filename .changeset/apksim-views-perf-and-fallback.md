---
"leptoskit_cli": patch
"leptoskit_testing": patch
---

# Faster apksim control, view trees, and emulator fallback

Driving an Android app on `apksim` now reads the same labels, controls, popups, and scroll bounds as the Android Emulator, runs significantly faster, and falls back cleanly to the Android Emulator if automatic startup fails.

- `apksim` snapshots now read droidsim's `desc` content descriptions, normalize LeptosKit Android widget classes (`NativeLabel`, `PressButton`, `PressFrame`, `NativeTextArea`, `NativeNumberField`, `NativeCheckBox`, `NativeSlider`, `NativeScrollView`, `NativeSelectSpinner`), emit display dimensions on `<hierarchy>`, show only focused popup/dialog windows with clickable `ListView` rows, and clip `ScrollView` descendants to the visible viewport so partially scrolled fields do not tap behind bottom bars.
- Multi-step `lk device` journeys cache the resolved `apksim` instance and display size seeded from snapshots, combine `CTRL+A` + `DEL` into a single clear call (skipping clearing when a field is already empty), support multiline `\n` text entry, preserve Unicode/emoji on headless Linux hosts with non-UTF-8 locales, clean up ephemeral `lk-*` sandboxes on shutdown, and return a clear message pointing to `lk device open` when no app is running yet.
- Automatic Android launches (`lk dev` and `lk device boot` without `--android-runtime`) now fall back to the default Android Emulator if `apksim` fails to boot, `ANDROID_HOME` no longer shadows `ANDROID_SDK_ROOT` or `PATH` when stale, and `lk doctor` reports emulator fallback status when the Android CLI or `apksim` is unavailable.

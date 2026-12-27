# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.5.3](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.3) (2026-12-27)

### Changed

- **No package-specific changes were recorded; `leptoskit_plugin_android_alarm_manager` was updated to 0.5.3 as part of group `release`.**

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-26)

### Changed

- **No package-specific changes were recorded; `leptoskit_plugin_android_alarm_manager` was updated to 0.5.2 as part of group `release`.**

## [0.5.1](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.1) (2026-12-14)

### Changed

- **No package-specific changes were recorded; `leptoskit_plugin_android_alarm_manager` was updated to 0.5.1 as part of group `release`.**

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-12)

### Changed

#### No package-specific changes were recorded; `leptoskit_plugin_android_alarm_manager` was updated to 0.5.0 as part of group `release`.

## [0.4.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.4.0) (2026-12-02)

### Features

#### Android alarms that run app code

_Owner:_ Ifiok Jr. · _Introduced in:_ [24d6fbc](https://github.com/leptoskit/leptoskit/commit/24d6fbcae5293e9d397cd1d06938ce3ced7f6b54) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`leptoskit_plugin_android_alarm_manager` ports Flutter's `android_alarm_manager_plus`. Guests schedule one-shot and repeating Android `AlarmManager` alarms by integer ID, with exact, wakeup, allow-while-idle, alarm-clock and reschedule-on-reboot options, check and request the Android 12+ exact-alarm permission (or fall back to inexact timing), cancel and list alarms, and receive fired alarms through a bounded on-device queue that survives process death: `next()` waits for one, `drain()` takes the ones that fired while the app wasn't running. An alarm marked `headless` starts the app's guest without a window when no guest is running, so `handle_launch` can run app code for it within an eight-second budget. iOS, macOS, Windows, Linux, HarmonyOS and the browser return `Unavailable`.

The plugin declares its alarm and boot receivers with the `android-receivers` runtime metadata, which the host-project docs now describe. The Android host gains `NativeHeadlessGuest`, which runs the bundled guest with no window for a receiver or job and discards what it draws.

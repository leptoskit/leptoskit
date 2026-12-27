# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.5.3](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.3) (2026-12-27)

### Changed

- **No package-specific changes were recorded; `leptoskit_plugin_background` was updated to 0.5.3 as part of group `release`.**

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-26)

### Changed

- **No package-specific changes were recorded; `leptoskit_plugin_background` was updated to 0.5.2 as part of group `release`.**

## [0.5.1](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.1) (2026-12-14)

### Changed

- **No package-specific changes were recorded; `leptoskit_plugin_background` was updated to 0.5.1 as part of group `release`.**

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-12)

### Changed

#### No package-specific changes were recorded; `leptoskit_plugin_background` was updated to 0.5.0 as part of group `release`.

## [0.4.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.4.0) (2026-12-02)

### Fixes

- **Keep the Android foreground service type across restarts.** Android 14 and later throw `InvalidForegroundServiceTypeException` when a foreground service calls `startForeground` with type `0` or with an undeclared type bit. `leptoskit_plugin_background` now maps its `ForegroundServiceTypes` bitfield to Android's `ServiceInfo.FOREGROUND_SERVICE_TYPE_*` constants per SDK level (keeping `BackgroundState.serviceTypes` in crate numbering for the location and recorder plugins), persists the active configuration in app-private `SharedPreferences` so `WorkManager`, boot, and sticky restarts preserve the notification and service types instead of resetting them to zero, avoids restarting an already-running service from `BackgroundWorker`, catches boot-time foreground-service start restrictions in `BootReceiver`, and clears the saved configuration while cancelling the `WorkManager` periodic work in `stop`. _Owner:_ Ifiok Jr. · _Introduced in:_ [da952da](https://github.com/leptoskit/leptoskit/commit/da952dab48a239c2df6cc49a050720c9217c6bfe) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **Guard Android foreground starts, timeouts, and stop races.** `BackgroundService` now catches `SecurityException` and `IllegalStateException` around `startForeground`, retries once with `dataSync` alone (updating `BackgroundState.serviceTypes` to reflect only the running type) when another type fails, and stops while cancelling periodic work (leaving saved configuration intact) if nothing can be started. It also overrides `onTimeout(int, int)` on Android 15+ to leave the foreground and stop cleanly when a `dataSync` time limit expires while keeping the saved configuration and periodic work, checks runtime permissions before `BackgroundWorker` or `BootReceiver` call `startForegroundService`, keeps periodic work enqueued when nothing is persisted yet, and distinguishes worker/boot restarts from `BackgroundPlugin.start` so an in-flight worker cannot revive the service after `stop()`. _Owner:_ Ifiok Jr. · _Introduced in:_ [900d6c1](https://github.com/leptoskit/leptoskit/commit/900d6c1694e88bd443e46ad68bd1ddf3a595a1be) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **The background plugin no longer crashes iOS apps.** iOS ends an app that registers a `BGTaskScheduler` handler after launch finishes, or registers the same one twice, and the `background` plugin registered its handlers in `start`, which the guest calls once the app is already running. The handlers are now registered by `BackgroundPlugin.registerLaunchHandlers()`, which the generated iOS app delegate calls from `application(_:willFinishLaunchingWithOptions:)`; repeated calls are ignored, and a task whose identifier or background mode is missing from the app's `Info.plist` is skipped instead of registered. `start` now only schedules the next app refresh. An app whose `hosts/ios/App.swift` was generated before this keeps launching, and its `start` answers `Unavailable` on iOS until it adds the call. _Owner:_ Ifiok Jr. · _Introduced in:_ [1c9b39d](https://github.com/leptoskit/leptoskit/commit/1c9b39d6edb307df0591ef530ac490b4576942e9) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **Background-service checks see the running service.** On Android, the location and recorder plugins check that the `background` plugin's foreground service runs with the right type before they start in the background. They read that state by name, and it was never visible to them, so the check always failed and background location updates and background recording were refused even with the service running. The state is now a public field that release builds keep through R8. _Owner:_ Ifiok Jr. · _Introduced in:_ [a51c332](https://github.com/leptoskit/leptoskit/commit/a51c332f201e582ab58bcd8fb966cef5405442b9) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### Add the recorder plugin: continuous microphone segments

_Owner:_ Ifiok Jr. · _Introduced in:_ [0036fe4](https://github.com/leptoskit/leptoskit/commit/0036fe4b9d010f4c568d160e88d4550b2aa5e38a) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

Add a `leptoskit_plugin_recorder` crate with a typed binary guest client, Swift and Kotlin handlers, and automatic native registration under the runtime name `recorder`. It records the microphone continuously in the background as timed audio segments: AAC-LC, mono, `.m4a`, rotated at each boundary with no gap between segments, for apps that upload and transcribe each segment themselves.

`start` takes a directory inside the app's own data or cache directories and a segment length (default 300 s, clamped 5–3600 s), sample rate (default 16 kHz), AAC bitrate (default 24 kbps) and activity threshold (default −45 dBFS). `next_segment` is a cancellable wait that returns each finished segment with its path, start time, duration, size, peak level and `active_ms` — the milliseconds of 30 ms frames above the threshold — so the app can skip uploading quiet segments without decoding them. The plugin never deletes a delivered segment and never decides whether one is silent; the app owns both choices. `status` reports idle, recording, interrupted (a call or Siri), silenced (Android: another app holds the microphone) or failed with a reason, plus the open segment's start time.

A small append-only journal beside the segments survives a crash: the next `start` (or a `recover` call) delivers leftover finalised files as `ended_by = recovered` segments and deletes the truncated files that cannot be read, reporting each deletion once. iOS records through an `AVAudioEngine` input tap into an AAC `AVAudioFile`, configures `.playAndRecord` with `.mixWithOthers`, `.allowBluetooth` and `.defaultToSpeaker` so the owner's music and calls keep working, closes the segment on an interruption and resumes when the system allows it, and rebuilds the tap on route changes and after a media services reset; recording can only start in the foreground, and the `audio` background mode keeps it running. Android records `AudioRecord` PCM into a `MediaCodec` AAC encoder and `MediaMuxer` on its own thread, reports `silenced` through the audio recording callback, and requires the `background` plugin's microphone-typed foreground service for background recording — which Android 14 cannot start from `BOOT_COMPLETED`, so the owner must open the app once after a reboot. The `background` plugin now exposes the running service's type mask so `start` can fail with a clear error instead of recording into a process the system will kill.

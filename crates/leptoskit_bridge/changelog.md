# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.6.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.6.0) (2027-01-02)

### Features

#### Guard app-wide recovery across mobile scenes

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1519](https://github.com/leptoskit/leptoskit/pull/1519)

On iOS and Android, call `leptoskit::guest::rollout::capture_recovery` before saving or reconciling all scenes. Pass the captured receipt to `saved_or_recovered_with` only after the save is durable. A new grant invalidates the receipt even if the operation finishes during the save. Capture again and reconcile the newer work before acknowledging it.

An older host cannot acknowledge a guarded save. An explicitly disabled host returns `RecoveryCapture::Disabled`. Keep `saved_or_recovered` for single-owner flows that exclude new grants through acknowledgement.

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-27)

### Features

- **Check mobile rollout decisions from a Wasm guest.** On iOS and Android, `leptoskit::guest::rollout` lets an app check for a signed deadline, protect an operation before it starts and acknowledge recovery after saving. An explicit disabled reply keeps the app's existing flow. A missing or failed host cannot grant new sensitive work. Cancelling a wait or closing the guest never clears the hold on updates. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1515](https://github.com/leptoskit/leptoskit/pull/1515)

## [0.5.1](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.1) (2026-12-14)

### Changed

- **No package-specific changes were recorded; `leptoskit_bridge` was updated to 0.5.1 as part of group `release`.**

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-12)

### Fixes

- **Plugin calls say how they failed.** `CallRecord` has a new `error` field: for a plugin call that answered with an error, its message, such as "permission denied". The bridge fills it in, including for an answer that became an error because its grant was revoked, so DevTools shows why a call failed rather than only that it did. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1449](https://github.com/leptoskit/leptoskit/pull/1449)

## [0.4.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.4.0) (2026-12-02)

### Features

#### The camera is off while the app is out of sight

_Owner:_ Ifiok Jr. · _Introduced in:_ [4d0921b](https://github.com/leptoskit/leptoskit/commit/4d0921b29b073143d13c18226ecee964b02ba06a)

On iOS and Android, an `xr` session on a phone now uses the camera and the sensors only while the app is on screen. Before, an app could open the camera from behind another app, such as behind Settings when the person allowed it there, and kept it open when they switched away. A session is suspended when the app leaves the screen and runs again, with the configuration it was last given, when it comes back. A session started or changed out of sight opens nothing until then, and the call answers with the features it got. A permission dialog over the app, the app switcher, and split screen suspend nothing. Headset sessions are left to their own runtime.

On Android phones without ARCore, a session whose camera another app took closes it, goes on without the picture, and opens it again when it can.

Apps can follow the same signal. `leptoskit::lifecycle::app_state` answers `AppState::Active`, `Inactive`, or `Background`, and `app_state_change(from)` waits for it to be something else, on iOS, Android, and in the browser, where it follows `document.visibilityState`. Other platforms, and apps built before this, answer `Unavailable`.

On Android, `next_frame` no longer resolves while the app is out of sight; the wait lasts until it is back, as it already did on iOS and in a browser.

For hosts, the bridge adds `lk_app_enable_lifecycle` and `lk_guest_set_lifecycle`; `AppContext::lifecycle` gives Rust plugins the app's state. For backends, `leptoskit_xr` adds `Backend::{pause, resume}`, `CameraSource::running`, and `XrRuntime::{with_lifecycle, sync_lifecycle, settled}`, each with a default or beside what was there.

## [0.3.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.3.0) (2026-11-06)

### Breaking changes

#### leptoskit_bridge: the plugin transport

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #429](https://github.com/leptoskit/leptoskit/pull/429)

`leptoskit_bridge` is the bounded binary transport between a Wasm guest and the native plugins it is allowed to call.

The host registers each plugin and grants its methods, so an over-the-air bundle cannot add native capabilities. Every call is bounded in size and number, is cancelled when the guest drops it, and fails with error codes the Swift, Kotlin, and C++ hosts share. Most apps never name it directly; each runtime plugin wraps it in a typed `guest` module.

### Features

#### Try native plugins written only in Rust

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #506](https://github.com/leptoskit/leptoskit/pull/506)

Set `native.experimental-rust-plugins = true` in `leptoskit.toml` to use the experimental pure-Rust `clipboard` and `haptics` plugins on iOS, macOS, and Android in place of their Swift and Kotlin versions. Without the setting, builds keep the Swift and Kotlin versions.

A plugin of your own can do the same in its `[package.metadata.leptoskit.runtime]` tables. With `rust-context = true`, its factory receives a `leptoskit_bridge::AppContext`, whose `platform()` lends the host's native handles: the `JavaVM` and app `Context` on Android, and the on-screen view controller on iOS and macOS. With `rust-main-thread = true`, its calls run on the platform's UI thread, which UIKit, AppKit, and most Android UI APIs require (`App::install_main` installs such a plugin by hand). Mark a platform's registration `experimental = true` to use it only when the setting is on.

### Fixes

- **Correct README claims about generated renderers, accessibility, runtime plugin registration, password screens, RPC macros, and interpreter updates.** Share crate summaries with Rust documentation and derive MSRV badges from Cargo through MDT templates, with a documentation drift check. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #515](https://github.com/leptoskit/leptoskit/pull/515)

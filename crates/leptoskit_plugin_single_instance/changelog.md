# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.5.3](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.3) (2026-12-27)

### Changed

- **No package-specific changes were recorded; `leptoskit_plugin_single_instance` was updated to 0.5.3 as part of group `release`.**

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-26)

### Changed

- **No package-specific changes were recorded; `leptoskit_plugin_single_instance` was updated to 0.5.2 as part of group `release`.**

## [0.5.1](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.1) (2026-12-14)

### Changed

- **No package-specific changes were recorded; `leptoskit_plugin_single_instance` was updated to 0.5.1 as part of group `release`.**

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-12)

### Fixes

- **Release the instance lock when its guard drops.** Dropping an `InstanceGuard` now unlocks the identity before closing its descriptor. On macOS and Linux a lock belongs to the open file description, and a child forked by a concurrent subprocess spawn briefly inherits that description. Closing the guard's descriptor alone left the identity locked until the child exec'd, so a relaunch in that window believed another instance was running and exited as a second launch. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1141](https://github.com/leptoskit/leptoskit/pull/1141)

## [0.4.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.4.0) (2026-12-02)

### Features

- **Electron desktop parity, first wave.** Desktop hosts get Electron-shaped lifecycle APIs without embedding Chromium: `power_monitor` for suspend/resume/lock/AC events and Windows idle queries, `deep_link` for inbound URL/file activations and association descriptors, `updater` hooks with pluggable backends (separate from code push), and second-launch argument handoff on `single_instance`. Docs map Electron concepts to leptoskit plugins and name the remaining gaps. _Owner:_ Ifiok Jr. · _Introduced in:_ [e4009fd](https://github.com/leptoskit/leptoskit/commit/e4009fd59c9cbe0bc1ebb4391484882e74d0374e) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

## [0.3.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.3.0) (2026-11-07)

### Features

#### leptoskit_plugin_single_instance: second-launch handoff

_Owner:_ [@ifiokjr](https://github.com/ifiokjr)

When `acquire` returns `None`, `notify_running` can leave a bounded UTF-8 activation mailbox for the owner to `poll_activation`. Window focus remains host-owned.

### Breaking changes

#### leptoskit_plugin_single_instance: single-instance locks

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #429](https://github.com/leptoskit/leptoskit/pull/429)

`leptoskit_plugin_single_instance` is the native-host plugin for explicit process-lifetime instance locks.

Native hosts construct it explicitly; it is not a guest plugin and installs nothing by default. Call `InstanceGuard::acquire` before constructing the app and keep the guard alive; macOS, Linux, and Windows release the OS lock on drop or process exit, including a crash. It only provides mutual exclusion: a second launch gets `None` and does not forward its arguments or focus the first instance's window.

### Fixes

- **Correct README claims about generated renderers, accessibility, runtime plugin registration, password screens, RPC macros, and interpreter updates.** Share crate summaries with Rust documentation and derive MSRV badges from Cargo through MDT templates, with a documentation drift check. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #515](https://github.com/leptoskit/leptoskit/pull/515)

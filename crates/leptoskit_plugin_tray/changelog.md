# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.6.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.6.0) (2027-01-02)

### Changed

#### No package-specific changes were recorded; `leptoskit_plugin_tray` was updated to 0.6.0 as part of group `release`.

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-27)

### Features

- **Keep a tray icon's menu for the right click.** `TrayHost::set_menu_on_left_click(id, false)` opens the menu on a right click only, so a left click can show something else, such as a panel. Left clicks still arrive as events. On Linux the desktop already works that way. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1543](https://github.com/leptoskit/leptoskit/pull/1543)

### Fixes

- **Upgrade the Linux tray backend to ksni 0.4.** The Linux tray now uses `ksni` 0.4 on zbus 6, clearing RUSTSEC-2026-0724. Tray behavior is unchanged; click and menu callbacks ignore the activation token the backend now supplies. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1771](https://github.com/leptoskit/leptoskit/pull/1771)

## [0.5.1](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.1) (2026-12-14)

### Changed

- **No package-specific changes were recorded; `leptoskit_plugin_tray` was updated to 0.5.1 as part of group `release`.**

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-12)

### Changed

#### No package-specific changes were recorded; `leptoskit_plugin_tray` was updated to 0.5.0 as part of group `release`.

## [0.4.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.4.0) (2026-12-02)

### Changed

#### No package-specific changes were recorded; `leptoskit_plugin_tray` was updated to 0.4.0 as part of group `release`.

## [0.3.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.3.0) (2026-11-06)

### Breaking changes

#### leptoskit_plugin_tray: tray icons

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #429](https://github.com/leptoskit/leptoskit/pull/429)

`leptoskit_plugin_tray` is the native-host plugin for explicitly owned native desktop tray icons with bounded events.

Native hosts construct it explicitly; it is not a guest plugin and installs nothing by default. The host calls `TrayHost::install` after its event loop starts and owns removal; Linux uses the GTK-free KSNI backend, and mobile and the browser have no tray.

### Fixes

- **Correct README claims about generated renderers, accessibility, runtime plugin registration, password screens, RPC macros, and interpreter updates.** Share crate summaries with Rust documentation and derive MSRV badges from Cargo through MDT templates, with a documentation drift check. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #515](https://github.com/leptoskit/leptoskit/pull/515)

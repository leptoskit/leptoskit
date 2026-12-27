# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.5.3](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.3) (2026-12-27)

### Changed

- **No package-specific changes were recorded; `leptoskit_plugin_cellular` was updated to 0.5.3 as part of group `release`.**

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-26)

### Changed

- **No package-specific changes were recorded; `leptoskit_plugin_cellular` was updated to 0.5.2 as part of group `release`.**

## [0.5.1](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.1) (2026-12-14)

### Changed

- **No package-specific changes were recorded; `leptoskit_plugin_cellular` was updated to 0.5.1 as part of group `release`.**

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-12)

### Changed

#### No package-specific changes were recorded; `leptoskit_plugin_cellular` was updated to 0.5.0 as part of group `release`.

## [0.4.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.4.0) (2026-12-02)

### Features

- **Cellular carrier and radio snapshot.** `leptoskit_plugin_cellular` reads carrier name, MCC/MNC, radio generation, and VoIP allowance when the platform exposes them. Unknown, Unavailable, and Restricted stay explicit. iOS uses CoreTelephony, Android uses permission-light TelephonyManager fields, and desktop plus the browser answer Unavailable. _Owner:_ Ifiok Jr. · _Introduced in:_ [55eb268](https://github.com/leptoskit/leptoskit/commit/55eb268983de0dbd62740a84d2f0e8202a475bb7) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

## [0.3.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.3.0) (2026-11-08)

### Features

#### leptoskit_plugin_cellular: carrier and radio snapshot

`leptoskit_plugin_cellular` is the leptoskit plugin for carrier name, MCC/MNC, radio generation, and VoIP allowance snapshots. Unknown, Unavailable, and Restricted stay explicit; values are never invented. iOS uses CoreTelephony, Android uses permission-light TelephonyManager fields, desktop and the browser answer Unavailable, and camera-style waits are out of scope for this MVP.

# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.5.3](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.3) (2026-12-27)

### Changed

- **No package-specific changes were recorded; `solana_kit_leptoskit` was updated to 0.5.3 as part of group `release`.**

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-26)

### Changed

- **No package-specific changes were recorded; `solana_kit_leptoskit` was updated to 0.5.2 as part of group `release`.**

## [0.5.1](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.1) (2026-12-14)

### Changed

- **No package-specific changes were recorded; `solana_kit_leptoskit` was updated to 0.5.1 as part of group `release`.**

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-12)

### Fixes

- **Publish `solana_kit_leptoskit` with LeptosKit.** `solana_kit_leptoskit` now depends on the Solana Kit SDK from crates.io (0.2.2+, which includes the Android Kotlin wallet sources) instead of a pinned git revision, and joins the lockstep LeptosKit release group so its version follows LeptosKit on every release. A one-time 0.4.0 backfill publishes `solana_kit_leptoskit` 0.4.0 for LeptosKit 0.4.0 users. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1090](https://github.com/leptoskit/leptoskit/pull/1090)

## solana_kit_leptoskit [0.3.1](https://github.com/leptoskit/leptoskit/releases/tag/solana_kit_leptoskit/v0.3.1) (2026-12-02)

### Features

#### Solana wallet integration for LeptosKit apps

_Owner:_ Ifiok Jr. · _Introduced in:_ [bc777be](https://github.com/leptoskit/leptoskit/commit/bc777be7e731ed407411c613932e51233849ce5e)

`solana_kit_leptoskit` now lives in the LeptosKit workspace. The adapter offers an Android Mobile Wallet Adapter connection, a local signing session on supported native hosts, browser wallet controls, and host-routed Solana RPC and REST transports.

The Android generator lets a selected runtime plugin list direct Cargo dependency aliases in `android-source-dependencies`. It copies those dependencies' Kotlin alongside the plugin. The Solana plugin uses this to register its LeptosKit bridge wrapper while sharing wallet discovery, launch, and entropy with Solana Kit.

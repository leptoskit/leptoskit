# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.6.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.6.0) (2027-01-02)

### Features

#### Desktop CodePush, native auto-updater, and Cloud updates

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1908](https://github.com/leptoskit/leptoskit/pull/1908)

- **Desktop CodePush (macOS, Windows, Linux)**: Generated macOS, Linux, and Windows hosts now support over-the-air Wasm updates, including seamless **in-app hot refresh** without restarting (`WasmHost::replace_guest` / `App::replace_guest` / `launch_staged_in_app`), background staging, startup crash rollback, and automatic old-bundle cleanup.
- **Native Desktop Auto-Updater (`leptoskit_plugin_updater`)**: Full Electron `autoUpdater`-class updates for macOS, Windows, and Linux supporting **LeptosKit Cloud** feeds (`/_leptoskit/updates/{org}/{project}/{env}`) and **self-hosted** update servers (`updater_router` / `lk updater serve`) or static CDNs. Supports user prompts (`Prompt`), **forced / mandatory background download, atomic binary/bundle swap, and runtime restart** (`ForceBackground` / `mandatory: true`), and `InstallOnQuit`. Enforces cryptographic Ed25519 + OS-native signatures by default on **macOS and Windows**, while keeping signatures **optional/configurable on Linux**. Includes automatic post-boot cleanup of old versions and caches (`RetentionPolicy` & `VersionStore::cleanup`).
- **LeptosKit Cloud & CLI**: Built-in CodePush (`/_leptoskit/codepush/...`) and native desktop auto-updater (`/_leptoskit/updates/...`) endpoints with O(1)-RAM streaming delivery, signed release enforcement, staged rollout controls, and automatic retention sweeping. New `lk updater` subcommands (`keygen`, `release`, `publish`, `serve`, `check`, `prune`, `rollout`, `retention`), plus `lk codepush publish --cloud`, `lk codepush release --binary-deltas`, and `lk codepush prune`.
- **Configuration & Schemas**: Added `[updater]` (and per-target `[targets.<name>.updater]`) plus desktop `[codepush]` `activation` (`in-app`, `next-launch`, `force-restart`) and `retain_previous_versions`, and regenerated the published JSON Schemas.
- **OTA Performance**: Gear rolling-hash delta generation with flat chained tables and L1 bucket bitset, compact `LKD2` binary delta wire format (`.lkdelta`), 64 KiB constant-memory streaming patching, header-only container reads, O(1) `ReleaseStore` lookups, SHA-256-keyed `VerifiedCache`, and shared `wasmi::Engine` pooling for fast in-app Wasm hot reload.

#### One-step desktop updates and GitHub Releases forwarding

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1926](https://github.com/leptoskit/leptoskit/pull/1926)

Setting up native desktop auto-updates and CodePush now takes a single command, and LeptosKit Cloud can host signed desktop update feeds for free by forwarding downloads straight to GitHub Releases.

- **`lk updater init`**: generates Ed25519 signing keys outside the repository, writes `[cloud]`, `[updater]` (including optional `github_repo`), `[codepush]` (`--with-codepush`), and `native.plugins = ["updater"]` into `leptoskit.toml`, wires `leptoskit/updater` and `leptoskit_plugin_updater` across the app crate and macOS/Linux/Windows hosts, and scaffolds a desktop-only `UpdateBanner` component.
- **Free zero-egress LeptosKit Cloud forwarding to GitHub Releases**: pass `--github-release owner/repo@vX.Y.Z`, `--from-github` (reading `[updater].github_repo`), or `--external-base-url` with `--publish` to `lk updater release` or `lk updater publish`. LeptosKit Cloud serves the signed manifest, rollout cohorts, and kill switches while responding to artifact downloads with a `307 Temporary Redirect` directly to GitHub Releases — zero Cloud storage or egress, with full Ed25519, SHA-256, and OS signature verification on the client.
- **Desktop plugin & host fixes**: fixes `leptoskit_plugin_updater` runtime metadata (`tui` instead of unsupported `watchos`/`wearos`), makes `native.plugins = ["updater"]` skip mobile/non-desktop targets safely, fixes macOS `"in-app"` CodePush activation parsing, and forwards `auto_download` and `install_on_quit` from `[updater]` into desktop hosts.
- **End-to-end desktop OTA tests & advisory CI**: adds live Linux/macOS/Windows integration tests covering on-the-fly CodePush guest hot-swaps (with trap rollback and cleanup) and native auto-updater atomic swap + real process relaunch (direct `LKD2` deltas and `307` GitHub Releases forwarding), plus a non-required cross-OS workflow in `.github/workflows/desktop-ota-e2e.yml`.

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-27)

### Changed

- **No package-specific changes were recorded; `leptoskit_plugin_updater` was updated to 0.5.2 as part of group `release`.**

## [0.5.1](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.1) (2026-12-14)

### Changed

- **No package-specific changes were recorded; `leptoskit_plugin_updater` was updated to 0.5.1 as part of group `release`.**

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-12)

### Changed

#### No package-specific changes were recorded; `leptoskit_plugin_updater` was updated to 0.5.0 as part of group `release`.

## [0.4.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.4.0) (2026-12-02)

### Features

#### Add menu roles, iOS menu bar, and signed updater feeds

_Owner:_ Ifiok Jr. · _Introduced in:_ [b53298d](https://github.com/leptoskit/leptoskit/commit/b53298d6db24da853e8c2a3d53fa2f6df303b489) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

- `leptoskit_plugin_menu` adds standard OS `MenuRole` predefined items (`Role(MenuRole::Copy)`, `About`, `Quit`, `Undo`, `Redo`, …), mutually-exclusive `Radio` items, `ContextMenu()` / `ContextMenuHost` / `MemoryContextMenuHost`, and `leptoskit_plugin_menu::ios` for iOS & iPadOS `UIMenuBuilder` menu bars (`IosMenuBar`, `IosMenuSection`, `IosMenuPlacement`) and `UIKeyCommand` hardware shortcuts.
- `leptoskit_plugin_updater::feed` adds signed release-manifest desktop auto-updating (`ReleaseManifest`, `PlatformArtifact`, `TargetPlatformId`, `UpdateChannel`, `UpdatePolicy`, `SemVer`, `IntegrityVerifier` with built-in FIPS 180-4 SHA-256 verification, `FeedTransport`, and `FeedBackend`).

- **Electron desktop parity, first wave.** Desktop hosts get Electron-shaped lifecycle APIs without embedding Chromium: `power_monitor` for suspend/resume/lock/AC events and Windows idle queries, `deep_link` for inbound URL/file activations and association descriptors, `updater` hooks with pluggable backends (separate from code push), and second-launch argument handoff on `single_instance`. Docs map Electron concepts to leptoskit plugins and name the remaining gaps. _Owner:_ Ifiok Jr. · _Introduced in:_ [e4009fd](https://github.com/leptoskit/leptoskit/commit/e4009fd59c9cbe0bc1ebb4391484882e74d0374e) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

## [0.3.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.3.0) (2026-11-07)

### Features

#### leptoskit_plugin_updater: native updater hooks

_Owner:_ [@ifiokjr](https://github.com/ifiokjr)

Installed-application updater hooks (check, download, install-and-restart, status) with pluggable backends. Distinct from `leptoskit_codepush` guest/Wasm updates. Ships `UnavailableBackend` and `MemoryBackend`; production feeds remain host-owned.

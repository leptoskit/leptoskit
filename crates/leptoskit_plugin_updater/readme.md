<h1 align="center">leptoskit_plugin_updater</h1>

<p align="center">
  <strong>leptoskit_plugin_updater</strong> is the leptoskit plugin for installed native application update hooks.
</p>

<br>

<p align="center">
  <a href="#overview"><strong>Overview</strong></a> ·
  <a href="#how-it-fits"><strong>How it fits</strong></a> ·
  <a href="#use-it"><strong>Use it</strong></a> ·
  <a href="#learn-more"><strong>Learn more</strong></a> ·
  <a href="https://docs.rs/leptoskit_plugin_updater"><strong>Docs</strong></a> ·
  <a href="https://github.com/leptoskit/leptoskit"><strong>Repository</strong></a>
</p>

<br>

<!-- {=crateBadges|replace:"CRATE_NAME":"leptoskit_plugin_updater"} -->

<p align="center">
  <a href="https://crates.io/crates/leptoskit_plugin_updater"><img alt="crates.io" src="https://img.shields.io/crates/v/leptoskit_plugin_updater.svg"></a>
  <a href="https://docs.rs/leptoskit_plugin_updater"><img alt="docs.rs" src="https://docs.rs/leptoskit_plugin_updater/badge.svg"></a>
  <a href="https://github.com/leptoskit/leptoskit/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/leptoskit/leptoskit/actions/workflows/ci.yml/badge.svg"></a>
  <a href="https://github.com/leptoskit/leptoskit/blob/main/Cargo.toml"><img alt="MSRV" src="https://img.shields.io/badge/MSRV-1.95.0-blue.svg"></a>
  <a href="https://opensource.org/license/unlicense"><img alt="License: Unlicense" src="https://img.shields.io/badge/license-Unlicense-blue.svg"></a>
</p>

<!-- {/crateBadges} -->

<br>

## Overview

Full native desktop auto-updater for macOS, Windows, and Linux — supporting **LeptosKit Cloud** feeds (`/_leptoskit/updates/{org}/{project}/{env}`) and configurable **self-hosted** update servers (`updater_router` / `lk updater serve`) or static CDNs. Supports user-prompted updates (`Prompt`), forced/mandatory background updates (`ForceBackground` / `mandatory: true`) that download, atomically replace, and restart at runtime, `InstallOnQuit`, per-OS signing policies (Ed25519 + `codesign`/Authenticode required by default on macOS and Windows; optional/configurable on Linux), constant-memory 64 KiB `LKD2` binary delta patching, and automatic cleanup of old versions. Wasm guest over-the-air updates (including in-app hot refresh) stay in `leptoskit_codepush`.

## How it fits

<!-- {=p_updaterSummary} -->

Full native desktop auto-updater for macOS, Windows, and Linux, matching and extending Electron's `autoUpdater`, with automatic `native.plugins = ["updater"]` host registration from `[updater]` in `leptoskit.toml`:

- Built-in **LeptosKit Cloud** update feeds (`/_leptoskit/updates/...`) and configurable **self-hosted** update servers (`updater_router` / `lk updater serve`) or CDNs.
- User-prompted updates (`UpdateMode::Prompt`), **forced / mandatory background updates** (`UpdateMode::ForceBackground` or `mandatory: true`) that download, atomically replace, and restart at runtime, and `InstallOnQuit`.
- Per-OS signing policies (**signed required on macOS and Windows** via Ed25519 + `codesign` / Authenticode; **optional/configurable on Linux**).
- Constant-memory (64 KiB RAM) streaming downloads with HTTP `Range` resume and **`LKD2` binary delta patching**.
- Crash-safe atomic replacement, rollback tracking, and **automatic cleanup of old versions** (`RetentionPolicy` & `VersionStore::cleanup`).

<!-- {/p_updaterSummary} -->

## Use it

```rust,ignore
use leptoskit_plugin_updater::AutoUpdater;
use leptoskit_plugin_updater::UpdateChannel;
use leptoskit_plugin_updater::UpdateMode;

let updater = AutoUpdater::builder("1.0.0", "/path/to/updater-state")
	.cloud("https://cloud.leptoskit.dev", "acme", "studio", "production")
	.channel(UpdateChannel::Stable)
	.mode(UpdateMode::Prompt) // or UpdateMode::ForceBackground / UpdateMode::InstallOnQuit
	.public_keys(["<64-hex Ed25519 public key>"])
	.build()?;

updater.confirm_and_cleanup()?; // confirms a newly swapped version and prunes old backups
let status = updater.check()?;
```

## Learn more

- [Code push and desktop auto-updates](https://leptoskit.dev/docs/guide/05-code-push.html)
- [Electron → leptoskit map](https://leptoskit.dev/docs/platforms/electron.html)
- [Plugin inventory](https://leptoskit.dev/docs/platforms/plugin-inventory.html)
- [Repository](https://github.com/leptoskit/leptoskit)

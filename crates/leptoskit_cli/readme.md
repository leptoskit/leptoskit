<h1 align="center">leptoskit_cli</h1>

<p align="center">
  <a href="https://leptoskit.dev/"><img src="https://raw.githubusercontent.com/leptoskit/leptoskit/main/docs/src/assets/mark.svg" alt="leptoskit" width="64"></a>
</p>

<p align="center">
  <strong>leptoskit_cli</strong> is the `leptoskit` and `lk` command: scaffold a project, run every platform, build, serve, generate routes and translations, manage code push, lint, format, and inspect toolchains.
</p>

<br>

<p align="center">
  <a href="#overview"><strong>Overview</strong></a> ·
  <a href="#how-it-fits"><strong>How it fits</strong></a> ·
  <a href="#use-it"><strong>Use it</strong></a> ·
  <a href="#learn-more"><strong>Learn more</strong></a> ·
  <a href="https://docs.rs/leptoskit_cli"><strong>Docs</strong></a> ·
  <a href="https://github.com/leptoskit/leptoskit"><strong>Repository</strong></a>
</p>

<br>

<!-- {=crateBadges|replace:"CRATE_NAME":"leptoskit_cli"} -->

<p align="center">
  <a href="https://crates.io/crates/leptoskit_cli"><img alt="crates.io" src="https://img.shields.io/crates/v/leptoskit_cli.svg"></a>
  <a href="https://docs.rs/leptoskit_cli"><img alt="docs.rs" src="https://docs.rs/leptoskit_cli/badge.svg"></a>
  <a href="https://github.com/leptoskit/leptoskit/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/leptoskit/leptoskit/actions/workflows/ci.yml/badge.svg"></a>
  <a href="https://github.com/leptoskit/leptoskit/blob/main/Cargo.toml"><img alt="MSRV" src="https://img.shields.io/badge/MSRV-1.95.0-blue.svg"></a>
  <a href="https://opensource.org/license/unlicense"><img alt="License: Unlicense" src="https://img.shields.io/badge/license-Unlicense-blue.svg"></a>
</p>

<!-- {/crateBadges} -->

<br>

## Overview

`lk` is a shorter alias for the same CLI — every command works identically as `lk new`, `lk dev`, `lk build`, and completions answer to the invoked name (`lk completions zsh > ~/.zfunc/_lk`).

The experimental [HarmonyOS target](../../docs/src/platforms/harmonyos.md) builds native ArkUI applications with `leptoskit native build harmonyos` (arm64) or `harmonyos-x86_64`. It requires DevEco's native SDK and Hvigor. Device signing and installation remain in DevEco Studio.

`test run` executes a prebuilt native test binary on the host, a selected iOS simulator, or an Android device/emulator. `test web` runs browser component tests through `wasm-bindgen-test`. Both retain output and JSON reports. See the [testing guide](https://leptoskit.dev/docs/guide/08-testing.html) for device startup, deadlines, artifacts, and current platform limits.

`lk new <dir>` writes a shared universal workspace (`--web-only`, `--db`, `--auth`, `--cloud`, `--minimal` tailor the scaffold):

<!-- {=workspaceLayout} -->

```text
my_app/
├── leptoskit.toml        # Platforms, routing, database, auth, RPC, MCP, and deployment
├── Cargo.toml            # One Cargo workspace and lockfile
├── src/main.rs           # Axum server binary (SSR, static files, RPC, auth, MCP)
├── web/index.html        # Web HTML shell template
├── my_app_app/           # Shared UI components, routes, and platform overrides
├── my_app_backend/       # Typed RPC handlers, database schemas, auth, MCP server
├── my_app_shared/        # Types and contracts shared between app and backend
├── ios/                  # UIKit host (App.swift, Info.plist, Cargo.toml)
├── android/              # Android host (Gradle, MainActivity.kt, Cargo.toml)
├── macos/                # AppKit host (App.swift, Info.plist, Cargo.toml)
├── windows/              # Win32 Rust runner
├── linux/                # GTK 4 Rust runner
├── tui/                  # Terminal Rust runner
└── .leptoskit/           # Generated host projects, build artifacts, and caches (gitignored)
```

<!-- {/workspaceLayout} -->

`generate app` shares the `new` scaffold. `generate plugin` writes an independent runtime plugin crate with an echo method and a behavior test. `native prepare` generates native host projects and Swift/Kotlin/Rust registrants from selected direct plugin dependencies; see the [runtime plugin inventory](../../docs/src/platforms/plugins.md).

Plugin runtime metadata may declare `apple-usage-descriptions = ["NSUserTrackingUsageDescription"]`. These are required key names, never generated consent text. iOS preparation and builds validate nonempty app-owned strings in `ios/Info.plist` before generating or compiling native code.

`android-dependencies = ["com.google.android.play:review:2.0.2"]` declares explicit Maven coordinates. Groups, artifacts, and numeric-leading versions accept only restricted ASCII identifiers and version punctuation; dynamic selectors, Gradle expressions, classifiers, and extensions are rejected. Selected dependencies are sorted and deduplicated in `.leptoskit/android/plugin-dependencies.txt`, which Android scaffolds read in their `dependencies` block.

`android-file-providers = [{ class = "…", authority-suffix = "…", paths = "…" }]` declares `FileProvider` subclasses a plugin ships. Preparation copies `android/res/xml/<paths>.xml` into `.leptoskit/android/res/xml` and inserts an unexported `<provider>` with `grantUriPermissions="true"` and authority `${applicationId}.<suffix>` into the generated manifest unless the app-owned manifest already declares that class.

## Web build pipeline

`lk build --platform web` compiles the full web pipeline — server binary, Wasm client, `wasm-bindgen` glue, optional `wasm-opt`, and content-hashed asset layout:

- **Cargo always runs.** Server first, then the Wasm client, sharing Cargo's incremental cache and lock.
- **In-process `wasm-bindgen`.** Glue generation runs as a library call keyed on the compiled Wasm's content hash, skipping redundant rebinds automatically.
- **Version check before binding.** `build` and `doctor` compare the project's locked `wasm-bindgen` version with the CLI's embedded version and report the exact `cargo update` command if they differ.
- **No optimizer in dev.** `wasm-opt` runs in release builds only (unless `bundle.wasm_opt = false`) as part of the cached bindgen phase.
- **Content-compared assets.** Static assets hash in parallel with `rayon` and copy only files whose content changed.

The client crate is detected automatically (the workspace member producing a `cdylib` target) or pinned via `build.client_package` in `leptoskit.toml`. `lk dev` binds `serve.address`, watches workspace sources and assets, and rebuilds once edits settle.

## How it fits

<!-- {=cliSummary} -->

The `leptoskit` (`lk`) command-line interface and library driving every workflow: project scaffolding (`lk new`), live development (`lk dev`), cross-platform builds (`lk
build`), file routing, database migrations, RPC codegen, app and developer MCP servers (`lk mcp`), offline-embedded agent skills (`lk skill`), code push, store publishing, LeptosKit Cloud (`lk cloud`), self-hosted `OpenTofu` + Kamal infrastructure (`lk infra`), and reproducible backend verification (`lk verify build`, `reproduce`, `record`, `check`).

<!-- {/cliSummary} -->

## Commands

<!-- {=cliCommandTable} -->

| Command                                       | What it does                                                                                                                                                                                                                                       |
| --------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `lk new <name>`                               | Scaffold a full-stack universal app (`--web-only`, `--db`, `--auth`, `--cloud`, `--extension`, `--frontends`)                                                                                                                                      |
| `lk dev`                                      | Run the development server, live-reload web client, local services, and native guest watcher                                                                                                                                                       |
| `lk build --platform <p>`                     | Compile for `web`, `ios`, `android`, `macos`, `windows`, `linux`, `tui`, `extension`, `quest`, `harmonyos`, `watchos`, or `wearos`                                                                                                                 |
| `lk doctor`                                   | Check required toolchains, SDKs, targets, and project configuration (`--all` for all local targets)                                                                                                                                                |
| `lk lint` / `lk format`                       | Enforce builder/accessibility/component rules and format Rust sources                                                                                                                                                                              |
| `lk routes` / `lk l10n`                       | Generate or check (`--check`) file-based routes and typed ARB translations                                                                                                                                                                         |
| `lk db ...`                                   | Check schemas, create/apply/rollback SQL migrations, open DB studio                                                                                                                                                                                |
| `lk rpc ...`                                  | Export RPC contract specs and generate TypeScript, Python, Dart, Go, Rust, OpenAPI, or CLI clients                                                                                                                                                 |
| `lk mcp ...`                                  | Run the CLI developer MCP server (`serve`/`http`) or manage your app's MCP server (`enable`, `spec`, `list`, `doctor`, `plugin`, `install`, `call`)                                                                                                |
| `lk skill [list\|show\|install]`              | Read or install the offline-embedded LeptosKit agent skill (all domains & references)                                                                                                                                                              |
| `lk device ...`                               | Control any app on simulators, emulators, phones, desktops, and websites: read the screen, tap, type, scroll, take screenshots                                                                                                                     |
| `lk debug ...` / `lk test`                    | Run component/device tests, inspect live DevTools, or replay `.lktrace` crashes                                                                                                                                                                    |
| `lk codepush ...`                             | Keygen, bundle, Ed25519-sign, independently approve (`approve`/`attach`), roll out, prune, and publish native Wasm updates (`--cloud` or S3/CDN)                                                                                                   |
| `lk updater ...`                              | One-step desktop auto-updater setup (`init`), Ed25519 keygen/release/publish (free LeptosKit Cloud GitHub Releases forwarding with `--from-github`/`--github-release`, or Cloud/self-hosted storage), rollouts, and cleanup                        |
| `lk publish ...`                              | Build, sign, and upload to App Store Connect, Google Play, Meta Horizon, Solana dApp Store, and browser extension stores                                                                                                                           |
| `lk cloud ...` / `lk infra ...` / `lk deploy` | Deploy to managed LeptosKit Cloud (verifiable via `[cloud.verify]`) or self-host on your own VMs with OpenTofu + Kamal                                                                                                                             |
| `lk verify ...`                               | Initialize `[verify]`, build/reproduce hermetic backend/website/Wasm guest bundles (`build`, `reproduce`, `guest-build`), audit source safety (`audit`), compute a 0–100 Trust Score (`score`), and verify live deployments (`live`, `deployment`) |

<!-- {/cliCommandTable} -->

For AI coding agents without a pre-installed skill, run `lk skill list` or `lk skill show <topic>` (or `lk skill` for the full offline reference) and `lk mcp serve` for live DevTools, reactive graph inspection, offline trace replay, device control, and cloud deploys.

## Learn more

- [Crate documentation](https://docs.rs/leptoskit_cli)
- [leptoskit documentation](https://leptoskit.dev/docs/)
- [Repository](https://github.com/leptoskit/leptoskit)
- [Creating a project](https://leptoskit.dev/docs/guide/02-creating.html)
- [Building](https://leptoskit.dev/docs/guide/04-building.html)

# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.4.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.4.0) (2026-12-02)

### Features

#### `Store::schema_fingerprint()` and generation integrity

_Owner:_ Ifiok Jr. · _Introduced in:_ [19fc493](https://github.com/leptoskit/leptoskit/commit/19fc493af2a2b28674f7c64e676c96f7080601fe) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`leptoskit_deploy_console::control::Store` now exposes `Store::schema_fingerprint()`: a pure, non-I/O digest of the management migrations this build applies (version and SQL, length-framed), computed from the migration list itself so there is no second list to keep in step. Anyone holding a published state contract can now refuse schema drift _before_ `Store::open` runs — `Store::open` still verifies the journal and auto-applies new migrations, so before this API a caller had no way to detect a new migration ahead of the open that would apply it.

The public demo runtime (an unreleased example) uses it for exactly that: its generation fingerprint now covers the deploy console's migrations alongside the analytics migrations and the linked SQLite schema, a published marker's seed count is treated as a historical receipt rather than a live invariant, corrupt markers fail closed instead of triggering a rebuild, retention keeps recent published generations across formats as rollback state, and publication is preceded by an explicit fsync barrier over the databases, their WALs, and the directory entries up to the volume root.

#### Host the deployment service without `lk`'s library

_Owner:_ Ifiok Jr. · _Introduced in:_ [69fa363](https://github.com/leptoskit/leptoskit/commit/69fa3630f7e712bf92d0bfb4dbbe876ed087a80a)

`leptoskit_deploy_console` has a new `host` feature with what `lk console serve` uses to host the service: `host::CommandRunner`, the worker that carries out each operation by running `lk` in the repository, plus `host::data_directory`, `host::directory_lock` and `host::open_service`. An app that embeds the service, and the admin's own binary, no longer need `leptoskit_cli` as a library to run the same worker:

```toml
leptoskit_deploy_console = { version = "0.4", features = ["host"] }
```

`leptoskit_cli::console::CommandRunner` still re-exports it. The `leptoskit_cli::console::runner` module is gone; use the re-export or the new path.

### Fixes

- **Start a fresh demo generation for the updated schema.** The demo now starts in `gen/<day>.f4` with the linked Cloud invitation and metering tables. A same-day format-3 generation keeps its original marker and databases for rollback. The format-4 demo starts with fresh visitor state. _Owner:_ Ifiok Jr. · _Introduced in:_ [d642408](https://github.com/leptoskit/leptoskit/commit/d6424088b00701637a131e5f0312683a60d3ed47)
- **Gate Unix-only host imports for Windows builds.** Mark `anyhow::ensure` and the Unix-only `directory_lock` test import in `leptoskit_deploy_console::host` with `#[cfg(unix)]` so Windows builds and Clippy runs compile without unused-import warnings. _Owner:_ Ifiok Jr. · _Introduced in:_ [72240a0](https://github.com/leptoskit/leptoskit/commit/72240a01a2c204eca1e4da4d38270f7299afdc4c)

## [0.3.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.3.0) (2026-11-06)

### Breaking changes

#### leptoskit_deploy_console: self-hosted deployments

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #513](https://github.com/leptoskit/leptoskit/pull/513)

`leptoskit_deploy_console` is the optional service behind `lk console`: one process that hosts the deployment dashboard, a durable operation queue, a scoped API for agents, and analytics history, backed by SQLite.

Run `lk console serve` on a trusted worker with Docker, OpenTofu, Kamal 2, Git, and SSH, then `lk console connect` from the app's checkout, and `lk infra plan`, `lk infra apply`, and `lk deploy` run through it. It reuses the CLI's OpenTofu and release engine, binds each apply to a reviewed plan, and keeps interrupted operations for explicit reconciliation. The `server` feature enables the service; the dashboard is a leptoskit component tree rendered on the server. It serves one owner's repositories and is not a multi-tenant executor.

### Fixes

- **Correct README claims about generated renderers, accessibility, runtime plugin registration, password screens, RPC macros, and interpreter updates.** Share crate summaries with Rust documentation and derive MSRV badges from Cargo through MDT templates, with a documentation drift check. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #515](https://github.com/leptoskit/leptoskit/pull/515)

# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.5.3](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.3) (2026-12-27)

### Changed

- **No package-specific changes were recorded; `leptoskit_rpc_codegen` was updated to 0.5.3 as part of group `release`.**

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-26)

### Features

- **Generate an app CLI from shared RPC operations.** Generate grouped commands with offline schemas, examples, completion scripts and a `SKILL.md` file. Both app commands and flat RPC clients accept plain strings, typed JSON files or stdin, machine-readable results and mutation idempotency keys. Existing generated manifests need `clap_complete = "4"` when regenerating. _Owner:_ Ifiok Jr. · _Introduced in:_ [52c8dfc](https://github.com/leptoskit/leptoskit/commit/52c8dfc02151274af1d811708b3517d90b9210c6)
- **Sign in to app CLIs with a device code or scoped token.** Generated CLIs can register a public device client, request additional scopes, keep separate sign-ins per profile and use an app-specific token for automation. App servers can opt into scoped personal access tokens on HTTP RPC routes with `leptoskit_mcp::pat::authorize_rpc`. _Owner:_ Ifiok Jr. · _Introduced in:_ [49594f8](https://github.com/leptoskit/leptoskit/commit/49594f8662d2196beda5f3e8184918a36244c93f)
- **Inspect command trees offline.** Run `lk snapshot` or append `--snapshot` to a command to get its options and subcommands as MonoChange JSON. Generated RPC CLIs support the same discovery commands without signing in or contacting a server. If you keep an existing generated CLI manifest, add `monochange_snapshot = "0.1.4"` to its dependencies when regenerating. _Owner:_ Ifiok Jr. · _Introduced in:_ [b239cd7](https://github.com/leptoskit/leptoskit/commit/b239cd76220ddfb37a4a99dd906617f8b942f44d)

#### Check and download signed app CLI releases

_Owner:_ Ifiok Jr. · _Introduced in:_ [58613e4](https://github.com/leptoskit/leptoskit/commit/58613e40b3d8c1bca63c081042574e5fb5a2e87d)

Pin `[cli.publish].public_key` to give the generated CLI an `update --check` command. Use `update --download PATH` to save a verified newer archive for the current platform without installing or running it. Cloud builds use the embedded origin by default. Other hosts can supply `--manifest-url`.

For every provider, `lk cli publish` now stops before building if the signing key differs from the pinned public key. Dry runs still use a temporary key.

- **Review app commands in a signed-in browser.** Shared queries and ordinary writes keep working for the app's own authenticated sessions. Delegated calls still require the declared scopes. Set `cli = true` on a confirmed write and enable `Server::cli_approvals()` to let the grant owner review its exact arguments in a browser. Each approval expires after five minutes and works once. _Owner:_ Ifiok Jr. · _Introduced in:_ [8d3250c](https://github.com/leptoskit/leptoskit/commit/8d3250c0f717907b0a725375af7a19a3b463e43c)

#### Resume a write after browser approval

_Owner:_ Ifiok Jr. · _Introduced in:_ [8d3250c](https://github.com/leptoskit/leptoskit/commit/8d3250c0f717907b0a725375af7a19a3b463e43c)

Generated commands for writes with `cli = true` and `confirm` now show a review link and exit with code 7. After the account owner approves, repeat the same command with `--approval <ID>`. Scripts can read the review URL, ID and lifetime from the `--json` error.

Wire-enabled CLIs now use the published `leptoskit_wire` 0.5 series. Confirmed writes always use JSON.

If a transport setting is invalid, the CLI names the environment variable without printing its value.

- **Share scoped RPC operations with app commands and MCP.** Use `#[api(agent, scope = "notes:read", group = "notes", verb = "list")]` to publish a command description and an MCP tool from one Rust operation. `ApiSpec::app_cli_operations()` selects explicit commands and rejects ambiguous or unsafe exports. Delegated calls require verified scopes on the server. Writes with confirmation default to MCP only. _Owner:_ Ifiok Jr. · _Introduced in:_ [da6ad95](https://github.com/leptoskit/leptoskit/commit/da6ad95eb1a35f623e9f5ca9a0dc9db33752b72d) · _Last updated in:_ [8d3250c](https://github.com/leptoskit/leptoskit/commit/8d3250c0f717907b0a725375af7a19a3b463e43c)

### Fixes

#### Build and ship an app command-line client

_Owner:_ Ifiok Jr. · _Introduced in:_ [0d66ae8](https://github.com/leptoskit/leptoskit/commit/0d66ae804386c1cfccca9a5dd8cde3cd73a596a7)

Use `lk cli enable`, `generate`, and `publish` to turn scoped, annotated RPCs into grouped commands with login and offline discovery. Use `[cli].operations` to narrow the selection. The optional native release workflow uses `lk cli spec` to share only the selected operations and schemas across Linux, macOS and Windows builds.

Publish checksummed archives and a signed manifest locally, to S3 or to GitHub Releases. The CLI keeps the signing seed out of the environment of build tools, plugins, the server and upload commands.

- **Keep a generated CLI signed in on live connections.** Unscoped watches and channel joins can use a saved device sign-in for the selected server. Automation tokens stay limited to scoped commands, and unscoped HTTP requests remain anonymous. _Owner:_ Ifiok Jr. · _Introduced in:_ [26d31f2](https://github.com/leptoskit/leptoskit/commit/26d31f2fc0897a26689ff9f0afb379bb1748676c)

## [0.5.1](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.1) (2026-12-14)

### Changed

- **No package-specific changes were recorded; `leptoskit_rpc_codegen` was updated to 0.5.1 as part of group `release`.**

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-12)

### Features

#### Add multi-transport CLI support and register leptoskit_wire

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1405](https://github.com/leptoskit/leptoskit/pull/1405)

- Registered `leptoskit_wire` in `monochange.toml` (lockstep crates.io release group, package declaration, `#![no_std]` Wasm CI matrix, and benchmark lockfile refreshes) and `setup/scripts/clippy.sh`.
- Added `--transport <json|wire|wire+raw|wire+lz4|wire+deflate>` (plus `<PKG>_TRANSPORT` / `LEPTOSKIT_RPC_TRANSPORT` env fallback and the missing `leptoskit_wire` dependency in `Cargo.toml`) to generated `--target cli` crates when binary wire is enabled.
- Added repeatable/comma-delimited `--transport` (e.g. `--transport json,wire`) and `--default-transport` flags to `leptoskit rpc generate`.
- Upgraded `leptoskit_rpc` HTTP `Accept` negotiation to honor RFC 9110 `q=` quality weights and `q=0` exclusions across comma-separated multi-transport headers.

- **Add zero-dependency LKW v1 binary columnar wire codecs (`wire.{ts,py,go,dart}` and `leptoskit_wire` for Rust) to generated RPC SDKs across TypeScript, Python (sync `Client` and `AsyncClient`), Go, Dart, and Rust when `[rpc].transports` includes `"wire"`, honoring `[rpc].default_transport` in generated clients and injecting `LEPTOSKIT_RPC_DEFAULT_TRANSPORT` into CLI builds (`leptoskit dev` / `leptoskit build`).** Also allow wire-isomorphic `Newtype(Tuple) <-> Tuple` and `Newtype(Struct) <-> Struct` enum variant deserialization in `leptoskit_wire` so JSON-Schema-generated Rust SDK enums interoperate seamlessly with native Rust tuple/struct variants. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1396](https://github.com/leptoskit/leptoskit/pull/1396)

## [0.4.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.4.0) (2026-12-02)

### Features

- **Configured RPC endpoints now work for clients alongside the server configuration.** The clients previously called the compile-time defaults: the app's own client posted every call to `/rpc/<op>`, the browser's server-sent events fallback opened `/live/events` and posted frames to `/live/frames`, and the exported spec described every operation at `/rpc/<op>` however the app was configured. The spec export now carries both mounts (`rpc_path` and `live_path`, spec version 4), composes every rpc operation's route from the configured prefix — a service's spec under the service's own prefix — and the foreign and generated SDK clients call those routes and open that socket, so `leptoskit rpc generate` output follows the configuration. The app's own client follows it too: `leptoskit dev` and `leptoskit build` compile the browser and native clients with `LEPTOSKIT_RPC_PATH` and `LEPTOSKIT_RPC_LIVE_PATH` from `leptoskit.toml`, and `ClientConfig::rpc_path`/`live_path` name the mounts by hand for builds that don't go through the CLI. A service's operations keep the default mounts under the service's prefix: `[rpc].path` moves the app's own. Defaults are unchanged (`/rpc`, `/live`, legacy `/api`), as are scope lookup, auth headers, service credentials, and service origin isolation. _Owner:_ Ifiok Jr. · _Introduced in:_ [8bd1891](https://github.com/leptoskit/leptoskit/commit/8bd1891b8d987c9abe19128343e7107d706ecd88) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### Let an operation refuse with a code and a wait

_Owner:_ Ifiok Jr. · _Introduced in:_ [bd68e95](https://github.com/leptoskit/leptoskit/commit/bd68e9525308319c899d7e4125b570cf2b0d905f) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

A query, mutation, or stream can now say why it refused, in a form a screen can match on without comparing sentences. `rpc::Error::rate_limited(wait)` answers `429` with a `Retry-After` header, and `rpc::Error::refused("notes_full", "Your notebook is full")` answers `409` with a code the app chose. Build `rpc::Error::Refused { code, message, status }` for another status.

The caller gets the new `FnError::Refused { status, code, message, retry_after }`, with `FnError::code()` and `FnError::retry_after()` as shortcuts. It arrives the same way over a plain call, the live socket, and a stream, on every platform. A refusal is never retried.

The generated Rust, TypeScript, Dart, Go, and Python clients read it too: each gains a `refused` kind with the code and the wait, and each `LiveError` carries them over the live connection.

Things to know when upgrading:

- `leptoskit_rpc::Error` and `FnError` each gained variants, and `leptoskit_rpc::live::WireError` gained the optional fields `code` and `retry_after`. Code that matches on them without a wildcard arm, or builds a `WireError` by hand, needs updating.
- The generated Rust client's `Error` gained a `Refused` variant, and its `LiveError` two fields.
- A client built or generated before this release reads a refusal as an `other` error whose text is the raw `Refused|{…}` body. Release clients before the server starts refusing this way.

#### Preserve null, empty collections and omitted arguments in generated SDK requests.

_Owner:_ Ifiok Jr. · _Introduced in:_ [51224bf](https://github.com/leptoskit/leptoskit/commit/51224bf974470ffc7ad6154c57e515f4f83556d3) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

Query and form encoders now match the server's serde_qs 1.1 protocol: explicit null is a bare key and an empty collection is `key=`. JSON and live encoders keep explicit null, and required nullable arguments in Go and Rust keep their keys. Python optional arguments use the exported `UNSET` for omission and `None` for explicit null. Generated Rust and CLI packages need `serde_qs` 1.1.3; update an existing package's manifest when regenerating its code.

Clients, OpenAPI, AsyncAPI and compatibility checks now follow each argument's `required` flag rather than inferring it from nullability. Specs from `#[api]` functions mark `Option` arguments optional, because the server reads a missing key as `None`. The spec format is now version 4; older specs still load, and their nullable arguments stay optional. A spec written by this version needs an equally new CLI to generate clients.

In regenerated Dart clients, `Option` arguments become optional `Presence<T?>` parameters instead of required `T?` ones. Omit them, or pass `Presence.present(value)`.

Strict diagnostics report a Go or Rust optional nullable argument only when its schema declares a default, and no longer report a Dart query/form limitation that the encoder now handles. Mandatory SDK acceptance decodes generated HTTP requests with the server codec.

### Fixes

- **Record server argument defaults in exported schemas without executing their default functions.** Strict Go, Rust and CLI generation now reports nullable arguments whose omission invokes a server default but whose explicit null cannot be represented by the generated client. Ordinary optional arguments remain accepted. Strict generation also rejects query/form parameters containing free-form JSON, whose empty arrays and objects cannot round-trip through that codec. Use JSON input encoding for those endpoints. Typed lists and maps remain supported. _Owner:_ Ifiok Jr. · _Introduced in:_ [0857012](https://github.com/leptoskit/leptoskit/commit/0857012d89f7a81925de440a09af034c95a2a4c1) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

## [0.3.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.3.0) (2026-11-06)

### Breaking changes

#### leptoskit_rpc_codegen: the RPC specification and clients

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #429](https://github.com/leptoskit/leptoskit/pull/429)

`leptoskit_rpc_codegen` holds the RPC specification behind leptoskit server functions and generates typed clients from it for TypeScript, Python, Go, Rust, Dart, and the command line.

The server writes the specification; the CLI reads it back and generates clients that speak the RPC's own protocol, plus an OpenAPI 3.1 document. The generators sit behind a default feature, so the server binary can depend on the types alone.

### Fixes

- **Correct README claims about generated renderers, accessibility, runtime plugin registration, password screens, RPC macros, and interpreter updates.** Share crate summaries with Rust documentation and derive MSRV badges from Cargo through MDT templates, with a documentation drift check. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #515](https://github.com/leptoskit/leptoskit/pull/515)

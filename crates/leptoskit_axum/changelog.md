# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.6.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.6.0) (2027-01-02)

### Features

#### Tell browsers a file changed by its contents

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1927](https://github.com/leptoskit/leptoskit/pull/1927)

`static_files` and `dev_router` used a file's date to tell a browser that its copy was still good. After a rollback, or a deployment of an earlier build, the files are older, so a browser that had the newer ones was told to keep them, and ran a script that didn't match the server.

Every file now has an `ETag` made from its contents and those of its `.br` and `.gz` copies. An unchanged file still answers `304`, and a changed one is always sent, also to a browser that only knows a date from an earlier version. `Last-Modified` is no longer sent. A file is read when it is first asked for, and again only once it changes. A request that resumes a download with `If-Range` gets the whole file, so it can't join parts of two builds.

`leptoskit_codepush::hash_reader` hashes a file without holding it in memory.

#### Default Axum compression, smart static caching, and web SSR

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1898](https://github.com/leptoskit/leptoskit/pull/1898)

Turns on dynamic Brotli/Gzip compression and tuned HTTP/2 windows by default for Axum servers, upgrades static and SPA caching, shrinks SSR HTML/CSS/hydration payloads, adds LIS keyed DOM reconciliation, and re-exports `leptoskit::wire`:

- **`leptoskit_axum`**: Auto-mounts `compression_layer()` in `serve_listener_with` (skipping `1xx`/`204`/`304`, `Content-Digest`, and already-compressed responses), configures 2 MiB stream / 4 MiB connection / 64 KiB frame HTTP/2 windows, adds `is_content_hashed_asset` + `StaticCacheControl` (`immutable` for hashed assets, `must-revalidate` for unhashed assets), and upgrades `SpaFallback` to async cached `index.html` + `.br`/`.gz` serving with weak `ETag`, `304`, and `HEAD` body suppression.
- **`leptoskit_web`**: Embeds non-string JSON hydration payloads directly without double-encoding/`\"` escaping (with backward-compatible zero-dependency parsing in `dom.rs`), omits duplicate inline Tailwind CSS on SSR when `static_tailwind` is enabled, deduplicates multi-native stylesheets, trims CSS `f32` precision noise to 4 decimal places, caches release `theme_head` reads via `OnceLock`, uses `O(N log N)` LIS keyed list reconciliation, and batches overlay layout reads/writes with rAF-throttled scroll teardown.
- **`leptoskit` and `leptoskit_cli`**: Re-exports `leptoskit_wire` as `leptoskit::wire` (`wire` and `rpc` features), routes `leptoskit serve` proxies through `leptoskit_axum::serve_listener`, and applies `CARGO_PROFILE_RELEASE_PANIC=abort` and `CARGO_PROFILE_RELEASE_STRIP=symbols` (preserving build-override strip safety) on default release Wasm builds.

#### HTTP compression and cacheable GET queries

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1881](https://github.com/leptoskit/leptoskit/pull/1881)

Low-bandwidth HTTP responses are now compressed and conditionally cached by default across server, browser, and native clients:

- **`leptoskit_axum`**: Added `compression_layer()` and `compression_layer_with(CompressionOptions)` (Brotli quality 4 and Gzip with `Vary: accept-encoding`), wired into `dev_router()`. Automatically skips already-encoded precompressed assets, small payloads below 256 bytes, `text/event-stream`, `application/grpc`, `application/vnd.leptoskit.wire.v1`, and already-compressed media (`image/*` except `image/svg+xml`, `audio/*`, `video/*`, `font/woff*`, archives).
- **`leptoskit_plugin_http`**: Native HTTP requests now advertise `Accept-Encoding: br, gzip` when the caller omits it and stream-decompress `br`, `gzip`, and `deflate` responses incrementally within `max_body_bytes` (plus a compressed wire-byte cap) to reject zip bombs mid-stream with `Error::TooLarge` and truncated streams with `Error::Transport`.
- **`leptoskit_rpc`**: Read-only `#[rpc::query]` routes now accept `GET` (`?input=<json>` or `?w=<base64url-lkw>`), emit weak content-derived `ETag`s with `Cache-Control: private, no-cache` and `Vary: accept, authorization, cookie`, and return `304 Not Modified` on `If-None-Match` hits while keeping mutations and actions `POST`-only. Remote RPC clients issue conditional `GET` requests backed by a bounded per-client `ETag` cache (invalidated on `reauthenticate()`), falling back transparently to `POST` on oversized URLs or `405` from older servers.

#### Add Trust Score (`lk verify score`), endpoints, and MCP tool

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1873](https://github.com/leptoskit/leptoskit/pull/1873)

Added a deterministic, fail-closed, anti-gaming 100-point Trust Score (`TrustScoreMachine` and `TrustScoreReport`) across four pillars (Codebase Auditability & Honesty, Verifiable Routes/Contracts/Hardening, Reproducible Supply Chain & Transparency, and Deployment & Runtime Attestation) with major boosts for verifiable routes and `LeptosKit` Cloud `[cloud.verify]` deployments:

- `leptoskit_codepush::verify::trust_score`: `wasm32`-compatible `TrustScoreMachine`, 100-point rubric, anti-gaming penalties/caps (`capability_mismatch`, `response_cloaking`, live verification failure, inflated remote `trust-score.json`), and prioritized `UpgradeRecommendation` steps.
- `leptoskit_axum::verification`: `VerificationAssets::with_trust_score` / `.with_trust_score_file` serving `/.well-known/leptoskit/trust-score.json` tagged `self_reported`.
- `leptoskit_cloud::server::verify`: `CloudWitnessService::set_origin_trust_score` and edge-owned `/.well-known/leptoskit/trust-score.json` tagged `platform_witnessed`.
- `leptoskit_cli`: `lk verify score [PATH]` (offline + live `--origin`, `--cloud-witness-key`, `--write-artifact`, `--min-score`, `--json`) and `verify_trust_score` in `lk mcp`.

#### Verify a live site with `lk verify live`

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1795](https://github.com/leptoskit/leptoskit/pull/1795)

Add end-to-end live web verification, Subresource Integrity (SRI), strict CSP, well-known verification routes, and RFC 9421 / RFC 9530 signed HTTP receipts:

- `leptoskit_codepush::verify::receipts`: `wasm32`-compatible RFC 9530 `Content-Digest` and RFC 9421 Ed25519 HTTP Message Signatures with request-nonce binding and the explicit fail-closed `ReceiptMachine` state machine.
- `leptoskit_web`: Subresource Integrity (`integrity="sha384-..."`, `crossorigin="anonymous"`, and SRI-checked Wasm `fetch`) on `ShellOptions`, plus the deterministic strict `ContentSecurityPolicy` builder.
- `leptoskit_axum`: `verification_router` serving `/.well-known/leptoskit/*`, `strict_csp_from_capabilities` / `strict_csp_layer`, and `signed_receipts_middleware` (`ReceiptSigner`).
- `leptoskit_cli`: `lk verify live <origin>` verifying signed policies, Merkle transparency proofs, live served frontend asset hashes, HTML CSP/SRI posture, capability manifests, and signed HTTP receipts.

### Fixes

#### Crash reports name the functions of a release build

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1961](https://github.com/leptoskit/leptoskit/pull/1961)

A release web build has no function names in it, so a crash report from a browser said `wasm-function[812]`. With this setting, the build writes the names to `dist/function-names`:

```toml
[bundle]
function_names = true
```

Your server sends the file to the analytics service when it starts, with `analytics.send_function_names(&site_root)`. Crash reports then name the functions, and a crash in one function is one issue in every version.

Browsers can't download the names: `leptoskit_axum::static_files` refuses the file. The client grows by about 30 bytes, which say which build it is.

#### A panic no longer stops a job worker or a connection

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1933](https://github.com/leptoskit/leptoskit/pull/1933)

A background job that panicked ended the worker that ran it, for good. With the default four workers, four such jobs stopped all background work until the server restarted, and the jobs themselves said "running" forever. Now a job that panics fails like any other: it is retried, runs its `on_failure` when it gives up, and its worker takes the next job. A panic in an `on_failure` no longer stops a worker either, and is tried again.

A route that panicked closed the connection without an answer, which a proxy turned into a 502. `serve`, `serve_router`, `serve_listener`, and the variants that take a `GracefulShutdown` now answer `500 Internal Server Error`, and the connection stays open. Performance monitoring counts it as an error.

A panic's message can quote the data being handled, so neither the job's error nor the response repeats it. It is in the server's log, as before.

- **Speed up verification auditing, crypto, and live checks.** Fuses parallel directory walking with per-file auditing in `leptoskit_lint`, adds an ASCII SIMD pre-filter with localized escape decoding, and introduces a zero-allocation Rust lexical `unsafe` counter that skips full `syn` parsing on `unsafe`-only files with automatic fallback. Eliminates intermediate heap allocations across `leptoskit_codepush` Merkle proof verification, manifest digesting, and HTTP receipts, uses zero-copy `HeaderValue` transfer in `leptoskit_axum` and zero-allocation `HashMap` origin lookups in `leptoskit_cloud`, collapses `lk verify live` into two network RTTs, and overlaps local workspace auditing with remote live probes in `lk verify score`. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1893](https://github.com/leptoskit/leptoskit/pull/1893)
- **Speed up full-stack verification and auditing.** `MerkleLog` now maintains an aligned power-of-two subtree cache so root hashes, inclusion proofs, and consistency proofs run in O(log N) time with wire-identical serialization. `leptoskit_lint::audit_project` and `audit_project_with_signals` parallelize Rust file scanning with Rayon, combine anti-obfuscation and `unsafe` walks, and use a sound pre-filter with single-pass Trust Score signal collection. `leptoskit_axum` and `leptoskit_cloud` serve verification endpoints as pre-serialized zero-copy `Bytes`, and `lk verify live`, `lk verify score`, and bundle hashing parallelize independent HTTP fetches and SHA-256/SHA-384 hashing. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1885](https://github.com/leptoskit/leptoskit/pull/1885)
- **Add fast PR performance benchmarks and regression reports.** Add deterministic `verify_bench` (`leptoskit_axum`) and `reactive_query_bench` (`leptoskit_query`) benchmark runners to lock in verification audit/crypto/receipt latency, reactive graph speed, and wire/cache byte budgets on every pull request. Optimize `.github/workflows/performance.yml` with zero-checkout PR classification, shallow base worktrees, shared single-compile Cargo target directories, `main` cache warming, and two-phase progressive sticky PR reporting that surfaces advisory performance and bandwidth regressions unmistakably while preserving mergeability. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1899](https://github.com/leptoskit/leptoskit/pull/1899)

#### Close connections that never ask for anything

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1792](https://github.com/leptoskit/leptoskit/pull/1792)

A LeptosKit server now closes a connection that hasn't sent the headers of its first request within 30 seconds. The limit only worked for a request that had begun over HTTP/1. A client that connected and sent nothing, or that opened an HTTP/2 connection and never made a request, stayed connected for as long as it liked, and each one kept a socket and a file descriptor of the server. Such an HTTP/2 connection could also keep a server without a grace period from ever stopping.

Slow answers, uploads, WebSockets, and event streams aren't cut off, and an HTTP/2 connection can still be idle after its first request.

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-27)

### Changed

- **No package-specific changes were recorded; `leptoskit_axum` was updated to 0.5.2 as part of group `release`.**

## [0.5.1](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.1) (2026-12-14)

### Changed

- **No package-specific changes were recorded; `leptoskit_axum` was updated to 0.5.1 as part of group `release`.**

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-12)

### Features

#### Drop external Leptos stack in favor of owned runtime

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1220](https://github.com/leptoskit/leptoskit/pull/1220)

Completes the migration of the entire `leptoskit` workspace, CLI templates, examples, and docs off the external upstream Leptos stack (`leptos`, `leptos_axum`, `leptos_meta`, `leptos_router`, `tachys`, `reactive_graph`, `reactive_stores`, `hydration_context`, `any_spawner`, `typed-builder`, `server_fn`):

- **Owned Web & Reactive Core (`leptoskit_web`, `leptoskit_reactive`, `leptoskit`):** Removes the `leptos` feature and `leptos`/`leptos_axum`/`leptos_meta`/`leptos_router` re-exports from `leptoskit`, wiring `web`, `csr`, `hydrate`, `islands`, `ssr`, and `server` directly to `leptoskit_web` and `leptoskit_axum`. Removes the legacy `leptos-bridge` compatibility layer from `leptoskit_reactive` and moves web rendering out of `leptoskit_native` into `leptoskit_web`.
- **Owned Server Functions & Data (`leptoskit_rpc`, `leptoskit_rpc_macros`, `leptoskit_query`, `leptoskit_router`, `leptoskit_auth`, `leptoskit_idp`):** Provides owned `#[server]`, `ServerFn`, `ServerFnError`, HTTP codecs, `ArcAsyncDerived`, `Action`, and `SuspenseContext` with zero dependency on external `leptos` or `any_spawner`.
- **Owned HTML Tooling & UI (`leptoskit_docs`, `leptoskit_db`, `leptoskit_admin*`, `leptoskit_deploy_console`, `leptoskit_cli`):** Ports the docs generator, database studio, admin console, deploy console, project scaffolds (`leptoskit new` / `generate auth`), examples, and benchmarks onto `leptoskit_web` and `leptoskit_reactive`.

### Fixes

#### Port reactive runtime and wire causal observability

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1173](https://github.com/leptoskit/leptoskit/pull/1173)

Core UI, routing, hooks, plugin, and app crates now run on `leptoskit_reactive` instead of `reactive_graph`, `reactive_stores`, and `any_spawner`, removing `wasm-bindgen` imports completely from native Wasm guests (verified on `hooks_guest_probe`, `agent_ui_guest_probe`, `soundboard_example`, and `leptoskit` with `guest,devtools`).

Causal reactive graph snapshots and zero-PII flight-recorder breadcrumbs are now wired end to end:

- `leptoskit_log` panic reports include recent reactive flight-recorder breadcrumbs with exact `file:line:col` call sites and zero signal values.
- `leptoskit_apm` snapshots carry zero-PII `ReactiveEvidence` breadcrumbs.
- `leptoskit_devtools_protocol`, `leptoskit_plugin_devtools`, and `leptoskit_devtools` expose live reactive graph nodes, edges, causal execution triggers, dependency cycles, disposal records, use-after-dispose violations, and flight-recorder trails.
- `leptoskit mcp` adds `inspect_reactive_graph`, `why_rendered`, and `flight_recorder` tools and surfaces reactive cycles and use-after-dispose faults in `runtime_errors`.
- `leptoskit_reactive` adds `ArcField<T>`, `From<T>` / `From<&str>` conversions on `Signal<T>`, callable write syntax on `WriteSignal` / `ArcWriteSignal`, and a transitional `leptos-bridge` feature (enabled only for web/query builds, never for native guests).

## [0.4.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.4.0) (2026-12-02)

### Fixes

#### Smaller web Wasm, lazy listeners & precompressed serving

_Owner:_ Ifiok Jr. · _Introduced in:_ [4001dbb](https://github.com/leptoskit/leptoskit/commit/4001dbb8ed91ecbdcb3caffdc86690b17607ba9c) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

- Remove `sha2` from `leptoskit_native`'s `web` feature in favor of a deterministic 64-bit `ScopeHasher`, emit non-default base CSS style deltas directly with `styles::delta_for`, fuse tree pre-scans into one `scan_tree` pass, attach DOM event listeners lazily via `Either` only when handled, and make `NodePath` zero-sized without `devtools`.
- Inject `<link rel="modulepreload">` and `<link rel="preload" as="fetch" type="application/wasm" crossorigin>` hints into built `index.html` files and enable `--strip-producers --low-memory-unused` in `leptoskit_cli`'s `wasm-opt` pipeline.
- Negotiate precompressed `.br`/`.gz` `index.html` in `leptoskit_axum`'s `SpaFallback` and serve precompressed static site/docs assets with `Vary: accept-encoding` in `leptoskit_app`.

## [0.3.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.3.0) (2026-11-06)

### Breaking changes

#### leptoskit_axum: the server toolkit

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #429](https://github.com/leptoskit/leptoskit/pull/429)

`leptoskit_axum` is the Axum server toolkit every leptoskit deployment shares: static files with precompressed copies and an `index.html` fallback, `/healthz` and `/readyz` probes with graceful shutdown, code push routes, and the association files that let the native apps use the site's passkeys and sign-in links.

Apps reach it as `leptoskit::server` through the `server` feature, and mount it beside `leptos_axum`; the `analytics` feature adds request measurements. It re-exports `axum`, `tokio`, `tower`, and `tower_http`, so a deployment depends on one crate, and it stays leptos-free so the toolkit composes with any router.

### Fixes

- **Correct README claims about generated renderers, accessibility, runtime plugin registration, password screens, RPC macros, and interpreter updates.** Share crate summaries with Rust documentation and derive MSRV badges from Cargo through MDT templates, with a documentation drift check. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #515](https://github.com/leptoskit/leptoskit/pull/515)

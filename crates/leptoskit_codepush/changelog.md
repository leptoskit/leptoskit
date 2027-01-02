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

#### CodePush caching and Cloud bandwidth and scrape perf

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1902](https://github.com/leptoskit/leptoskit/pull/1902)

Cuts bandwidth, round-trips, redundant I/O, and database query fan-out across CodePush update delivery and LeptosKit Cloud control plane, console, runtime, and worker components:

- **`leptoskit_codepush`**: Switches `index.json` to compact JSON with strong SHA-256 `ETag` / `If-None-Match` `304 Not Modified` responses, precompressed `.br`/`.gz` serving, and isolated metadata-poll vs binary-download concurrency limits; adds conditional `304` polling, persistent `ureq::Agent` reuse, bounded gzip decoding, `(len, mtime)` verified-bundle poll caching, and single-pass verification on clients; advertises `delta_bases` to skip wasted 404 delta probes, caches `ReleaseStore` metadata in memory, and uses `Bucket::head` for publish deduplication.
- **`leptoskit_cloud` and `leptoskit_cloud_app`**: Mounts `leptoskit_axum::compression_layer()` on the control-plane and console SSR routers, enables `reqwest` Brotli/Gzip decompression, gzip-compresses S3 log chunks with backward-compatible magic-byte decoding and 16-way concurrent S3 `PUT`/`GET`/`DELETE`, replaces N+1 queries across operator/token/billing/cluster endpoints with batched `in_list` lookups and aggregate/projected archive totals, and adds `ETag`/`304`/`Cache-Control` caching to `/.well-known/leptoskit-cloud` and OCI manifest responses.
- **`leptoskit_cloud_runtime` and `leptoskit_cloud_worker`**: Adds tick-scoped singleflight Prometheus and kubelet scrape caching so cluster-wide metrics are fetched and parsed once per tick instead of once per environment, parallelizes K8s `observe_inner` `LIST` calls and pod log reads while reusing observed pods, enables `reqwest` Brotli/Gzip decompression, and parallelizes S3 backup inspection and pruning.

#### Add confidential-computing RA-TLS session verification and confidential Kubernetes runtime support:

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1802](https://github.com/leptoskit/leptoskit/pull/1802)

- `leptoskit_codepush::verify::attestation`: `wasm32`-compatible `TeeKind` (AMD SEV-SNP, Intel TDX, AWS Nitro, Contrast), `HardwareMeasurement`, `AttestationPolicy`, `AttestationEvidence`, `TlsChannelBinding`, `expected_ratls_report_data`, and explicit fail-closed `AttestedSessionMachine` requiring pinned hardware root verification with zero mock/self-reported approvals.
- `leptoskit_cloud_runtime`: `ConfidentialTee`, `RuntimeProfile`, `Policy::confidential` (enforcing exact TEE `runtimeClassName` match and forbidding gateway-terminating HTTP wake interceptors), Traefik `IngressRouteTCP` TLS pass-through (`tls.passthrough: true`, `HostSNI`, port 443, TCP health probes), `confidential_runtime_class`, and fail-closed `confidential_exec_block_admission_policy` blocking `pods/exec`, `pods/attach`, `pods/portforward`, and `pods/ephemeralcontainers`.
- `leptoskit_cloud_platform`: `confidential_platform_addons` combining the TEE `RuntimeClass` and exec-blocking `ValidatingAdmissionPolicy` for confidential tenant namespaces.
- Updated `docs/agents/verification-plan.md` and `docs/src/guide/30-verifying-releases.md`.

#### Desktop CodePush, native auto-updater, and Cloud updates

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1908](https://github.com/leptoskit/leptoskit/pull/1908)

- **Desktop CodePush (macOS, Windows, Linux)**: Generated macOS, Linux, and Windows hosts now support over-the-air Wasm updates, including seamless **in-app hot refresh** without restarting (`WasmHost::replace_guest` / `App::replace_guest` / `launch_staged_in_app`), background staging, startup crash rollback, and automatic old-bundle cleanup.
- **Native Desktop Auto-Updater (`leptoskit_plugin_updater`)**: Full Electron `autoUpdater`-class updates for macOS, Windows, and Linux supporting **LeptosKit Cloud** feeds (`/_leptoskit/updates/{org}/{project}/{env}`) and **self-hosted** update servers (`updater_router` / `lk updater serve`) or static CDNs. Supports user prompts (`Prompt`), **forced / mandatory background download, atomic binary/bundle swap, and runtime restart** (`ForceBackground` / `mandatory: true`), and `InstallOnQuit`. Enforces cryptographic Ed25519 + OS-native signatures by default on **macOS and Windows**, while keeping signatures **optional/configurable on Linux**. Includes automatic post-boot cleanup of old versions and caches (`RetentionPolicy` & `VersionStore::cleanup`).
- **LeptosKit Cloud & CLI**: Built-in CodePush (`/_leptoskit/codepush/...`) and native desktop auto-updater (`/_leptoskit/updates/...`) endpoints with O(1)-RAM streaming delivery, signed release enforcement, staged rollout controls, and automatic retention sweeping. New `lk updater` subcommands (`keygen`, `release`, `publish`, `serve`, `check`, `prune`, `rollout`, `retention`), plus `lk codepush publish --cloud`, `lk codepush release --binary-deltas`, and `lk codepush prune`.
- **Configuration & Schemas**: Added `[updater]` (and per-target `[targets.<name>.updater]`) plus desktop `[codepush]` `activation` (`in-app`, `next-launch`, `force-restart`) and `retain_previous_versions`, and regenerated the published JSON Schemas.
- **OTA Performance**: Gear rolling-hash delta generation with flat chained tables and L1 bucket bitset, compact `LKD2` binary delta wire format (`.lkdelta`), 64 KiB constant-memory streaming patching, header-only container reads, O(1) `ReleaseStore` lookups, SHA-256-keyed `VerifiedCache`, and shared `wasmi::Engine` pooling for fast in-app Wasm hot reload.

#### Add enforced native/desktop host verification, containerized reproducible Wasm guest builds, and out-of-page browser extension verification:

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1801](https://github.com/leptoskit/leptoskit/pull/1801)

- Explicit fail-closed `GuestVerificationMachine`, immutable `HostVerificationStatus`, `AllowedPluginsPolicy`, and `wasm32`-compatible `BrowserVerifier` in `leptoskit_codepush::verify`.
- Host-owned `PluginPolicy` allowlist enforced inside `leptoskit_wasm` (`resolve` and `submit`) and automatically preserved across `WasmHost::replace_guest` code-push updates.
- Verified desktop code push unlocked in `leptoskit_cli` (`rust_desktop`) when `[codepush.provenance]` is valid, emitting host-owned provenance pins and `PluginPolicy` enforcement into generated `registrant.rs`, plus host-owned GTK4 verification chrome in `leptoskit_gtk::verification`.
- Containerized offline double-build Wasm guest builder `lk verify guest-build` for reproducible `wasm32-unknown-unknown` bundles.
- Out-of-page verification badge and report helper in `leptoskit_extension::verify`.

#### Declare what `lk verify` checks in `leptoskit.toml`

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1793](https://github.com/leptoskit/leptoskit/pull/1793)

Added `[verify]` and `[verify.capabilities]` configuration in `leptoskit.toml` alongside `[lint] auditability` anti-obfuscation rule knobs so projects declare their repository, trusted deployment keys, transparency log, tracking posture, egress allowlist, and secret purposes in one place.

Added `leptoskit_codepush::verify` with reusable, `wasm32`-compatible DSSE signing, RFC 6962 Merkle transparency log inclusion and consistency proofs with an anti-equivocation monitor, canonical frontend asset and capability manifests with SHA-384 SRI, and an explicit observable `VerificationMachine` state machine deriving `TrustLevel` strictly from verified claims.

Upgraded `lk verify deployment` to support Deployment Policy v3 (binding frontend asset trees, API specs, capability manifests, and transparency checkpoints) with `--json` state-machine output, added `lk verify init`, and allowed `lk verify build` to derive recipes automatically from `[verify]` in `leptoskit.toml`.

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

#### Run local Android apps with apksim

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #2007](https://github.com/leptoskit/leptoskit/pull/2007)

With Google’s Android CLI on an Apple Silicon Mac or x86-64 Linux, `lk dev --platform android` and `lk device boot` can start one APK without a VM. Screenshots, input, snapshots, hot reload and DevTools use the running instance. Use `--android-runtime emulator` for a full Android virtual device.

You can switch projects without shutting down apksim. Starting a different app stops the previous one. Debug Android builds for arm64 on Apple Silicon Macs use mio’s pipe waker so DevTools can finish a hot reload.

`lk test run` runs self-terminating test APKs in apksim. Standalone test programs still need a device or emulator with a shell.

**Breaking Rust API change.** Add `android_runtime: None` to `cli::Command::Dev`, `dev::Options`, `testing::RunArgs`, `device::DeviceCommand::Boot` and `control::Step::StartEmulator`. Wrap an existing boot ID in `Some`, or use `None` for local Android. Handle `inventory::DeviceKind::AndroidApksim` in exhaustive matches.

- **Read local code push releases from canonical Windows paths.** `FileTransport` can now read indexes and bundles from a local Windows store whose path comes from `canonicalize()`. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1518](https://github.com/leptoskit/leptoskit/pull/1518)

#### One-step desktop updates and GitHub Releases forwarding

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1926](https://github.com/leptoskit/leptoskit/pull/1926)

Setting up native desktop auto-updates and CodePush now takes a single command, and LeptosKit Cloud can host signed desktop update feeds for free by forwarding downloads straight to GitHub Releases.

- **`lk updater init`**: generates Ed25519 signing keys outside the repository, writes `[cloud]`, `[updater]` (including optional `github_repo`), `[codepush]` (`--with-codepush`), and `native.plugins = ["updater"]` into `leptoskit.toml`, wires `leptoskit/updater` and `leptoskit_plugin_updater` across the app crate and macOS/Linux/Windows hosts, and scaffolds a desktop-only `UpdateBanner` component.
- **Free zero-egress LeptosKit Cloud forwarding to GitHub Releases**: pass `--github-release owner/repo@vX.Y.Z`, `--from-github` (reading `[updater].github_repo`), or `--external-base-url` with `--publish` to `lk updater release` or `lk updater publish`. LeptosKit Cloud serves the signed manifest, rollout cohorts, and kill switches while responding to artifact downloads with a `307 Temporary Redirect` directly to GitHub Releases — zero Cloud storage or egress, with full Ed25519, SHA-256, and OS signature verification on the client.
- **Desktop plugin & host fixes**: fixes `leptoskit_plugin_updater` runtime metadata (`tui` instead of unsupported `watchos`/`wearos`), makes `native.plugins = ["updater"]` skip mobile/non-desktop targets safely, fixes macOS `"in-app"` CodePush activation parsing, and forwards `auto_download` and `install_on_quit` from `[updater]` into desktop hosts.
- **End-to-end desktop OTA tests & advisory CI**: adds live Linux/macOS/Windows integration tests covering on-the-fly CodePush guest hot-swaps (with trap rollback and cleanup) and native auto-updater atomic swap + real process relaunch (direct `LKD2` deltas and `307` GitHub Releases forwarding), plus a non-required cross-OS workflow in `.github/workflows/desktop-ota-e2e.yml`.

- **Keep work available when a cached rollout expires.** Native hosts can record and settle work offline after an authenticated rollout expires. Updates wait for renewal. An overdue security minimum still restricts new sensitive operations for admitted installations below that minimum. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1520](https://github.com/leptoskit/leptoskit/pull/1520)
- **Speed up verification auditing, crypto, and live checks.** Fuses parallel directory walking with per-file auditing in `leptoskit_lint`, adds an ASCII SIMD pre-filter with localized escape decoding, and introduces a zero-allocation Rust lexical `unsafe` counter that skips full `syn` parsing on `unsafe`-only files with automatic fallback. Eliminates intermediate heap allocations across `leptoskit_codepush` Merkle proof verification, manifest digesting, and HTTP receipts, uses zero-copy `HeaderValue` transfer in `leptoskit_axum` and zero-allocation `HashMap` origin lookups in `leptoskit_cloud`, collapses `lk verify live` into two network RTTs, and overlaps local workspace auditing with remote live probes in `lk verify score`. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1893](https://github.com/leptoskit/leptoskit/pull/1893)
- **Speed up audit pre-filtering and receipt verification.** Replaces multi-pass `RegexSet` pre-filtering in `leptoskit_lint` with a single-pass Teddy SIMD scanner and in-place call-site guards for `build.rs`, `RawHtml::trusted`, `.attr`, `env::var`, and doc-comment lines, cutting full-workspace release auditing by another ~1.5x with exact `syn` AST parity. Adds zero-clone `ReceiptMachine::into_report` and direct byte-slice RFC 9421 signature formatting in `leptoskit_codepush`. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1897](https://github.com/leptoskit/leptoskit/pull/1897)
- **Speed up full-stack verification and auditing.** `MerkleLog` now maintains an aligned power-of-two subtree cache so root hashes, inclusion proofs, and consistency proofs run in O(log N) time with wire-identical serialization. `leptoskit_lint::audit_project` and `audit_project_with_signals` parallelize Rust file scanning with Rayon, combine anti-obfuscation and `unsafe` walks, and use a sound pre-filter with single-pass Trust Score signal collection. `leptoskit_axum` and `leptoskit_cloud` serve verification endpoints as pre-serialized zero-copy `Bytes`, and `lk verify live`, `lk verify score`, and bundle hashing parallelize independent HTTP fetches and SHA-256/SHA-384 hashing. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1885](https://github.com/leptoskit/leptoskit/pull/1885)

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-27)

### Features

- **Publish a signed rollout without replacing the release.** Use `lk codepush rollout` to pause, resume, expand or withdraw the latest release and set security deadlines. Publish and pull keep the signed policy with its release in one index. Rust hosts can fetch both with `CodePushClient::latest_with_rollout` even when the release is already installed. Legacy checks refuse governed indexes. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1513](https://github.com/leptoskit/leptoskit/pull/1513)
- **Sign rollout controls and guard update activation.** Publishers can expand, pause or withdraw a rollout without replacing the signed bundle. The new Rust API lets hosts stage silently, protect work across restarts and distinguish a security deadline from a store upgrade. Hosts opt in by evaluating and persisting rollout decisions. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1512](https://github.com/leptoskit/leptoskit/pull/1512)
- **Enforce signed rollouts for native tracks.** Sign a rollout before publishing to a strict native track. The installer remembers policy changes across restarts, stages eligible updates silently and checks permission again at cold start and health confirmation. Hosts can report protected work and snooze interruptions. Apps without native tracks keep their existing lifecycle. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1514](https://github.com/leptoskit/leptoskit/pull/1514)

#### Review the native app on a phone

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1643](https://github.com/leptoskit/leptoskit/pull/1643)

`lk review --phone` builds the native app of both versions for the LeptosKit app on your phone. Scan the code, and the app in your hand switches between before and after when you or the agent do so on the computer, and stays on the screen you were on.

The phone tells the review what it shows. The page follows it from screen to screen, lists what is different there, and outlines it in the native app. Press **Comment** on the computer and tap an element on the phone to say something about it.

Away from your network, `lk review --host my-mac.tail1234.ts.net` puts your computer's Tailscale name in the link. The LeptosKit app takes addresses of a Tailscale network now.

A server that offers development guests can name a DevTools hub with each one, in the `leptoskit-devtools` header (`leptoskit_codepush::dev::HUB_HEADER`). An app reports to it while it runs that guest, through `Reporter::source_to`. It has to be a path on the server the guest came from. Debug builds of an app with the `dev-client` plugin include the reporter.

#### Open a review in the LeptosKit app from a link

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1669](https://github.com/leptoskit/leptoskit/pull/1669)

With `lk review --phone`, the review's page has **Open in the app** on a phone. One press goes from the browser to the LeptosKit app, which runs the native app before and after the change. So one code is enough: scan it with the phone's camera, look around in the browser, and go on in the app.

The link is `leptoskit://open?url=<address>`, and any page can have one. The LeptosKit app names the computer it leads to, and waits for a press on **Open**. Build the app again from `examples/dev_client` to have it.

- **Show a download notice only while an update is eligible.** The iOS and Android hosts recheck a staged release without consuming the app's one-time rollout prompts. The notice stays hidden during protected work and snoozes. Dismissing a download hides the same bundle across windows and restarts. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1515](https://github.com/leptoskit/leptoskit/pull/1515)
- **Target updates to an eligible native build.** Set `[codepush.native_track]` with `distribution = "internal"` on iOS or Android, or `"direct"` on Android. Strict releases require a positive `--build-number` and cannot target mobile stores. Archive the generated `codepush.json` and point `baseline` at that file to release a compatible guest. Strict hosts reject updates for a different track, a different major or a version below the native baseline. Existing configurations keep their current channels. Rust callers constructing `UpdateConfiguration` directly can set `track: None` for the existing behavior. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1514](https://github.com/leptoskit/leptoskit/pull/1514)

## [0.5.1](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.1) (2026-12-14)

### Changed

- **No package-specific changes were recorded; `leptoskit_codepush` was updated to 0.5.1 as part of group `release`.**

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-12)

### Features

#### `leptoskit dev` serves guests on loopback with a token

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1297](https://github.com/leptoskit/leptoskit/pull/1297)

`leptoskit dev` now serves the compiled guests of your native apps on a loopback port, so only the apps it launched on this machine, in a simulator or emulator, and a phone plugged in over USB can reach them. To load the app on a phone over Wi-Fi, pass `--expose-guests`: the printed link and QR code then carry a token made for this run, and the server refuses any guest request whose link does not carry it before it serves or waits for anything, so someone else on the network can no longer download your unreleased guest from the right port.

`leptoskit_codepush::dev`'s `guest_path` now takes that token, and new `fresh_token` and `token_matches` helpers mint one and check a presented one in constant time, so a host can check the same kind of token before it follows a development guest. `leptoskit_plugin_dev_client`'s `session_link` takes the token for the link it renders, and `guest_url` refuses an address that carries no token.

## [0.4.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.4.0) (2026-12-02)

### Features

#### Versioned native capability contracts

_Owner:_ Ifiok Jr. · _Introduced in:_ [442b38b](https://github.com/leptoskit/leptoskit/commit/442b38b81352231ebb9810f646247bd548ed353c) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

Native builds now resolve a typed host capability descriptor from the destination flavour, the plugin registrations they actually generated, and the non-secret plugin options. `native bundle` writes `capabilities.json` beside the bundle with a stable SHA-256 digest, and the mobile host embeds the same descriptor in `codepush.json`.

`[native]` gains `required-plugins`, `optional-plugins`, `required-capabilities`, and `optional-capabilities`. A required plugin or capability the selected host cannot run fails the build before packaging, regardless of `missing-plugins`; an optional omission warns with the platform and reason. Existing `plugins` and `missing-plugins` keep their behavior when no requirement lists are set, and a capability declaration never grants access.

Signed releases carry versioned required/optional requirements in `runtime.json`. The installed host checks them against its own descriptor before staging or activating an update; unsupported, unknown, or experimental-without-opt-in requirements are refused. Releases built before this format still pass the legacy ABI, shell, and plugin checks and are reported as legacy, never as verified-compatible. Unknown contract versions and conflicting or duplicate entries are rejected.

Guest requirements bind the bridge protocol as well as the rendering ABI. Explicitly optional plugins no longer enter the legacy required-plugin list. Watch preparation checks requirements before writing its stubs and emits a descriptor; standalone bundles place host evidence beside the output directory.

Updates whose older-style plugin grants have no available implementation report `incomplete` while preserving the existing missing-plugin fallback. Explicit required entries still reject unavailable plugins; explicit optional entries may be omitted. A versioned host descriptor must agree with its own grant list before it can check a release.

Generated iOS and Android update controls show whether host requirements were checked, plugin availability remains incomplete, or only legacy checks ran. A missing report from an older runtime is shown as unreported. None of these states claims that the updated app passed device tests.

The descriptor also names `host.timer` where the generated host enables the reserved `leptoskit.timer` plugin, so `required-capabilities = ["host.timer"]` fails before packaging on hosts that run no guest and is checked by code push on older store builds.

## [0.3.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.3.0) (2026-11-06)

### Breaking changes

#### leptoskit_codepush: over-the-air updates

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #429](https://github.com/leptoskit/leptoskit/pull/429)

`leptoskit_codepush` ships interface changes to native apps without a store review: signed, content-hashed releases of the Wasm bundle, packed into one file, with binary deltas so a device downloads only the chunks that changed.

`leptoskit codepush` packs, signs, and publishes releases to a static channel layout that any file server, object store, or CDN can host, and `leptoskit_wasm` stages them on the device. A client accepts only releases signed by a trusted key and newer than what it runs, so a compromised registry can neither ship its own code nor roll a device back. A host can also require independent source approvals: rebuilders who built the same files from a public commit and signed to say so.

### Fixes

- **Correct README claims about generated renderers, accessibility, runtime plugin registration, password screens, RPC macros, and interpreter updates.** Share crate summaries with Rust documentation and derive MSRV badges from Cargo through MDT templates, with a documentation drift check. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #515](https://github.com/leptoskit/leptoskit/pull/515)

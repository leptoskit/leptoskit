# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.5.3](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.3) (2026-12-27)

### Changed

- **No package-specific changes were recorded; `leptoskit_codepush` was updated to 0.5.3 as part of group `release`.**

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-26)

### Features

- **Publish a signed rollout without replacing the release.** Use `lk codepush rollout` to pause, resume, expand or withdraw the latest release and set security deadlines. Publish and pull keep the signed policy with its release in one index. Rust hosts can fetch both with `CodePushClient::latest_with_rollout` even when the release is already installed. Legacy checks refuse governed indexes. _Owner:_ Ifiok Jr. · _Introduced in:_ [83138b7](https://github.com/leptoskit/leptoskit/commit/83138b7e42c5c0434b50adae6dd390fed38a1ff0)
- **Sign rollout controls and guard update activation.** Publishers can expand, pause or withdraw a rollout without replacing the signed bundle. The new Rust API lets hosts stage silently, protect work across restarts and distinguish a security deadline from a store upgrade. Hosts opt in by evaluating and persisting rollout decisions. _Owner:_ Ifiok Jr. · _Introduced in:_ [1bfbabe](https://github.com/leptoskit/leptoskit/commit/1bfbabed1b07eb6ac5f44b16910b87eba3c17db0)
- **Enforce signed rollouts for native tracks.** Sign a rollout before publishing to a strict native track. The installer remembers policy changes across restarts, stages eligible updates silently and checks permission again at cold start and health confirmation. Hosts can report protected work and snooze interruptions. Apps without native tracks keep their existing lifecycle. _Owner:_ Ifiok Jr. · _Introduced in:_ [722e82b](https://github.com/leptoskit/leptoskit/commit/722e82b3330d719ee6529af5197ce494cb592e97)

#### Review the native app on a phone

_Owner:_ Ifiok Jr. · _Introduced in:_ [740c3d0](https://github.com/leptoskit/leptoskit/commit/740c3d04de56ebc185bab104e8be70528db4322b)

`lk review --phone` builds the native app of both versions for the LeptosKit app on your phone. Scan the code, and the app in your hand switches between before and after when you or the agent do so on the computer, and stays on the screen you were on.

The phone tells the review what it shows. The page follows it from screen to screen, lists what is different there, and outlines it in the native app. Press **Comment** on the computer and tap an element on the phone to say something about it.

Away from your network, `lk review --host my-mac.tail1234.ts.net` puts your computer's Tailscale name in the link. The LeptosKit app takes addresses of a Tailscale network now.

A server that offers development guests can name a DevTools hub with each one, in the `leptoskit-devtools` header (`leptoskit_codepush::dev::HUB_HEADER`). An app reports to it while it runs that guest, through `Reporter::source_to`. It has to be a path on the server the guest came from. Debug builds of an app with the `dev-client` plugin include the reporter.

#### Open a review in the LeptosKit app from a link

_Owner:_ Ifiok Jr. · _Introduced in:_ [207a34e](https://github.com/leptoskit/leptoskit/commit/207a34e99008bf6929bca9d40df5e91af0563c1e)

With `lk review --phone`, the review's page has **Open in the app** on a phone. One press goes from the browser to the LeptosKit app, which runs the native app before and after the change. So one code is enough: scan it with the phone's camera, look around in the browser, and go on in the app.

The link is `leptoskit://open?url=<address>`, and any page can have one. The LeptosKit app names the computer it leads to, and waits for a press on **Open**. Build the app again from `examples/dev_client` to have it.

- **Show a download notice only while an update is eligible.** The iOS and Android hosts recheck a staged release without consuming the app's one-time rollout prompts. The notice stays hidden during protected work and snoozes. Dismissing a download hides the same bundle across windows and restarts. _Owner:_ Ifiok Jr. · _Introduced in:_ [cfbf157](https://github.com/leptoskit/leptoskit/commit/cfbf157037ecd8bf7b0d6ffd55f16123e9627e8e)
- **Target updates to an eligible native build.** Set `[codepush.native_track]` with `distribution = "internal"` on iOS or Android, or `"direct"` on Android. Strict releases require a positive `--build-number` and cannot target mobile stores. Archive the generated `codepush.json` and point `baseline` at that file to release a compatible guest. Strict hosts reject updates for a different track, a different major or a version below the native baseline. Existing configurations keep their current channels. Rust callers constructing `UpdateConfiguration` directly can set `track: None` for the existing behavior. _Owner:_ Ifiok Jr. · _Introduced in:_ [722e82b](https://github.com/leptoskit/leptoskit/commit/722e82b3330d719ee6529af5197ce494cb592e97)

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

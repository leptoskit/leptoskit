# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-19)

### Changed

- **No package-specific changes were recorded; `leptoskit_plugin_dev_client` was updated to 0.5.2 as part of group `release`.**

## [0.5.1](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.1) (2026-12-14)

### Changed

- **No package-specific changes were recorded; `leptoskit_plugin_dev_client` was updated to 0.5.1 as part of group `release`.**

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-12)

### Features

#### `leptoskit dev` serves guests on loopback with a token

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1297](https://github.com/leptoskit/leptoskit/pull/1297)

`leptoskit dev` now serves the compiled guests of your native apps on a loopback port, so only the apps it launched on this machine, in a simulator or emulator, and a phone plugged in over USB can reach them. To load the app on a phone over Wi-Fi, pass `--expose-guests`: the printed link and QR code then carry a token made for this run, and the server refuses any guest request whose link does not carry it before it serves or waits for anything, so someone else on the network can no longer download your unreleased guest from the right port.

`leptoskit_codepush::dev`'s `guest_path` now takes that token, and new `fresh_token` and `token_matches` helpers mint one and check a presented one in constant time, so a host can check the same kind of token before it follows a development guest. `leptoskit_plugin_dev_client`'s `session_link` takes the token for the link it renders, and `guest_url` refuses an address that carries no token.

## [0.4.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.4.0) (2026-12-02)

### Features

- **`leptoskit dev` serves phone guests on the local network and prints a QR code for them.** The LeptosKit app scans that code, or takes the address, and runs the unsigned debug guest. Only a local `http` or `https` address is accepted. _Owner:_ Ifiok Jr. · _Introduced in:_ [a7b4d40](https://github.com/leptoskit/leptoskit/commit/a7b4d400154fef9c3dcc13e434766a66240c90b2) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

### Fixes

- **Expose the Apple development-session callback from the shared bridge so the development-client plugin can compile independently of the app host.** _Owner:_ Ifiok Jr. · _Introduced in:_ [7237130](https://github.com/leptoskit/leptoskit/commit/723713098b125431f6e762cbf4b6f3ebe5506a23) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

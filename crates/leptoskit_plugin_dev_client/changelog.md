# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.5.3](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.3) (2026-12-27)

### Changed

- **No package-specific changes were recorded; `leptoskit_plugin_dev_client` was updated to 0.5.3 as part of group `release`.**

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-26)

### Features

#### Connect the LeptosKit app beyond your Wi-Fi

_Owner:_ Ifiok Jr. · _Introduced in:_ [0130e45](https://github.com/leptoskit/leptoskit/commit/0130e458b32d6d767c16ca145a07c4d2e19ad6a5)

The LeptosKit app takes the address of a computer in the same Tailscale network, by its `.ts.net` name or its `100.64.0.0/10` address, on iOS and Android. The Rust part of the `dev-client` plugin allowed these already, but the Swift and Kotlin parts still refused them.

It also takes a public address, when that is a name with `https`. A code from the internet doesn't open by itself: the app names the host, and you press **Connect** if you trust whoever sent it. `leptoskit_plugin_dev_client::public_host` tells the two kinds apart, for an app of your own with this plugin.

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

#### Scan the code from your computer on an iPhone

_Owner:_ Ifiok Jr. · _Introduced in:_ [cc99e06](https://github.com/leptoskit/leptoskit/commit/cc99e06708988c96438d928b538f7fda84b66ad4)

The LeptosKit app on an iPhone reads the QR code that `lk dev` and `lk review --phone` print. Before, only Android had a scanner, and on an iPhone you had to paste the address.

An iOS app with the `dev-client` plugin now needs a reason for the camera in its `Info.plist`. A build without one stops and says so:

```xml
<key>NSCameraUsageDescription</key>
<string>The camera reads the code that opens an app from your computer.</string>
```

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

# Development client

<!-- {=crateBadges|replace:"CRATE_NAME":"leptoskit_plugin_dev_client"} -->

<p align="center">
  <a href="https://crates.io/crates/leptoskit_plugin_dev_client"><img alt="crates.io" src="https://img.shields.io/crates/v/leptoskit_plugin_dev_client.svg"></a>
  <a href="https://docs.rs/leptoskit_plugin_dev_client"><img alt="docs.rs" src="https://docs.rs/leptoskit_plugin_dev_client/badge.svg"></a>
  <a href="https://github.com/leptoskit/leptoskit/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/leptoskit/leptoskit/actions/workflows/ci.yml/badge.svg"></a>
  <a href="https://github.com/leptoskit/leptoskit/blob/main/Cargo.toml"><img alt="MSRV" src="https://img.shields.io/badge/MSRV-1.95.0-blue.svg"></a>
  <a href="https://opensource.org/license/unlicense"><img alt="License: Unlicense" src="https://img.shields.io/badge/license-Unlicense-blue.svg"></a>
</p>

<!-- {/crateBadges} -->

<!-- {=p_dev_clientSummary} -->

Add `leptoskit_plugin_dev_client` as a direct dependency and select the `dev-client` plugin in `native.plugins`. Connects a development phone to a local `leptoskit dev` session via the run's scoped QR-code capability URL, on the local network or over `https`.

<!-- {/p_dev_clientSummary} -->

The LeptosKit phone app uses this plugin to follow the unsigned guest `leptoskit dev` is serving.

`guest_url` turns a scanned or pasted address into `http://<host>:<port>/_leptoskit/dev/<token>/<android|ios>/guest`, where `<token>` is the session token the address carries. It accepts only `http` and `https`, with no username, query, or fragment, and only a host on the local network: loopback, a private or link-local address, `localhost`, a `.local` name, or an address or `.ts.net` name of a Tailscale network. With `https`, it accepts a public name too, such as the one `leptoskit review --share` gives a review. An address without a token is refused.

`public_host` says when the guest comes from the internet. Whoever has that host decides what the app runs, so ask before you connect to one that came from a code. The LeptosKit app names the host and waits for a press on **Connect**.

`DevClientLink` opens a link such as `leptoskit://open?url=<address>` on Android and iOS, after asking. Pass it what the app was opened with: `DevClientLink.open(this, intent)` in the activity, and `DevClientLink.open(url, over: window)` in the scene's delegate. The app declares the scheme itself, as `examples/dev_client` does.

On Android and iOS, `scan` opens the camera and returns the text of the first QR code. It asks for the camera the first time, so an iOS app needs `NSCameraUsageDescription` in its `Info.plist`; a build without it stops and says so. `connect` asks the running app to follow that guest, on Apple platforms and Android. Other platforms leave the plugin out.

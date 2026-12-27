# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.5.3](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.3) (2026-12-27)

### Changed

- **No package-specific changes were recorded; `leptoskit_plugin_network_info` was updated to 0.5.3 as part of group `release`.**

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-26)

### Changed

- **No package-specific changes were recorded; `leptoskit_plugin_network_info` was updated to 0.5.2 as part of group `release`.**

## [0.5.1](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.1) (2026-12-14)

### Changed

- **No package-specific changes were recorded; `leptoskit_plugin_network_info` was updated to 0.5.1 as part of group `release`.**

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-12)

### Changed

#### No package-specific changes were recorded; `leptoskit_plugin_network_info` was updated to 0.5.0 as part of group `release`.

## [0.4.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.4.0) (2026-12-02)

### Features

#### Wi-Fi name and local addresses

_Owner:_ Ifiok Jr. · _Introduced in:_ [321cb35](https://github.com/leptoskit/leptoskit/commit/321cb35d85f533cd2ba488d0f70787fb070bdacf) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

The new `leptoskit_plugin_network_info` crate, runtime name `network-info`, ports Flutter's `network_info_plus`. `guest::NetworkInfo::snapshot` returns the Wi-Fi network's name (SSID) and BSSID, and its IPv4 address, IPv6 address, subnet mask, broadcast address, and gateway, for apps that set up or find devices on the local network.

Every field is `None` when the platform withholds it; the plugin never passes on stand-ins such as Android's `<unknown ssid>` or `02:00:00:00:00:00`, and never asks for permission. The SSID and BSSID need location permission, which the `location` plugin requests; on iOS they also need the Access Wi-Fi Information entitlement. An SSID is up to 32 bytes that need not be valid text: `Ssid::as_bytes` returns them as reported, and `Ssid::to_str` returns text when they are UTF-8.

iOS reads `NEHotspotNetwork`, macOS CoreWLAN, and Android `WifiManager` with the Wi-Fi network's `LinkProperties`. Desktop Rust reports the addresses and gateway of the interface the default route leaves through, without a name, and the browser returns `Unavailable`. It is a separate plugin from `network` so an app that only checks connectivity never declares Wi-Fi permissions or hands Wi-Fi identifiers to its guest code.

# `leptoskit_plugin_watch_sync`

<!-- {=crateBadges|replace:"CRATE_NAME":"leptoskit_plugin_watch_sync"} -->

<p align="center">
  <a href="https://crates.io/crates/leptoskit_plugin_watch_sync"><img alt="crates.io" src="https://img.shields.io/crates/v/leptoskit_plugin_watch_sync.svg"></a>
  <a href="https://docs.rs/leptoskit_plugin_watch_sync"><img alt="docs.rs" src="https://docs.rs/leptoskit_plugin_watch_sync/badge.svg"></a>
  <a href="https://github.com/leptoskit/leptoskit/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/leptoskit/leptoskit/actions/workflows/ci.yml/badge.svg"></a>
  <a href="https://github.com/leptoskit/leptoskit/blob/main/Cargo.toml"><img alt="MSRV" src="https://img.shields.io/badge/MSRV-1.95.0-blue.svg"></a>
  <a href="https://opensource.org/license/unlicense"><img alt="License: Unlicense" src="https://img.shields.io/badge/license-Unlicense-blue.svg"></a>
</p>

<!-- {/crateBadges} -->

<!-- {=p_watch_syncSummary} -->

Add `leptoskit_plugin_watch_sync` as a direct dependency and select the `watch-sync` plugin in `native.plugins`; guests enable the `guest` feature and reuse `guest::WatchSync`. Provides bidirectional phone and watch companion messaging and durable transfers over `WatchConnectivity`, Wear OS Data Layer, and Huawei Wear Engine.

<!-- {/p_watch_syncSummary} -->

Bidirectional messaging and durable background transfers between a watch and its paired phone:

- **Apple (iOS ↔ watchOS)**: `WatchConnectivity` (`WCSession.sendMessage`, `transferUserInfo`).
- **Android ↔ Wear OS (including Samsung Galaxy Watch)**: Google Play Services Wearable (`MessageClient`, `DataClient`, `NodeClient`).
- **Huawei HarmonyOS ↔ Huawei Watch**: `@kit.WearEngine` P2P messaging when available.

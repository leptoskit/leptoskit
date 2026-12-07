# leptoskit_platform

<!-- {=crateBadges|replace:"CRATE_NAME":"leptoskit_platform"} -->

<p align="center">
  <a href="https://crates.io/crates/leptoskit_platform"><img alt="crates.io" src="https://img.shields.io/crates/v/leptoskit_platform.svg"></a>
  <a href="https://docs.rs/leptoskit_platform"><img alt="docs.rs" src="https://docs.rs/leptoskit_platform/badge.svg"></a>
  <a href="https://github.com/leptoskit/leptoskit/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/leptoskit/leptoskit/actions/workflows/ci.yml/badge.svg"></a>
  <a href="https://github.com/leptoskit/leptoskit/blob/main/Cargo.toml"><img alt="MSRV" src="https://img.shields.io/badge/MSRV-1.95.0-blue.svg"></a>
  <a href="https://opensource.org/license/unlicense"><img alt="License: Unlicense" src="https://img.shields.io/badge/license-Unlicense-blue.svg"></a>
</p>

<!-- {/crateBadges} -->

<!-- {=platformSummary} -->

Contracts for platform extension crates: a versioned manifest, a capability matrix, and scaffold file lists. In-tree and (later) out-of-tree shells implement these so the CLI can grow destinations without baking every OS into `leptoskit_config`.

<!-- {/platformSummary} -->

First-party destinations (web, iOS, Android, macOS, Windows, Linux, terminal, browser extension, and shipping Meta Quest packaging via `quest`) stay in `leptoskit_config::Platform`. Niche or experimental shells that should not enlarge those enums forever implement [`PlatformExtension`](https://docs.rs/leptoskit_platform) and own their host templates and capability manifests.

Today the CLI registers in-tree extensions through a builtin table and exposes them under `leptoskit native platform`. The same [`Manifest`](https://docs.rs/leptoskit_platform) shape is what an out-of-tree sidecar will speak later.

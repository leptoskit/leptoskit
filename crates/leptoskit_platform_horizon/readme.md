# leptoskit_platform_horizon

<!-- {=crateBadges|replace:"CRATE_NAME":"leptoskit_platform_horizon"} -->

<p align="center">
  <a href="https://crates.io/crates/leptoskit_platform_horizon"><img alt="crates.io" src="https://img.shields.io/crates/v/leptoskit_platform_horizon.svg"></a>
  <a href="https://docs.rs/leptoskit_platform_horizon"><img alt="docs.rs" src="https://docs.rs/leptoskit_platform_horizon/badge.svg"></a>
  <a href="https://github.com/leptoskit/leptoskit/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/leptoskit/leptoskit/actions/workflows/ci.yml/badge.svg"></a>
  <a href="https://github.com/leptoskit/leptoskit/blob/main/Cargo.toml"><img alt="MSRV" src="https://img.shields.io/badge/MSRV-1.95.0-blue.svg"></a>
  <a href="https://opensource.org/license/unlicense"><img alt="License: Unlicense" src="https://img.shields.io/badge/license-Unlicense-blue.svg"></a>
</p>

<!-- {/crateBadges} -->

<!-- {=horizonPlatformSummary} -->

Experimental Meta Horizon platform extension: Horizon Worlds TypeScript Custom UI (`horizon/ui`) host templates, capability manifest, and offline web-bundle validation.

<!-- {/horizonPlatformSummary} -->

Supports two Meta Horizon workflows under the `horizon` extension id (`leptoskit native platform`):

1. **Meta Horizon Worlds (`horizon/ui` TypeScript API 2.0):** scaffolds a foreign-headless scene interpreter (`scripts/scene.ts`) and `UIComponent` host (`scripts/LeptosKitHost.ts`) that renders leptoskit render transactions into `horizon/ui` `View`, `Text`, `Pressable`, `ScrollView`, and `Image` nodes.
2. **Meta Horizon Creator Program (MHCP) hackathon web bundles (`.zip`):** validates and packages self-contained, offline HTML5 / WebGL / Wasm builds (`index.html` at the archive root, relative paths, zero external CDN/network URLs, ≤ 35 MiB default budget) via `leptoskit native platform package horizon`.

Shipping Meta Quest (Horizon OS) headset APKs stay on the first-party `quest` destination (`leptoskit build --platform quest`, `leptoskit publish quest`). This crate does **not** add a `horizon` variant to `leptoskit_config::Platform`.

```rust
use leptoskit_platform::PlatformExtension;
use leptoskit_platform_horizon::Horizon;

assert_eq!(Horizon.id(), "horizon");
assert!(Horizon.manifest().experimental);
```

# leptoskit_platform_harmonyos

<!-- {=crateBadges|replace:"CRATE_NAME":"leptoskit_platform_harmonyos"} -->

<p align="center">
  <a href="https://crates.io/crates/leptoskit_platform_harmonyos"><img alt="crates.io" src="https://img.shields.io/crates/v/leptoskit_platform_harmonyos.svg"></a>
  <a href="https://docs.rs/leptoskit_platform_harmonyos"><img alt="docs.rs" src="https://docs.rs/leptoskit_platform_harmonyos/badge.svg"></a>
  <a href="https://github.com/leptoskit/leptoskit/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/leptoskit/leptoskit/actions/workflows/ci.yml/badge.svg"></a>
  <a href="https://github.com/leptoskit/leptoskit/blob/main/Cargo.toml"><img alt="MSRV" src="https://img.shields.io/badge/MSRV-1.95.0-blue.svg"></a>
  <a href="https://opensource.org/license/unlicense"><img alt="License: Unlicense" src="https://img.shields.io/badge/license-Unlicense-blue.svg"></a>
</p>

<!-- {/crateBadges} -->

<!-- {=harmonyosPlatformSummary} -->

HarmonyOS platform extension: ArkUI host templates and the capability manifest the CLI and docs use for the experimental destination.

<!-- {/harmonyosPlatformSummary} -->

This crate owns the ArkUI / Stage-model host templates and capability [`Manifest`](https://docs.rs/leptoskit_platform). The CLI orchestrates prepare, NDK cross-compilation, plugin registration, and HAP packaging.

HarmonyOS is not a committed first-party shipping target. Prefer it for experiments; do not treat HAP packaging as production-ready without device validation.

```rust
use leptoskit_platform::PlatformExtension;
use leptoskit_platform_harmonyos::HarmonyOs;

let extension = HarmonyOs;
assert_eq!(extension.id(), "harmonyos");
let _ = extension.manifest();
```

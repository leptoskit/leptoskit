# leptoskit_platform_oculus

<!-- {=crateBadges|replace:"CRATE_NAME":"leptoskit_platform_oculus"} -->

<p align="center">
  <a href="https://crates.io/crates/leptoskit_platform_oculus"><img alt="crates.io" src="https://img.shields.io/crates/v/leptoskit_platform_oculus.svg"></a>
  <a href="https://docs.rs/leptoskit_platform_oculus"><img alt="docs.rs" src="https://docs.rs/leptoskit_platform_oculus/badge.svg"></a>
  <a href="https://github.com/leptoskit/leptoskit/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/leptoskit/leptoskit/actions/workflows/ci.yml/badge.svg"></a>
  <a href="https://github.com/leptoskit/leptoskit/blob/main/Cargo.toml"><img alt="MSRV" src="https://img.shields.io/badge/MSRV-1.95.0-blue.svg"></a>
  <a href="https://opensource.org/license/unlicense"><img alt="License: Unlicense" src="https://img.shields.io/badge/license-Unlicense-blue.svg"></a>
</p>

<!-- {/crateBadges} -->

<!-- {=oculusPlatformSummary} -->

Experimental Meta Quest / Oculus foreign-headless platform extension: host stubs and capability manifest. First-party Meta Quest packaging uses `leptoskit build --platform quest` and `leptoskit publish quest`.

<!-- {/oculusPlatformSummary} -->

Day-one render strategy is **foreign-headless**: a Wasm guest records mutations; a future Quest shell applies render transactions to a 2D panel (and later world-space quads). The extension id is `oculus`.

Shipping headset APKs that reuse the Android host are the first-party `quest` destination (`leptoskit build --platform quest`, `[native.quest]`). This crate does **not** add an `oculus` variant to `leptoskit_config::Platform`. Scaffold stubs with `leptoskit native platform scaffold oculus`.

```rust
use leptoskit_platform::PlatformExtension;
use leptoskit_platform_oculus::Oculus;

assert_eq!(Oculus.id(), "oculus");
assert!(Oculus.manifest().experimental);
```

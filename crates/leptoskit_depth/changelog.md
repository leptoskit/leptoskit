# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.5.3](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.3) (2026-12-27)

### Changed

- **No package-specific changes were recorded; `leptoskit_depth` was updated to 0.5.3 as part of group `release`.**

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-26)

### Changed

- **No package-specific changes were recorded; `leptoskit_depth` was updated to 0.5.2 as part of group `release`.**

## [0.5.1](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.1) (2026-12-14)

### Changed

- **No package-specific changes were recorded; `leptoskit_depth` was updated to 0.5.1 as part of group `release`.**

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-12)

### Changed

#### No package-specific changes were recorded; `leptoskit_depth` was updated to 0.5.0 as part of group `release`.

## [0.4.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.4.0) (2026-12-02)

### Features

#### Depth from the camera picture, for phones that measure none

_Owner:_ Ifiok Jr. · _Introduced in:_ [1468b7b](https://github.com/leptoskit/leptoskit/commit/1468b7b0f64d5788e10effae252efd10badb4554) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

The new `leptoskit_depth` crate reads metric depth from one camera picture on the device, for AR on phones whose platform has no depth: the Solana Seeker and other phones without ARCore, ARCore phones without the Depth API, and iPhones without LiDAR. It runs Depth Anything V2 Small, the authors' fine-tune for rooms, quantised to 27 MB, in pure Rust through tract: about a quarter of a second a picture on one core of an Apple M4, with no native library to ship.

`DepthModel::from_bytes` loads the model and `estimate` reads a `Picture` (RGB, RGBA, BGRA, or NV12 pixels, any quarter turn from upright, with the lens's intrinsics) into a `DepthMap` of metres along the camera's forward axis, laid over the picture as the camera read it, its scale corrected for the lens. `DepthWorker` runs it on its own thread about once a second for an AR runtime that hands over frames and must never wait. The model file is not in the crate: `MODEL` pins it by SHA-256 and says where to fetch it, `MODEL_LICENSE` is its Apache-2.0 licence, and an app ships both in its assets.

The `xr` plugin does not call it yet, and it has not run on a phone.

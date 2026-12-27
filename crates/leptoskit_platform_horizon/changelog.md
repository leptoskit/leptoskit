# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.5.3](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.3) (2026-12-27)

### Changed

- **No package-specific changes were recorded; `leptoskit_platform_horizon` was updated to 0.5.3 as part of group `release`.**

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-26)

### Changed

- **No package-specific changes were recorded; `leptoskit_platform_horizon` was updated to 0.5.2 as part of group `release`.**

## [0.5.1](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.1) (2026-12-14)

### Changed

- **No package-specific changes were recorded; `leptoskit_platform_horizon` was updated to 0.5.1 as part of group `release`.**

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-12)

### Changed

#### No package-specific changes were recorded; `leptoskit_platform_horizon` was updated to 0.5.0 as part of group `release`.

## [0.4.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.4.0) (2026-12-02)

### Features

#### Meta Horizon platform extension and MHCP packager

_Owner:_ Ifiok Jr. · _Introduced in:_ [79d602f](https://github.com/leptoskit/leptoskit/commit/79d602ffab7e56bd032ca83be7a1fae42d704d98) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

Add the experimental `leptoskit_platform_horizon` platform extension (`horizon`), registered under `leptoskit native platform` alongside `harmonyos` and `oculus`.

- **`leptoskit native platform scaffold horizon`** generates `hosts/horizon/` with Meta Horizon Worlds Desktop Editor TypeScript Custom UI host scripts (`scripts/scene.ts`, `scripts/LeptosKitHost.ts`, `scripts/scene_test.ts`) implementing leptoskit `version: 1` render transactions over `horizon/ui`, plus Meta Horizon Creator Program (MHCP) offline web submission templates (`mhcp/index.html`, `mhcp/BUILD_LOG.md`).
- **`leptoskit native platform package horizon`** builds and validates a deterministic offline HTML5/WebGL/Wasm `.zip` archive for MHCP hackathon submissions: rewrites root-relative asset references in `index.html` to `./...`, omits `.br`/`.gz` server sidecars, rejects external CDN/network URLs and missing relative assets, and enforces the configurable `--max-mb` size cap (default 35 MiB).

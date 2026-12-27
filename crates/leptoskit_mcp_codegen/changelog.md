# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.5.3](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.3) (2026-12-27)

### Changed

- **No package-specific changes were recorded; `leptoskit_mcp_codegen` was updated to 0.5.3 as part of group `release`.**

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-26)

### Changed

- **No package-specific changes were recorded; `leptoskit_mcp_codegen` was updated to 0.5.2 as part of group `release`.**

## [0.5.1](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.1) (2026-12-14)

### Changed

- **No package-specific changes were recorded; `leptoskit_mcp_codegen` was updated to 0.5.1 as part of group `release`.**

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-12)

### Features

- **Add MCP provider plugin codegen and CLI commands.** Add `leptoskit_mcp_codegen` and app-facing `leptoskit mcp` CLI commands (`enable`, `spec`, `list`, `doctor`, `plugin generate [--check]`, `plugin list`, `install`, and `call`) with extensible `ProviderPlugin` / `ProviderRegistry` support, `[mcp.plugins.custom.<id>]` template/command hooks, deterministic `.mcpb` Desktop Extension bundles, `TOOLS.md` review tables for Meta Muse, Official MCP Registry `server.json`, marketplace indexes, and safe local JSON config installation. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1373](https://github.com/leptoskit/leptoskit/pull/1373)
- **Add MCP app-author guide and mcp_budget reference example.** Add the public MCP guide (`docs/src/guide/43-mcp.md`) and end-to-end reference example (`examples/mcp_budget`) demonstrating hierarchical access levels, single-source guides, stateless MRTR confirmations, MCP Tasks, MCP Apps, opt-in Events, builder-style connection and downgradeable consent UI, and zero-drift generated multi-provider plugin bundles. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1382](https://github.com/leptoskit/leptoskit/pull/1382)

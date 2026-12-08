# `leptoskit_mcp_codegen`

<!-- {=crateBadges|replace:"CRATE_NAME":"leptoskit_mcp_codegen"} -->

<p align="center">
  <a href="https://crates.io/crates/leptoskit_mcp_codegen"><img alt="crates.io" src="https://img.shields.io/crates/v/leptoskit_mcp_codegen.svg"></a>
  <a href="https://docs.rs/leptoskit_mcp_codegen"><img alt="docs.rs" src="https://docs.rs/leptoskit_mcp_codegen/badge.svg"></a>
  <a href="https://github.com/leptoskit/leptoskit/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/leptoskit/leptoskit/actions/workflows/ci.yml/badge.svg"></a>
  <a href="https://github.com/leptoskit/leptoskit/blob/main/Cargo.toml"><img alt="MSRV" src="https://img.shields.io/badge/MSRV-1.95.0-blue.svg"></a>
  <a href="https://opensource.org/license/unlicense"><img alt="License: Unlicense" src="https://img.shields.io/badge/license-Unlicense-blue.svg"></a>
</p>

<!-- {/crateBadges} -->

<!-- {=mcpCodegenSummary} -->

Extensible AI provider plugin, marketplace, `.mcpb` desktop bundle, and local config installer code generator driven from `leptoskit_mcp::McpManifest`. Ships 10 built-in providers (Claude, Claude Desktop, `ChatGPT`, Gemini, Grok, Meta Muse, Cursor, VS Code, Official MCP Registry, and generic README) plus custom TOML/Rust providers and CI drift checking (`check_generated`).

<!-- {/mcpCodegenSummary} -->

## Built-in providers

| Provider ID      | Generated outputs                                                                                                                         |
| ---------------- | ----------------------------------------------------------------------------------------------------------------------------------------- |
| `claude`         | `.claude-plugin/plugin.json`, `.mcp.json`, `skills/<guide>/SKILL.md`, `commands/<prompt>.md`, repo-root `.claude-plugin/marketplace.json` |
| `claude-desktop` | Deterministic `<app>.mcpb` ZIP bundle containing `manifest.json` and `README.md`                                                          |
| `chatgpt`        | Portable `plugin.json` (`agent-plugins.org`), `mcp.json`, repo-root `.agents/plugins/marketplace.json`                                    |
| `gemini`         | `gemini-extension.json`, `GEMINI.md`                                                                                                      |
| `grok`           | `.grok-plugin/plugin.json`, repo-root `.grok-plugin/marketplace.json`                                                                     |
| `muse`           | `TOOLS.md` with access levels and Meta Muse review classes (`read`, `write`, `sensitive write`)                                           |
| `cursor`         | `.cursor-plugin/plugin.json`, `.cursor/mcp.json`, and `cursor://` install deeplinks                                                       |
| `vscode`         | `.vscode/mcp.json` and `vscode:mcp/install` deeplinks                                                                                     |
| `registry`       | Official MCP Registry `server.json` (`2025-12-11` schema)                                                                                 |
| `generic`        | Unified `README.md` covering every provider and PAT usage                                                                                 |

## Extending with custom providers

1. **In `leptoskit.toml`**: declare `[mcp.plugins.custom.<id>]` with either declarative `options`, a `template` file, or an external `command` that reads the spec JSON on stdin and emits generated files as JSON on stdout.
2. **In Rust**: implement [`ProviderPlugin`] and register it with [`ProviderRegistry::register`].

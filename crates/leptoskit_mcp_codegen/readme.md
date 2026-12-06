# `leptoskit_mcp_codegen`

Extensible AI provider plugin, marketplace, `.mcpb` desktop bundle, and local client configuration generator driven by a compiled [`leptoskit_mcp::McpManifest`].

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

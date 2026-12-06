# MCP Budget — AI & MCP Integration

Envelope budgeting app with hierarchical AI access levels, confirmations, tasks, interactive cards, and portable multi-provider plugins.

- **MCP Endpoint:** `https://budget.example.com/mcp`
- **Protocol:** `2026-07-28` (plus backward-compatible stateless HTTP)
- **Authentication:** `none`
- **Tools Published:** 4

## Quick Connect

### Claude Code

```bash
claude mcp add --transport http mcp-budget https://budget.example.com/mcp
```

### Claude Desktop

Double-click `mcp-budget.mcpb` in this directory, or add `https://budget.example.com/mcp` under **Settings -> Connectors -> Add custom connector**.

### ChatGPT & OpenAI Codex

Add `https://budget.example.com/mcp` under **ChatGPT -> Settings -> Apps & Connectors**, or point Codex at this plugin directory (`plugin.json` / `mcp.json`).

### Google Gemini & Gemini CLI

Install this directory as a Gemini CLI extension (`gemini-extension.json` + `GEMINI.md`) or run `leptoskit mcp install gemini`.

### Grok, Grok Bot & xAI API

Add `https://budget.example.com/mcp` via `.grok-plugin/plugin.json` or attach it as a remote `mcp` tool in the xAI Responses API.

### Meta Muse & Muse Code

Run `leptoskit mcp install muse` (merges into `~/.config/muse/settings.json`). See [`TOOLS.md`](./TOOLS.md) for every tool's access level and review class.

### Cursor

- One-click link: `cursor://anysphere.cursor-mcp/mcp/install?name=mcp-budget&config=eyJ1cmwiOiJodHRwczovL2J1ZGdldC5leGFtcGxlLmNvbS9tY3AifQ%3D%3D`
- Or run `leptoskit mcp install cursor`

### VS Code

- One-click link: `vscode:mcp/install?%7B%22name%22%3A%22mcp-budget%22%2C%22type%22%3A%22http%22%2C%22url%22%3A%22https%3A%2F%2Fbudget.example.com%2Fmcp%22%7D`
- Or copy `.vscode/mcp.json` into your workspace.

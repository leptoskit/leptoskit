# Tracking the MCP specification and `rmcp`

LeptosKit owns its Model Context Protocol wire layer inside `leptoskit_mcp` (zero `unsafe`, direct integration with `leptoskit_rpc`, `leptoskit_idp`, `leptoskit_auth`, and `leptoskit_agent_ui`) instead of wrapping an external server runtime. Owning the wire layer only stays safe if we track the upstream specification and the official Rust SDK (`modelcontextprotocol/rust-sdk`, crate `rmcp`) continuously so we never drift behind protocol versions, SEPs, or client quirks.

## Current baseline

| Upstream source                                     | Pinned reference                                                                                    | Audited date |
| --------------------------------------------------- | --------------------------------------------------------------------------------------------------- | ------------ |
| MCP Specification                                   | `2026-07-28` (plus stateless legacy compat: `2025-11-25`, `2025-06-18`, `2025-03-26`, `2024-11-05`) | 2026-12-06   |
| Official Rust SDK (`modelcontextprotocol/rust-sdk`) | `rmcp-v3.12.1`                                                                                      | 2026-12-06   |
| MCP Apps extension (`io.modelcontextprotocol/ui`)   | SEP-1865 (`text/html;profile=mcp-app`, `ui://`)                                                     | 2026-12-06   |
| MCP Registry schema                                 | `https://static.modelcontextprotocol.io/schemas/2025-12-11/server.schema.json`                      | 2026-12-06   |
| Portable Agent Plugins spec                         | `https://agent-plugins.org/schemas/1.0.0/plugin.json`                                               | 2026-12-06   |

Whenever you update our MCP wire types, OAuth integration, or provider plugin codegen, update the pinned reference and audit date above in the same pull request.

## How to check for upstream drift

Before implementing new MCP features or before cutting a release that touches `leptoskit_mcp*`, `leptoskit_idp`, or `leptoskit_config/src/mcp.rs`, run:

```bash
# Latest rmcp releases and model diffs since our baseline
gh release list --repo modelcontextprotocol/rust-sdk --limit 10
gh api repos/modelcontextprotocol/rust-sdk/compare/rmcp-v3.12.1...main \
  --jq '.files[] | select(.filename | startswith("crates/rmcp/src/model/")) | "\(.status)\t\(.filename)"'

# Latest MCP specification revisions and SEPs
gh release list --repo modelcontextprotocol/modelcontextprotocol --limit 10
gh pr list --repo modelcontextprotocol/modelcontextprotocol --state merged --limit 20
```

## `rmcp` model parity checklist

Compare our wire types in `leptoskit_mcp` against these canonical files in `modelcontextprotocol/rust-sdk`:

| `rmcp` source file                      | What to check for drift                                                                                                                                                                                                                                                                                        |
| --------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `crates/rmcp/src/model/tool.rs`         | `Tool`, `ToolAnnotations` (`readOnlyHint`, `destructiveHint`, `idempotentHint`, `openWorldHint`, `title`), `CallToolRequestParams`, `CallToolResult`, `CallToolResponse` (`resultType`: `complete` / `input_required` / `task`), `securitySchemes`, `outputSchema`, `structuredContent`, `icons`, `execution`. |
| `crates/rmcp/src/model/capabilities.rs` | `ServerCapabilities`, `ClientCapabilities`, `ToolsCapability`, `ResourcesCapability`, `PromptsCapability`, `ExtensionCapabilities` (`extensions` map), `TasksCapability`, `SkillsCapability`.                                                                                                                  |
| `crates/rmcp/src/model/mrtr.rs`         | Multi-round-trip (MRTR) stateless request/response continuation (`input_required`, continuation token, elicitation / confirmation payload shapes).                                                                                                                                                             |
| `crates/rmcp/src/model/task.rs`         | `io.modelcontextprotocol/tasks` (SEP-2663): `Task`, `TaskStatus`, `TaskPayload`, `DetailedTask`, `tasks/get`, `tasks/result`, `tasks/list`, `tasks/cancel`, `ttl`, `pollInterval`.                                                                                                                             |
| `crates/rmcp/src/model/skill.rs`        | `io.modelcontextprotocol/skills` (SEP-2640): `SkillsCapability`, `SkillResource`, `sha256:` content digest verification.                                                                                                                                                                                       |
| `crates/rmcp/src/model/meta.rs`         | `_meta` conventions, `io.modelcontextprotocol/protocolVersion`, W3C `traceparent` / `tracestate` / `baggage` (SEP-414), `progressToken`, `mcp/www_authenticate`.                                                                                                                                               |
| `crates/rmcp/src/model/extension.rs`    | Extension capability negotiation, required vs optional extensions, unknown extension handling.                                                                                                                                                                                                                 |

## Core wire invariants we must preserve

1. **Stateless `2026-07-28` transport (SEP-2207):**
   - Protocol version is negotiated per request via `MCP-Protocol-Version` header and/or `params._meta["io.modelcontextprotocol/protocolVersion"]`.
   - Unsupported protocol version returns HTTP `400` with JSON-RPC error `-32022` and `data: { "supported": [...], "requested": "..." }`.
   - Header/body mismatches on `Mcp-Method`, `Mcp-Name`, or `Mcp-Param-*` return HTTP `400` with JSON-RPC error `-32020`.
   - `tools/call` responses include `"resultType": "complete"` (or `"input_required"` / `"task"` when using MRTR or Tasks).
   - Legacy versions (`2025-11-25`, `2025-06-18`, `2025-03-26`, `2024-11-05`) continue to work via stateless `initialize` and `202 Accepted` on notifications.
2. **Error codes:**
   - Standard JSON-RPC: `-32700` parse error, `-32600` invalid request, `-32601` method not found, `-32602` invalid params, `-32603` internal error.
   - MCP-specific: `-32002` resource not found (`data: { "uri": "..." }`), `-32020` header/body mismatch, `-32022` unsupported protocol version.
   - Arguments a tool cannot use are a tool error (`isError: true`), not `-32602`, so the agent can read and correct them (SEP-1303). `-32602` stays for a malformed `tools/call` and an unknown tool.
3. **OAuth 2.1 + in-band step-up challenges:**
   - Unauthenticated `/mcp` returns HTTP `401` with RFC 9728 `WWW-Authenticate: Bearer resource_metadata="https://<host>/.well-known/oauth-protected-resource<path>"`.
   - Insufficient scope on `tools/call` returns an in-band tool error (`isError: true`) with an actionable message and `_meta["mcp/www_authenticate"]` array containing RFC 9728 `Bearer error="insufficient_scope", scope="...", resource_metadata="..."`.
   - Per-tool `securitySchemes` lists `[{ "type": "oauth2", "scopes": [...] }]` for protected tools and `[{ "type": "noauth" }]` for unauthenticated tools.

## Vendor OAuth & plugin quirks ledger

Verify these whenever adding or updating a provider in `leptoskit_idp` or `leptoskit_mcp_codegen`:

| Provider / client                 | Specific quirk to keep working                                                                                                                                                                                                                                                                             |
| --------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **Google Gemini Connected Apps**  | Registers via DCR with `client_secret_post` (confidential) and redirects to `https://oauth-redirect*.googleusercontent.com/...`. Requires **non-rotating** refresh tokens ("Persistent Linking"). All public clients and CIMD clients must still rotate refresh tokens on every use with reuse revocation. |
| **ChatGPT / Codex / Dots**        | Uses CIMD (`https://chatgpt.com/oauth/client.json`), requires RFC 9207 `iss` on every auth redirect, reads per-tool `securitySchemes`, handles `_meta["mcp/www_authenticate"]`, and verifies domain ownership via `/.well-known/openai-apps-challenge`.                                                    |
| **Claude (Web / Desktop / Code)** | Supports CIMD and DCR, starts on HTTP `401` `resource_metadata`, uses `https://claude.ai/api/mcp/auth_callback` and loopback on any port. Claude Code plugins use `.claude-plugin/plugin.json` + `.mcp.json` (`"type": "http"`); Claude Desktop uses `.mcpb`.                                              |
| **Gemini CLI**                    | Uses `gemini-extension.json` (`"httpUrl"` and `"contextFileName": "GEMINI.md"`) alongside `GEMINI.md` and `skills/*/SKILL.md`.                                                                                                                                                                             |
| **Grok / Grok Bot / xAI API**     | Supports OAuth custom connectors on `grok.com` and bearer/PAT tokens via xAI remote MCP tools; plugin metadata lives in `.grok-plugin/plugin.json`.                                                                                                                                                        |
| **Meta Muse / Muse Code**         | Requires clear tool classification (`read`, `write`, `sensitive write`) in generated `TOOLS.md` and supports OAuth or scoped PATs with a read-only access level.                                                                                                                                           |
| **Cursor / VS Code / Windsurf**   | Uses desktop redirect URL schemes (`cursor://`, `vscode://`, `vscode-insiders://`, `windsurf://`) in addition to loopback; arbitrary unallowlisted schemes (`intent:`, `ms-settings:`, `javascript:`, etc.) must always be rejected at registration, CIMD fetch, and `/oauth/authorize`.                   |
| **Portable Agent Plugins**        | Unified `integrations/<app>/` layout also emits `plugin.json` + `mcp.json` (`"type": "streamable-http"`, schema `agent-plugins.org/schemas/1.0.0`) and repo-root `.agents/plugins/marketplace.json`.                                                                                                       |

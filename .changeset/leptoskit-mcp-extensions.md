---
"leptoskit_mcp": minor
"leptoskit_mcp_macros": minor
---

# Add MCP MRTR confirmations, Tasks, Apps, and Events

Add MCP `2026-07-28` interactive and asynchronous extensions to `leptoskit_mcp`:

- Stateless HMAC-SHA256-sealed Multi-Round-Trip (MRTR) confirmations (`confirm = "..."`, `ToolCx::confirm`) and structured form elicitations (`ToolCx::elicit`) with cross-replica verification and legacy fallback.
- MCP Tasks (`io.modelcontextprotocol/tasks`, SEP-2663) with extensible `TaskBackend`, `InMemoryTaskBackend`, abort-on-cancel, and strict per-caller tenant isolation.
- MCP Apps (`io.modelcontextprotocol/ui`, SEP-1865) via `#[mcp::app]` and `McpApp::sandboxed_widget` (`text/html;profile=mcp-app`, CSP metadata, `hostContext` CSS variables, `postMessage` bridge, and non-UI fallback).
- Opt-in MCP Events (`[mcp].events = true`) with `#[mcp::event]`, `EventHub`, Standard Webhooks HMAC-SHA256 signing/verification, `subscriptions/*` RPCs, and authenticated caller-scoped SSE (`GET <path>/events`).

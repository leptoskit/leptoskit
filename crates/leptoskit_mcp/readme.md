# leptoskit_mcp

<!-- {=crateBadges|replace:"CRATE_NAME":"leptoskit_mcp"} -->

<p align="center">
  <a href="https://crates.io/crates/leptoskit_mcp"><img alt="crates.io" src="https://img.shields.io/crates/v/leptoskit_mcp.svg"></a>
  <a href="https://docs.rs/leptoskit_mcp"><img alt="docs.rs" src="https://docs.rs/leptoskit_mcp/badge.svg"></a>
  <a href="https://github.com/leptoskit/leptoskit/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/leptoskit/leptoskit/actions/workflows/ci.yml/badge.svg"></a>
  <a href="https://github.com/leptoskit/leptoskit/blob/main/Cargo.toml"><img alt="MSRV" src="https://img.shields.io/badge/MSRV-1.95.0-blue.svg"></a>
  <a href="https://opensource.org/license/unlicense"><img alt="License: Unlicense" src="https://img.shields.io/badge/license-Unlicense-blue.svg"></a>
</p>

<!-- {/crateBadges} -->

<!-- {=mcpSummary} -->

First-class Model Context Protocol (MCP) server framework for leptoskit apps. Implements MCP `2026-07-28` plus stateless legacy protocol compatibility over Streamable HTTP and stdio, with cumulative `mcp::levels!`, single-source `Guide` instructions, stateless MRTR confirmations, MCP Tasks, sandboxed `ui://` MCP Apps, opt-in Events, OAuth 2.1 via `leptoskit_idp`, and scoped Personal Access Tokens.

<!-- {/mcpSummary} -->

First-class Model Context Protocol (MCP) support for LeptosKit apps: turn your existing `#[api]` / `#[rpc::*]` operations, `leptoskit_idp` OAuth 2.1 provider, and database row-level security into a hardened MCP server reachable from Claude, ChatGPT, Gemini, Grok, Meta Muse, Cursor, VS Code, and custom agents.

## What it provides

- **Owned MCP `2026-07-28` + stateless legacy compat (`2025-11-25`, `2025-06-18`, `2025-03-26`, `2024-11-05`)**: zero-`unsafe` wire model aligned with `modelcontextprotocol/rust-sdk` (`rmcp-v3.12.1`), including `server/discover`, `resultType: "complete"`, `Mcp-Method`/`Mcp-Name` header validation (`-32020`), version negotiation (`-32022`), per-tool `securitySchemes`, in-band `_meta["mcp/www_authenticate"]` step-up challenges, W3C `traceparent`/`tracestate`/`baggage`, and `io.modelcontextprotocol/skills` (`sha256:` digests).
- **Ergonomic exposure over existing RPCs and standalone handlers**: stack `#[mcp::tool]` above `#[api]` / `#[rpc::query|mutation|action|job]` or write standalone `#[mcp::tool]`, `#[mcp::resource]`, and `#[mcp::prompt]` functions, plus runtime registration traits for dynamic/extensible tools.
- **Hierarchical access levels (`mcp::levels!`)**: declare cumulative access tiers (such as `Read` -> `Propose` -> `Write`) with a safer consent `#[default_cap = ...]` that also implements `leptoskit_rpc::Scopes`.
- **Single-source-of-truth `mcp::Guide`**: author domain rules once and publish them as level-aware server instructions, an MCP prompt, an MCP resource, an `io.modelcontextprotocol/skills` manifest, and generated plugin docs.
- **Dual authentication**: OAuth 2.1 via `leptoskit_idp` plus first-class scoped Personal Access Tokens (`pat_...`, SHA-256 hashed in the `mcp` schema pack) with instant revocation and isolated per-grant caller identity.
- **Interactive and async MCP `2026-07-28` extensions**: stateless HMAC-SHA256-sealed MRTR confirmations (`confirm = "..."`, `ToolCx::confirm`) and structured form elicitations (`ToolCx::elicit`), MCP Tasks (`io.modelcontextprotocol/tasks`, SEP-2663) with extensible `TaskBackend` and per-caller isolation, MCP Apps (`io.modelcontextprotocol/ui`, SEP-1865) via `#[mcp::app]` and `McpApp::sandboxed_widget`, and opt-in MCP Events (`#[mcp::event]`, Standard Webhooks signing, caller-scoped `GET <path>/events` SSE).
- **Hardened by default**: explicit opt-in exposure (`expose = "annotated"`), pre-auth `1 MiB` body cap (`413`), strict browser `Origin` allowlist (`403`), per-caller rate limiting (`429`), secret-free `AuditSink`, and both Axum Streamable HTTP and `stdio` transports.

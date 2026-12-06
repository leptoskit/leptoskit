# leptoskit_mcp

First-class Model Context Protocol (MCP) support for LeptosKit apps: turn your existing `#[api]` / `#[rpc::*]` operations, `leptoskit_idp` OAuth 2.1 provider, and database row-level security into a hardened MCP server reachable from Claude, ChatGPT, Gemini, Grok, Meta Muse, Cursor, VS Code, and custom agents.

## What it provides

- **Owned MCP `2026-07-28` + stateless legacy compat (`2025-11-25`, `2025-06-18`, `2025-03-26`, `2024-11-05`)**: zero-`unsafe` wire model aligned with `modelcontextprotocol/rust-sdk` (`rmcp-v3.12.1`), including `server/discover`, `resultType: "complete"`, `Mcp-Method`/`Mcp-Name` header validation (`-32020`), version negotiation (`-32022`), per-tool `securitySchemes`, in-band `_meta["mcp/www_authenticate"]` step-up challenges, W3C `traceparent`/`tracestate`/`baggage`, and `io.modelcontextprotocol/skills` (`sha256:` digests).
- **Ergonomic exposure over existing RPCs and standalone handlers**: stack `#[mcp::tool]` above `#[api]` / `#[rpc::query|mutation|action|job]` or write standalone `#[mcp::tool]`, `#[mcp::resource]`, and `#[mcp::prompt]` functions, plus runtime registration traits for dynamic/extensible tools.
- **Hierarchical access levels (`mcp::levels!`)**: declare cumulative access tiers (such as `Read` -> `Propose` -> `Write`) with a safer consent `#[default_cap = ...]` that also implements `leptoskit_rpc::Scopes`.
- **Single-source-of-truth `mcp::Guide`**: author domain rules once and publish them as level-aware server instructions, an MCP prompt, an MCP resource, an `io.modelcontextprotocol/skills` manifest, and generated plugin docs.
- **Dual authentication**: OAuth 2.1 via `leptoskit_idp` plus first-class scoped Personal Access Tokens (`pat_...`, SHA-256 hashed in the `mcp` schema pack) with instant revocation and isolated per-grant caller identity.
- **Hardened by default**: explicit opt-in exposure (`expose = "annotated"`), pre-auth `1 MiB` body cap (`413`), strict browser `Origin` allowlist (`403`), per-caller rate limiting (`429`), secret-free `AuditSink`, and both Axum Streamable HTTP and `stdio` transports.

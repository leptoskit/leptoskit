---
"leptoskit": minor
"leptoskit_idp": patch
"leptoskit_mcp": minor
"leptoskit_mcp_macros": minor
---

# Add leptoskit_mcp server, macros, levels, and PATs

Adds first-class Model Context Protocol (MCP) support behind the `leptoskit/mcp` feature:

- **Owned MCP `2026-07-28` + stateless legacy protocol layer**: Zero-`unsafe` wire model aligned with `modelcontextprotocol/rust-sdk` (`rmcp-v3.12.1`) supporting `server/discover`, `resultType: "complete"`, `Mcp-Method`/`Mcp-Name` header validation (`-32020`), version negotiation (`-32022`), legacy stateless `initialize` (`2025-11-25`, `2025-06-18`, `2025-03-26`, `2024-11-05`), per-tool `securitySchemes`, in-band `_meta["mcp/www_authenticate"]` step-up challenges, W3C `traceparent`/`tracestate`/`baggage`, and `io.modelcontextprotocol/skills` (SEP-2640) with `sha256:` digests.
- **Ergonomic macros & dynamic registration**: `#[mcp::tool]` (both as a decorator above `#[api]` / `#[rpc::*]` operations and for standalone async functions), `#[mcp::hidden]`, `#[mcp::resource]` (static & `{param}` URI templates), `#[mcp::prompt]`, plus programmatic `DynamicTool`, `DynamicResource`, `DynamicPrompt`, and `BearerVerifier` traits.
- **Hierarchical access levels (`mcp::levels!`)**: Cumulative access tiers with optional consent `#[default_cap = ...]` that automatically implement `leptoskit_rpc::Scopes`.
- **Single-source-of-truth `mcp::Guide`**: Publishes one rule set as level-aware server instructions (with built-in prompt-injection guard), an MCP prompt, an MCP resource, and a SEP-2640 skill manifest.
- **Dual authentication & hardening**: Integrates `leptoskit_idp` OAuth 2.1 alongside the new `mcp` database schema pack for scoped SHA-256 Personal Access Tokens (`pat_...`, `/mcp-tokens` management endpoints, and `Server::layer()` for dual OAuth + PAT composition with `IdpLayer`), pre-auth `1 MiB` body caps (`413`), strict browser `Origin` allowlists (`403`), per-caller rate limiting (`429`), secret-free `AuditSink`, `/.well-known/openai-apps-challenge`, `/.well-known/mcp-connect.json`, `stdio` transport, `spec::export_if_requested`, and `testing::TestClient`.

# leptoskit_mcp_macros

Procedural macros behind `leptoskit_mcp`:

- `#[mcp::tool]` — exposes an existing `#[api]` / `#[rpc::*]` operation or a standalone `async fn` as an MCP tool with automatic JSON Schema, annotations, and scope metadata;
- `#[mcp::hidden]` — opts an `#[api]` operation out of automatic MCP exposure (`expose = "scoped"` or `"public"`);
- `#[mcp::resource]` — registers a static URI resource or `{param}` URI template;
- `#[mcp::prompt]` — registers an MCP prompt with typed arguments.

Use these attributes through `leptoskit_mcp` (or `leptoskit::mcp`).

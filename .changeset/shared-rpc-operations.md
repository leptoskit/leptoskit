---
"leptoskit_auth": patch
"leptoskit_mcp": minor
"leptoskit_mcp_macros": patch
"leptoskit_rpc": minor
"leptoskit_rpc_codegen": minor
"leptoskit_rpc_macros": minor
---

# Share scoped RPC operations with app commands and MCP

Use `#[api(agent, scope = "notes:read", group = "notes", verb = "list")]` to publish a command description and an MCP tool from one Rust operation. `ApiSpec::app_cli_operations()` selects explicit commands and rejects ambiguous or unsafe exports. Shared operations require verified scopes on the server. Writes with confirmation require a verified MCP approval and stay out of app command exports.

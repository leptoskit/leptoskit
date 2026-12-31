---
"leptoskit_mcp": minor
---

# MCP tools check their arguments, and `server` builds less

**Arguments are checked before a `DynamicTool` runs.** Its handler used to get whatever the agent sent, whatever its input schema said. Now the types, required and additional properties, `enum` and `const` values, numeric ranges, and lengths are checked first, before anyone is asked to confirm the call. `pattern`, `format`, `anyOf`, and other keywords are still for the handler to check.

**Agents can read what was wrong.** Arguments a tool can't use now come back as a tool error, such as ``Invalid arguments: `amount` must be of type number, not string.``, as the MCP specification asks since `2025-11-25` ([SEP-1303](https://modelcontextprotocol.io/seps/1303-input-validation-errors-as-tool-execution-errors)). This also covers `#[mcp::tool]` functions and handlers that return `McpError::InvalidParams`, which used to answer with JSON-RPC error `-32602`. That code remains for a malformed `tools/call` and an unknown tool.

**The `server` feature no longer builds the identity provider.** An MCP server with `auth = "bearer"` or `"none"` and no database leaves out `leptoskit_idp` and the HTTP and TLS clients behind it: 174 crates instead of 237. They build with `sqlite` or `postgres`, which are the features that use them. `Caller::rpc_identity` needs one of the two as well.

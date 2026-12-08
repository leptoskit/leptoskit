---
"leptoskit_mcp": patch
---

# Match the 2026-07-28 MCP result shape

Clients that speak MCP `2026-07-28` now get the fields the specification requires:

- `server/discover` lists `supportedVersions` (was `supportedProtocolVersions`) and names the server under `_meta["io.modelcontextprotocol/serverInfo"]` instead of a top-level `serverInfo`.
- Every result carries `resultType` (`"complete"` unless a tool asked for input or started a task) and the server's identity in `_meta`.
- `server/discover`, `tools/list`, `prompts/list`, `resources/list`, `resources/read` and `resources/templates/list` always carry `cacheScope` and `ttlMs`. Without a lifetime set on the resource, `ttlMs` is `0`, so clients refetch.
- Reading an unknown resource answers `-32602` (invalid params) instead of `-32002`.

Clients on `2025-*` and `2024-11-05` see the same replies as before.

---
"leptoskit_cli": patch
---

# `leptoskit mcp http` requires a bearer token

`leptoskit mcp http` now answers only requests that carry the bearer token it generated on its first start, compared in constant time before any tool runs. The token is kept as a `0o600` file inside a `0o700` directory under your configuration directory, and the server prints its path and the token once when it is generated, so anything that can merely reach the port — another user on the machine, a sandboxed process, a network peer on a non-loopback `--address` — can no longer run the tools, including the LeptosKit Cloud tools, with your credentials. Put the token in your MCP client's configuration as a header: `"headers": { "Authorization": "Bearer <token>" }` on the `leptoskit` HTTP entry (or add `-H 'authorization: Bearer <token>'` to direct `curl` calls). Unauthenticated requests get `401`.

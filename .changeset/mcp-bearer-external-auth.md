---
"leptoskit_mcp": minor
---

# Verify MCP tokens with another service

A server whose tokens come from another authorization server (`auth = "bearer"`) can now pass what its `BearerVerifier` learned to the handlers that serve the call:

- `Caller::with_extension` and `Caller::extension::<T>()` keep typed values next to the caller, such as the upstream user id or the bearer a tool forwards to the service that owns the data. They never appear in `Debug` output, audit records, or equality checks.
- A refused token now gets `WWW-Authenticate: Bearer error="invalid_token", …` (RFC 6750), so clients refresh it or sign in again, while a missing token keeps the plain challenge.
- A verifier that fails with anything other than `McpError::Unauthorized`, such as an unreachable authorization server, answers `503` with `Retry-After: 5` instead of `401`, so clients keep a token that may still be good.
- `ServerBuilder::resource_metadata_url` points `401` challenges and step-up errors at protected resource metadata that another service publishes.
- `McpAuthMode`, `McpExpose` and `McpScopeVisibility` are re-exported from `leptoskit_mcp`, so a server built in code needs no direct `leptoskit_config` dependency.

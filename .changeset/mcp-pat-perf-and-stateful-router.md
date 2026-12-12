---
"leptoskit_mcp": minor
---

# Debounce PAT writes, custom prefix, and router_for<S>

`PatService::verify` now debounces `personal_access_tokens.last_used_at` updates to at most once per minute (`LAST_USED_PRECISION`), matching `leptoskit_auth::sessions::SEEN_PRECISION` and eliminating a database write on every read-only MCP call.

`PatService` now supports configurable token prefixes via `PatService::with_prefix`, `PatService::prefix`, and `ServerBuilder::pat_prefix`, with `McpLayer` and `resolve_caller` matching the configured prefix instead of hardcoding `pat_`.

`Server::router_for<S>()` returns an `axum::Router<S>` (matching `leptoskit_idp::Idp::router<S>`) so MCP routes merge directly into routers with custom application state while keeping `Server::router() -> Router` backwards-compatible.

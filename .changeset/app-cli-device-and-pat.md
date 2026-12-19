---
"leptoskit_mcp": minor
"leptoskit_rpc_codegen": minor
---

# Sign in to generated app CLIs with a device code or a scoped token

Generated CLIs can register a public device client, request additional scopes, keep separate sign-ins per profile and use an app-specific token for automation. App servers can opt into scoped personal access tokens on HTTP RPC routes with `leptoskit_mcp::pat::authorize_rpc`.

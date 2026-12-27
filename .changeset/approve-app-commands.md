---
"leptoskit_auth": patch
"leptoskit_mcp": patch
"leptoskit_rpc": minor
"leptoskit_rpc_codegen": minor
"leptoskit_rpc_macros": minor
---

# Review app commands in a signed-in browser

Shared queries and ordinary writes keep working for the app's own authenticated sessions. Delegated calls still require the declared scopes. Set `cli = true` on a confirmed write and enable `Server::cli_approvals()` to let the grant owner review its exact arguments in a browser. Each approval expires after five minutes and works once.

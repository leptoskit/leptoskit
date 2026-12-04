---
"leptoskit_idp": minor
---

# An MCP server is protected by naming it

A resource on the app's own site, such as `[auth.idp] resources = ["/mcp"]`, is now guarded by `Idp::layer`. Every path under it takes only an access token for that resource, and the handler runs as the person who consented, with the `AccessToken` in the request's extensions. Anything else is refused with `401` and `WWW-Authenticate: Bearer resource_metadata="…"`.

The layer serves each server's protected resource metadata (RFC 9728) at `/.well-known/oauth-protected-resource` and the server's path. The metadata names the provider as the authorization server and lists the app's scopes, which is how an MCP client finds where to sign in. `Idp::protected_resource_metadata` writes the document for a server on another origin to serve itself. The API's own refusals now name its metadata too. A resource on the app's site must have a path, since the site's root would take in its sign-in pages.

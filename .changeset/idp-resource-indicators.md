---
"leptoskit_idp": minor
"leptoskit_config": minor
"leptoskit_cloud": patch
---

# Tokens for one server, and OAuth metadata for MCP

Sign in with your app now speaks the two standards MCP clients look for first.

- `/.well-known/oauth-authorization-server` (RFC 8414) serves the discovery document beside `/.well-known/openid-configuration`, and the document lists the servers its tokens are for as `protected_resources` (RFC 9728 §4).
- An app may name the server it wants a token for, such as an MCP server, as the `resource` (RFC 8707) at `/oauth/authorize`, `/oauth/par`, `/oauth/device_authorization`, or, acting as itself, `/oauth/token`. The access token's `aud` is then that server, and the code, device code or refresh token keeps it, so it can't be traded for another server's tokens. A server the provider doesn't know is refused with `invalid_target`.

Register the servers with `IdpBuilder::resource` or `[auth.idp] resources`, as a path on the issuer's origin such as `/mcp` or as an `https` URL. `Idp::verify_access_token_for` checks a token for one of them; `verify_access_token` and `#[api]` functions still take only tokens for the provider's audience, while `userinfo` and introspection read any, and introspection reports the token's own `aud`. `AccessToken` gains `audience`, `TokenRequest` and `AuthorizeRequest` gain `resource`, and `Idp::authorize_device` takes the resource as a third argument.

The `idp` tables `authorizations`, `device_codes` and `families` gain a `resource` column, so apps with the `idp` pack need a migration. LeptosKit Cloud's are included.

---
"leptoskit_auth": minor
"leptoskit_auth_ui": patch
"leptoskit_admin": patch
"leptoskit_cloud": patch
---

# Organizations sign their people in with their own SSO

With `oauth` and `organizations`, an organization can have its people sign in at their company's identity provider, such as Okta, Entra ID, or Google Workspace, over OpenID Connect. Someone with the new `sso:manage` permission (owners only, unless the app gives it to another role) registers the app at the provider with the redirect URI that `Auth::organization_sso` (`OrganizationSso`) gives, then saves its issuer, client ID, and secret after a fresh sign-in, with `Auth::save_organization_sso` or `POST /auth/organizations/{id}/sso` (`SaveSsoConnection`). A new issuer or client ID forgets the identities the old one gave. Saving reads the issuer's discovery document and fails with `sso_issuer` when it doesn't check out. Organizations' providers are reached only over `https` at public addresses: never `localhost`, a private or link-local address, or a name that resolves to one. The secret is sealed with the server's keys.

It signs people in only for the domains the organization proved by DNS. `POST /auth/sso/lookup` (`Auth::sso_for_email`, `SsoRoute`) says where someone typing such an address signs in, and the provider flow starts with its provider, `sso-` and the organization's ID, as with any other. The address the provider vouches for must be at one of those domains. The identity joins the account with that address, confirmed, or makes a new one. The person joins the organization with the default role, and the session works in it. The account's own second step is still asked for unless the connection sets `trust_idp_mfa` and the ID token's `amr` says the provider asked for more than one factor. Single sign-on signs people in only; it can't be connected to an account. The client has `organization_sso()`, `save_organization_sso()`, `remove_organization_sso()`, and `sso_lookup()`.

Auth tables gain `sso_connections`, with event kinds for saving and removing one: run `lk db migration create` in apps with their own migrations. LeptosKit Cloud has its migration.

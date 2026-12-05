---
"leptoskit_auth": minor
"leptoskit": minor
"leptoskit_cloud": patch
"leptoskit_auth_ui": patch
"leptoskit_admin": patch
---

# Organizations sync their people over SCIM 2.0

With `leptoskit_auth`'s new `scim` feature (`auth-scim` in `leptoskit`), an organization's identity provider, such as Okta or Entra ID, adds its people, changes them, and turns them off over SCIM 2.0. Someone with `sso:manage` reads `Auth::organization_directory` for the base URL, `/auth/scim/{organization}/v2`, and makes a bearer token with `Auth::create_directory_token` after a fresh sign-in. The token starts with `lkscim_`, is shown once, and replaces the older one at once; `Auth::remove_directory` turns sync off. The routes are `GET` and `DELETE /auth/organizations/{id}/directory` and `POST /auth/organizations/{id}/directory/token`.

The endpoint serves discovery and `Users`: pages with `eq` filters, create, read, `PUT`, `PATCH` (with Entra ID's capitalised ops and string booleans), and `DELETE`. `Groups` lists none and refuses changes with `501`. `Auth::scim` answers a `ScimRequest` for servers on other frameworks. Active users at the organization's DNS-proven domains are joined to the account with the address, or a new one, and join with the default role. Turning a user off disables an account the organization manages and ends its sessions, keeping its role for when it's turned back on; any other account leaves the organization, never its last owner. Two tables, `auth.scim_directories` and `auth.scim_users`, and four event kinds come with it: run the new migration.

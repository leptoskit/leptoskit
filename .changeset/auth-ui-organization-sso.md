---
"leptoskit_auth_ui": minor
"leptoskit_auth": patch
---

# Screens set up an organization's SSO and sign in with it

`OrganizationProfile`'s General page has a "Single sign-on" section for someone with `sso:manage`. It shows the redirect URI to register at the company's identity provider, then takes the provider's name, issuer, client ID, and secret, and whether the provider's own second step counts. A blank secret keeps the saved one. Once it's set up, the section turns it on or off, edits it, or removes it after saying what removing does. Each change asks the person to confirm it's them when their sign-in is old. The section hides itself on a server without single sign-on.

`SignIn` asks where an address signs in before it emails a code. Someone at a domain an organization proved, whose single sign-on is on, is told the organization signs them in with its provider. They get "Continue with" that provider, "Email me a code instead", and "Use a different address". On a server without single sign-on, the lookup's `404` sends the code, and later addresses get one without asking.

The auth client reads a `404` with no error body, from a route the server doesn't have, as `not_found` instead of `server`.

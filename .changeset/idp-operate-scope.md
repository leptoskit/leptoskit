---
"leptoskit_idp": minor
---

# The admin acts on accounts with the `operate` scope

Your own first-party apps may now ask for `operate`, and an access token with it reaches the `/auth/operator/*` routes for the operator it was issued to: search accounts, see one, disable, enable, unlock, reset two-step verification, delete, or sign in as someone. This is how the admin's Users area calls your main site.

- The scope is offered, in discovery and to apps, only while someone can be an operator: a `Roles` hook exists and `[auth] operator_roles` isn't empty.
- Another site's app can't ask for it (`invalid_scope`), and no app gets it acting as itself: operating is something a person does.
- A token without it gets `403` with `WWW-Authenticate: Bearer error="insufficient_scope", scope="operate"`. A changing action still needs the operator's sign-in at the main site to be under five minutes old.
- An app may ask for OpenID Connect's `offline_access` without registering it, and is granted nothing more: every app already gets a refresh token with a person's sign-in. Another leptoskit app that keeps its tokens (`store_tokens`) asks for it, and was refused before.

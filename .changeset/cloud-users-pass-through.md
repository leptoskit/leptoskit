---
"leptoskit_cloud": minor
"leptoskit_idp": minor
---

# Cloud reaches an app's users through its own auth

Each release LeptosKit Cloud makes now sets `LEPTOSKIT_PLATFORM_ISSUER` (the cloud's issuer), `LEPTOSKIT_PLATFORM_AUDIENCE` (the environment's ID) and `LEPTOSKIT_PLATFORM_NAME` ("LeptosKit Cloud"), so an app built with `leptoskit`'s `auth-platform` feature trusts the cloud on its `/auth/operator` routes.

The control plane serves `/api/<organization>/<project>/<environment>/operator/…` (`leptoskit_cloud::users::operator_routes`), which `leptoskit_auth_ui`'s operator screens take as their `.routes(…)`. It passes each call on to the environment's own `/auth/operator` routes with a token it signs for that environment, that one operation and the person, which lasts two minutes and works once. Before that it checks the person's role with four new permissions: `view_users` and `manage_users` for owners, admins and developers, and `manage_production_users` and `delete_users` for owners and admins. A change needs a sign-in or step-up within the last five minutes, and signing in as someone in production needs a reason (`ImpersonationReason`). The audit log keeps each change, by account or organization ID, and nothing the app answers is stored. Its own refusals are `leptoskit_auth` error responses: `not_shipped`, `platform_unavailable`, `app_unavailable`, `reason_required` and `invalid_reason`.

`Idp::sign_jwt` signs claims of the app's own with the provider's current ES256 key, the one its JWKS publishes.

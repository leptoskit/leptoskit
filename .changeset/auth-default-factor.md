---
"leptoskit_auth": minor
"leptoskit_auth_ui": minor
"leptoskit_cloud": patch
---

# The person chooses which second factor comes first

An account with both a passkey and an authenticator app can choose which the second step of signing in, and step-up, ask for first. A passkey comes first until they choose, since it can't be phished. `Auth::set_default_factor`, `POST /auth/mfa/default` and the client's `set_default_factor()` take `Factor::Totp` or `Factor::Passkey`; a factor the account doesn't have, or recovery codes, answer `unavailable_factor`. `MfaStatus::default_factor` says which comes first, and the second step's factors list it first. Accounts gain a nullable `default_factor` column, so apps need a migration.

In `leptoskit_auth_ui`, two-step verification on `Account`'s Security page lists the passkeys beside the authenticator app, marks the first one "Default", and offers "Make default" on the other. `SignIn`, `SecondStep` and "Confirm it's you" start with a passkey on its own when it comes first, with the codes behind "Use another method", and with the code field when the app does.

LeptosKit Cloud's control plane gets the migration.

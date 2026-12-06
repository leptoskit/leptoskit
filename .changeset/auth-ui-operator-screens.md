---
"leptoskit_auth": minor
"leptoskit_auth_ui": minor
"leptoskit": minor
---

# Drop-in Users and User screens for support staff

`leptoskit_auth_ui::operator::Users` lists an app's accounts for its operators: a search by address, part of one, or ID, newest first, 50 at a time, with whether each is disabled or locked and an Open that goes where the app says. `operator::User` shows one account whole (its state, addresses, password, second factors, passkeys, connected accounts, wallets, devices, organizations, and activity naming who made each change) with Disable (asking why and for how long), Enable, Unlock, Sign out everywhere, Reset two-step verification, Sign in as them, and Delete account (once its address is typed). A change the server wants fresh proof for opens "Confirm it's you". Both read `/auth/operator`, or another path that passes it on, through `.routes(…)`.

The client gains `operator_summary()`, `operator_accounts()`, `operator_account()`, `operator_activity()`, `operator_change()` and `operator_impersonate()`, and for organizations `operator_organizations()`, `operator_organization()`, `operator_organization_change()` and `operator_create_setup_link()`, each taking where the routes are first (`OPERATOR_ROUTES` for the site's own).

A row's buttons in every drop-in screen now wrap onto another line when they don't fit on one, rather than run off its edge.

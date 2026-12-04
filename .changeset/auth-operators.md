---
"leptoskit_auth": minor
"leptoskit_auth_ui": patch
"leptoskit_config": minor
"leptoskit_cloud": patch
---

# Operators act on accounts, and can sign in as one

`Auth::operator` gives anyone with one of the new `[auth] operator_roles` (`["admin"]` by default, read through the app's `Roles` hook) an `Operator`, for support staff and the admin's Users area. It searches accounts by part of an address or by ID, shows an account's overview (addresses, factors, passkeys, connected accounts, wallets, devices with places, and recent activity), and disables with a reason and an optional end, enables, unlocks, resets two-step verification, deletes, or signs in as the account. Changes need the operator's step-up, or sign-in, within the last five minutes (`OPERATOR_WINDOW`), never touch an operator's account (`AuthError::OperatorRefused`, `operator_refused`), and record the operator on the audit trail as `events.actor_id`; the owner's activity marks them `by_operator`, and the drop-in Security screen says "By support" beside them.

The same actions are `/auth/operator/*` routes; an access token from `leptoskit_idp` reaches them only with the `operate` scope (`OPERATE_SCOPE`).

Signing in as someone takes a one-time link, good for a minute in the operator's own signed-in browser, and starts an hour-long session (`IMPERSONATION_LIFETIME`) that `GET /auth/session` reports as `impersonated`, that names the operator on every event, and that can't change how the account signs in or delete it.

A disabled account's `disabled_until` lets it in again by itself. Auth tables gain `accounts.disabled_reason`, `accounts.disabled_until`, `sessions.impersonator_id`, and `events.actor_id`, with new event kinds `disabled`, `enabled`, and `impersonated`: run `lk db migration create` in apps with their own migrations. LeptosKit Cloud has its migration.

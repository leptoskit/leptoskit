---
"leptoskit_auth": minor
"leptoskit_config": minor
"leptoskit_cloud": patch
---

# Let people delete their account and see recent activity

People can now delete their own account, as Apple's and Google's app stores require of apps that make accounts. `Auth::delete_own_account`, `POST /auth/account/delete`, and the client's `delete_account()` mutation ask for a step-up when the account has a second factor, or otherwise a sign-in within the last 10 minutes, then delete the account and email its primary address that it's gone. A native app forgets its tokens, and a browser its session cookie.

- `OnDeleteAccount`, added with `AuthBuilder::on_delete_account::<T>()`, runs in the transaction that deletes an account, before it goes, so an app can deal with rows that don't cascade from it, or refuse with `AuthError::delete_refused("…")`, which people see as `delete_refused`. It runs for `Auth::delete_account` too.
- `[auth] account_deletion = false` or `AuthBuilder::account_deletion(false)` turns self-service deletion off; an administrator can still delete accounts. LeptosKit Cloud turns it off until its console can deal with organisations and billing.

People can also see what happened to their account lately: `Auth::activity`, `GET /auth/activity`, and the client's `use_activity()` list sign-ins, failed attempts, new passkeys, changed passwords, connected apps and the rest, newest first, 50 at a time, each with the browser, operating system, IP address, and place (`Activity`). `ActivityQuery { before }` pages back.

The `auth` pack's audit trail now keeps each event's city and country, private like its IP address, and sessions, events, and email addresses gain an index on their account, which deleting an account, the device list, and recent activity all read by. Apps generate a migration with `lk db migration create`; LeptosKit Cloud's migrations are included.

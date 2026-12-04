---
"leptoskit_auth": minor
"leptoskit_cloud": patch
---

# Add, confirm, and manage email addresses

Signed-in people can now add more email addresses, each confirmed with a code sent to it, choose which one gets the account's mail, and remove one. `Auth::emails`, `add_email`, `confirm_email`, `make_email_primary`, and `remove_email` do it on the server, under `GET`/`POST /auth/emails`, `/auth/emails/confirm`, `/auth/emails/primary`, and `/auth/emails/remove`; the client has the `use_emails()` query and the `add_email()`, `confirm_email()`, `make_email_primary()`, and `remove_email()` mutations, the same on every platform. Changes need a recent sign-in or step-up, and the primary address hears about each one.

Confirming an address another account already has offers to merge that account (`EmailConfirmed::Merge`), since whoever receives its mail can sign in to it anyway; where emailed codes don't sign in, it answers `email_in_use`. `EmailRenderer` gains `confirm_email_code`, which renders the built-in email unless you override it.

The `auth` pack's `challenges.purpose` and `events.kind` columns take new values (`add_email`; `email_added`, `email_removed`, `primary_email_changed`), so apps generate a migration with `lk db migration create`. LeptosKit Cloud's migrations are included.

---
"leptoskit_admin": minor
---

# A fresh sign-in at the main site for dangerous actions

The admin dates each session by when its owner last signed in at your site, the ID token's `auth_time`, not by when they came to the admin. Two helpers let an action ask for a fresh sign-in:

- `Admin::signed_in_within(&me, FRESH_SIGN_IN)` says whether someone signed in at your site within the last five minutes.
- `Admin::fresh_sign_in_path(return_to)` is the admin's own `/_leptoskit/admin/sign-in/fresh?return_to=…`, which sends the browser to your site with `prompt=login` and `max_age=300`, refuses an answer without a recent enough `auth_time`, and comes back to `return_to`.

`return_to` must be a page of the admin: a path under `/_leptoskit/admin`, in plain ASCII, without `..`, `//`, or `\`. Anything else gets `None`, and the route answers 400 without starting a sign-in, so it can't send anyone to another site.

The route only starts a sign-in for someone signed in to the admin as an admin, and only from the admin's own pages: a request whose `Sec-Fetch-Site` isn't `same-origin` or `none`, or, without that header, whose `Origin` or `Referer` isn't the admin's, gets 403, so another site can't spend someone's sign-in attempts or replace a sign-in they're in the middle of.

A fresh sign-in is only as strong as how someone signs in at your site: a session your site started with an email code, or with a provider that doesn't send `auth_time`, counts as fresh without proving its owner signed in again. Nothing asks for a fresh sign-in yet; sending to everyone will.

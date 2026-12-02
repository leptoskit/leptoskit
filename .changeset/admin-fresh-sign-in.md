---
"leptoskit_admin": minor
---

# A fresh sign-in at the main site for dangerous actions

The admin dates each session by when its owner last signed in at your site, the ID token's `auth_time`, not by when they came to the admin. Two helpers let an action ask for a fresh sign-in:

- `Admin::signed_in_within(&me, FRESH_SIGN_IN)` says whether someone signed in at your site within the last five minutes.
- `Admin::fresh_sign_in_path(return_to)` is the admin's own `/_leptoskit/admin/sign-in/fresh?return_to=…`, which sends the browser to your site with `prompt=login` and `max_age=300`, refuses an answer without a recent enough `auth_time`, and comes back to `return_to`.

`return_to` must be a page of the admin: a path under `/_leptoskit/admin`, without `..`, `//`, or `\`. Anything else gets `None`, and the route answers 400 without starting a sign-in, so it can't send anyone to another site. Nothing asks for a fresh sign-in yet; sending to everyone will.

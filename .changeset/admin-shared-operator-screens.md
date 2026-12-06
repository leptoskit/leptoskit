---
"leptoskit_admin": minor
"leptoskit_admin_pages": minor
---

# The admin's Users area uses the shared operator screens

The admin's Users pages are now `leptoskit_auth_ui`'s operator screens, the same ones LeptosKit Cloud's console shows for an app it hosts, and the admin gains Organizations pages beside them.

- `/_leptoskit/admin/users`, `/users/{id}`, `/organizations` and `/organizations/{id}` mount `operator::Users`, `User`, `Organizations` and `Organization`. The rail and search have Organizations, and a main site without organizations says how to turn them on.
- The screens call `/_leptoskit/admin/api/operator/*`, which passes each call on to the main site's `/auth/operator/*` with the signed-in admin's own access token. Only an admin may call it, and only for paths of plain segments. A change must come from the admin's own pages and needs a sign-in from the last five minutes. When it's older, or the main site asks for a fresh sign-in, the answer is `reauthenticate`, and the screens' **Sign in again** goes to the main site and back to the page.
- `POST /_leptoskit/admin/api/users/{id}/{action}` is gone, with the pages' server-drawn account model (`model::users::Account`, `UserRow`, `Action`, `ActivityRow`). `model::users::Users` now says which screen and whether the admin can reach the main site.

---
"leptoskit_auth": patch
"leptoskit": patch
---

# Connecting a provider comes back to the same page

`link_provider()` without a `redirect_to` used to come back to `/`, so the drop-in `Account` page, wherever an app mounts it, never saw how connecting GitHub or Google went. A browser now comes back to the page it was on, such as `/account`, which reads the outcome from its address. A `redirect_to` the app gives still wins, and signing in with a provider keeps the server's default.

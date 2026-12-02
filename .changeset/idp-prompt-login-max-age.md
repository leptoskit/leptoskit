---
"leptoskit_idp": minor
---

# prompt=login counts any sign-in since it asked

An authorization request with `prompt=login` sends the person to your sign-in page and back with a five-minute `max_age`, so it doesn't ask forever. That five minutes replaced the app's own `max_age`, so an app that asked for one minute could get back a sign-in up to five minutes old, and a session from two minutes before the request came back satisfied without signing in again. With `max_age=0`, or a second step that took longer than the app's `max_age`, the person was sent round again forever.

The way back now carries `login_after`: the moment the person was asked to sign in again, less a few seconds, sealed with the server's keys and bound to every other parameter of the request. Any sign-in at or after it satisfies the request, however long it took, and one from before never does, whatever the `max_age`. A pushed request keeps it in its row, which lives at least as long. A stale sign-in for a plain `max_age` is asked again the same way. The `max_age` the way back carries is still the app's own when it's shorter than five minutes, and a pushed request's way back repeats it, with `login_after`, for your sign-in page to pass on to the provider it signs in with. `AuthorizeRequest` gains the `login_after` field for it; apps never set it, and `/oauth/par` drops one pushed to it.

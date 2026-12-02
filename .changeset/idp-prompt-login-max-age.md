---
"leptoskit_idp": patch
---

# prompt=login keeps an app's shorter max_age

An authorization request with `prompt=login` sends the person to your sign-in page and back with a five-minute `max_age`, so it doesn't ask forever. That five minutes replaced the app's own `max_age`, so an app that asked for one minute could get back a sign-in up to five minutes old, when your sign-in page sent an already signed-in person straight back. The way back now keeps the app's `max_age` when it's shorter, for pushed requests too.

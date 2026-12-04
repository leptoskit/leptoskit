---
"leptoskit_cli": minor
---

# generate auth mounts the drop-in screens

`leptoskit generate auth` and `leptoskit new --auth` now mount `leptoskit::auth_ui`'s drop-in screens (`SignIn`, `Account`, and `UserButton`) from one small `src/auth/mod.rs`, which the app restyles in its `appearance()`. They turn on leptoskit's `auth-ui` feature, and with the file router write `/sign-in` and `/account`. Signed in, `auth::screens().gate(..)` shows the app under a bar with the user button.

`leptoskit generate auth --eject` writes the screens' source into `src/auth/` as before, with `/sign-in`, `/devices`, and `/security`. `--idp` ejects too, since its screens have no drop-in version yet, and a run in an app that ejected its screens before keeps them. The ejected screens gain `Screens::account`, so an `/account` route written before ejecting still builds.

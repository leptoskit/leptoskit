---
"leptoskit_cli": minor
---

# `--idp` mounts the drop-in screens; `auth idp enable`

`leptoskit generate auth --idp` no longer ejects every screen. It mounts `leptoskit::auth_ui`'s drop-in ones, as a plain run does, and adds `/consent` and `/device`, which mount `Consent` and `DeviceCode`, and a `/sign-in` that goes back to `/oauth/authorize` with `?return_to=`. The account page lists the person's connected apps by itself, so there are no `/connected-apps` or `/developer-apps` pages, and the drop-in screens go back to the app with `go_to`, so there's no `navigate_with` step. `--idp --eject` writes their source as before, and an app that ejected its screens keeps them.

`leptoskit auth idp enable` does the same in one command: `[auth.idp]` in leptoskit.toml, the `idp` feature, the screens, and the provider's builder on the server, then lists what's left to wire. It takes `--eject` and `--force` too.

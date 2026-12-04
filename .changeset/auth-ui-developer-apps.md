---
"leptoskit_auth_ui": minor
---

# A Developers page for the apps people register

With the `idp` feature, `Account::developer_apps()` adds a Developers page after Security, for a server whose `[auth.idp] developer_portal` is on. It lists the apps the person registered, each with its client ID, where its sign-in comes back to, and what it may ask for; a form registers another, with a secret or without one for a browser or phone app; and "New secret" and "Delete" each say what they'll do and ask first. A new secret is shown once, beside the app's client ID, until the person says they copied it.

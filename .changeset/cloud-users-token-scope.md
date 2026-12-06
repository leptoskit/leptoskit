---
"leptoskit_cloud": minor
"leptoskit_cli": minor
---

# API tokens can read an app's users

LeptosKit Cloud's API tokens have a `users` scope, which reads an environment's app's users and organisations: `lk cloud users summary`, `list`, `show` and `activity`, and `lk cloud users orgs list` and `show`, so a script or an agent can look someone up. Make one with `lk cloud token create support --scope users`.

A token with it changes nothing. Every change to an app's users needs a sign-in from the last five minutes, which a token never has, so the cloud refuses one with `person_required` and the CLI asks for `lk cloud login`. The app's own auth refuses one too, since the cloud's token for a token's call says nobody signed in.

- `TokenScope::Users` grants `Permission::ViewUsers` alone, which is no longer a person's only. Owners, admins and developers may give it.

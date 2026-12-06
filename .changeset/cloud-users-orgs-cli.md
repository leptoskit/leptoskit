---
"leptoskit_cli": minor
---

# `lk cloud users orgs` helps an app's organisations

`lk cloud users orgs` does from a terminal what an environment's Organisations pages do in LeptosKit Cloud's console.

- `list [search]` lists the app's organisations, newest first, and `show <organisation>` shows one: its members and invitations, its domains and how they're proven, its single sign-on and last test, its directory sync, how its members must sign in, and its setup link.
- `set-role <organisation> <member> --role ...` and `remove-member <organisation> <member> --confirm <member>` change its members. `setup-link <organisation> [--email ...] [--domains] [--sso] [--directory]` makes a link for its IT admin, covering every part the app has unless parts are named, and `revoke-setup-link` ends it. `delete <organisation> --confirm <organisation>` deletes it.
- An organisation is named by its ID or slug, and a member by their ID or address. Changes need a sign-in from the last five minutes, as for users.

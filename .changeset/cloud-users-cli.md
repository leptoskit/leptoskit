---
"leptoskit_cli": minor
---

# `lk cloud users` finds and helps an app's users

`lk cloud users` does from a terminal what an environment's Users pages do in LeptosKit Cloud's console, through the same routes, permissions and audit log.

- `summary` shows how many users the app has, how many signed up and were active in the last 30 days, and how they sign in. `list [search]` lists them newest first, 50 at a time (`--before <id>` for the next page). `show <user>` shows one: addresses, sign-in methods, devices, organisations and the latest activity. `activity <user>` shows more of it.
- `disable <user> --reason ... [--until YYYY-MM-DD]`, `enable`, `unlock`, `reset-two-step`, `sign-out` and `delete <user> --confirm <user>` change one, and `impersonate <user> [--reason ...]` prints a one-minute link that signs a browser in as them. A user is named by their ID or their address.
- A change needs a sign-in from the last five minutes. In a terminal the command asks the browser to confirm it's you, as `lk cloud login --fresh` does, then tries again; with `--json` or in a script it stops with `reauthenticate`. Signing in as someone in production needs `--reason`. API tokens can't reach an app's users yet.

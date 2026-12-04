---
"leptoskit_auth": minor
"leptoskit_config": minor
"leptoskit_cloud": patch
---

# Email the account about a sign-in from a new device

A sign-in from a device the account hasn't used, on a network it hasn't used either, now emails the account's primary address: "New sign-in from Chrome 131 on macOS", with roughly where (the city, when an edge says, and the IP address) and when, and what to do if it wasn't them. Needing both to be new keeps it quiet for a new laptop at home or a phone that travels, and not for someone else's computer somewhere else.

- A browser is known by a new device cookie, `__Host-device` (`device` over plain HTTP): a random key it gets at its first sign-in and keeps for 400 days. `RequestInfo::device_key` carries it, `SignIn::device_key` is the one to set, and sessions keep its hash. A native app is known by its device name and `User-Agent`.
- A network is known when any of the account's earlier sessions or sign-ins came from the same /24 (IPv4) or /48 (IPv6), or its session was in the same city.
- An account's first sign-in never sends one, nor does a request with no known address.

The email is a security notice, so a custom `EmailRenderer` styles it. `[auth] new_sign_in_email = false` or `AuthBuilder::new_sign_in_notices(false)` turns it off.

The `auth` pack's `sessions` table gains a secret `device_hash` column, so apps generate a migration with `lk db migration create`. LeptosKit Cloud's migrations are included.

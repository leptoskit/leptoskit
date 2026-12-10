---
"leptoskit_devtools_protocol": minor
"leptoskit_bridge": patch
---

# Plugin calls say how they failed

`CallRecord` has a new `error` field: for a plugin call that answered with an error, its message, such as "permission denied". The bridge fills it in, including for an answer that became an error because its grant was revoked, so DevTools shows why a call failed rather than only that it did.

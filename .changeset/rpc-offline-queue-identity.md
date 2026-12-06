---
"leptoskit_rpc": patch
---

# The offline queue only replays as the account that queued it

A mutation or an action kept on the device while the connection was down is stamped with who dispatched it, so a client that starts or reconnects as somebody else drops it instead of sending it under the new account: the calls waiting on one fail with "queued as another sign-in; it was not sent", and the device's copy loses them. Refreshing the same sign-in's token keeps what is queued, restamped for the new token. `QueuedCall` gains `as_identity`, the stamp; records written by earlier versions load without one and are dropped at the next start when the app has credentials, and kept when it has none.

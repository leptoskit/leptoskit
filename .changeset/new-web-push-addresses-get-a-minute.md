---
"leptoskit_notifications": patch
---

# A new web push address gets a minute to start working

A push service sometimes answers 404 or 410 for an address it gave out seconds ago, to a browser or to an Android phone that gets its pushes without Firebase. The notifications service took that as final, so the device got nothing until it turned notifications on again.

A push to such an address is now tried again after about 2, 4, 8, 16, and 30 seconds. An address that is still unknown after a minute is gone, and one that has already taken a push is gone at the first such answer, as before.

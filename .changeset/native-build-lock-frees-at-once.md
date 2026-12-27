---
"leptoskit_cli": patch
---

# Free the native build lock as soon as a build ends

`lk` now frees the lock on an app's native build the moment the build or lint ends. If `lk` was starting another program at that instant, the lock could stay held a little longer, and the next step stopped with "another native prepare or build is running for this application".

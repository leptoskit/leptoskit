---
"leptoskit_cli": patch
---

The Windows `leptoskit` binary builds with an 8 MiB main thread stack instead of the 1 MiB Windows gives it by default, so it no longer overflows its stack before the command runs.

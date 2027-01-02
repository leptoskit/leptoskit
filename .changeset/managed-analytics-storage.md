---
"leptoskit_analytics": patch
---

# Limit managed analytics storage per project

Managed analytics defaults to 256 MiB of usage data per project. A write that exceeds the allowance returns HTTP 429. Crash reports, function names and retention cleanup remain available. Managed queued acknowledgements now wait for the storage check. Self-hosted services stay unlimited.

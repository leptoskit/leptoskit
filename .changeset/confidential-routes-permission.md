---
"leptoskit_cloud_runtime": patch
---

# The Cloud worker may read pass-through routes

Every release on LeptosKit Cloud now also looks for `IngressRouteTCP` routes it no longer needs, but the worker's role didn't include that kind. On a cluster that serves web assets from object storage, each release would have been refused. The role now covers every kind the worker manages.

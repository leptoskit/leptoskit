---
"leptoskit_cloud_runtime": patch
---

# Recover legacy field ownership on managed Postgres trust bundles

A Deployment that predates the platform's managed Postgres authority, or whose authority was written by an older client update manager, could refuse every release over field ownership on `PGSSLROOTCERT`, its CA mount, or its CA volume. The runtime now recovers that ownership automatically when the conflict is limited to the platform-rendered trust bundle, the live Deployment carries the coherent platform bundle, and the conflicting ownership is a known legacy client update.

The recovery re-reads the live Deployment, locks the retry and guarded force to its `resourceVersion`, and never takes over a user override, another manager's fields, or an unrelated conflict. Autoscaling behavior is preserved.

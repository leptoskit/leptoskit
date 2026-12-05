---
"leptoskit_cloud_worker": patch
---

# A stopped build waits for the unpack it started

When a deployment was cancelled or its lease lapsed while the worker was still unpacking the source archive, the unpack kept writing after the build had reported stopped, and the cancelled build's directory was left on the worker until it restarted. The worker now waits for the unpack to finish before it tidies up, so a stopped build leaves nothing behind.

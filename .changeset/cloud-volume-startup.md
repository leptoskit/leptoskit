---
"leptoskit_cloud_runtime": patch
---

# Give volume-backed applications time to restore data

Cloud Kubernetes deployments with persistent volumes now give non-root containers access through filesystem group 1000 on supported storage drivers. A startup probe allows five minutes for database restore, backup or migration before regular liveness checks begin. Processes without persistent volumes keep their existing probes and groups.

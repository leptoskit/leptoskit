---
"leptoskit_cloud_worker": patch
---

# Say why a cloud worker stopped

A worker that ends with an error now leaves it as its container's termination message, so `kubectl get pod` shows why it keeps restarting. The scripts that update a cloud name every container that isn't running, and fail an update after which a worker doesn't keep running.

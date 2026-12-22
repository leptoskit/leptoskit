---
"leptoskit_cloud_platform": minor
"leptoskit_cloud_worker": minor
---

# Run Cloud builds apart from their worker

With the `rootless-buildkit` profile, a build worker's pod runs in a user namespace of its own, and each step of a build has its own processes: a step can no longer see or signal the worker.

Run the generated bootstrap script again on every node that runs builds, then apply the manifests. The script has the node's kubelet give such a pod the 131,072 ids it needs, and a build worker that doesn't have them refuses to start and says so.

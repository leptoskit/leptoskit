---
"leptoskit_cloud_platform": patch
"leptoskit_cloud_runtime": minor
"leptoskit_cloud_worker": patch
---

# Give the cluster worker the permissions its releases need

LeptosKit Cloud's cluster worker reads a Deployment before it releases over a Postgres authority that was added by hand, and before it starts a suspended app again. Its role in the cluster didn't allow that read, so those deployments failed with "the credentials do not allow it". The role also didn't allow the worker to create objects, which Kubernetes asks for when a release has an object the environment doesn't have yet. It now allows both. Update the platform to apply the role.

A call the cluster refuses now says which permission is missing:

```text
the runtime refused the call: the worker's role does not allow it to get `deployments` in `apps`. Contact LeptosKit Cloud support with this message
```

`RuntimeError::Forbidden` now carries the `reason`.

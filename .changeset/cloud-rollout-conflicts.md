---
"leptoskit_cloud_runtime": minor
"leptoskit_cloud_worker": patch
---

# Keep hand-added Postgres authorities, and name conflicts

LeptosKit Cloud now gives apps the certificate authority of their Postgres server. If someone had already added `PGSSLROOTCERT` to an app's running Deployment, every deployment after that was refused with "the environment already holds a different release". The app now keeps the authority it was given on the cluster, and the deployment's log says who set it and that LeptosKit will not update it when the server's authority changes. Nothing set by hand is overwritten.

Any other change made on the cluster that a release would undo still refuses the release. The error now names the object, the fields, and what set them, and never what is in them:

```text
Deployment/app is in conflict: something else has set fields that this release sets too. Contact LeptosKit Cloud support with this message: `.spec.replicas` belongs to `kubectl-edit`
```

`RuntimeError::Conflict` now carries the `object` and the `reason`, and `Applied` lists what a release left as it was in `kept`.

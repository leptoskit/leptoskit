---
"leptoskit_cloud_platform": minor
---

# Check the cluster worker's permissions during an update

A platform update now asks the cluster whether the cluster worker may do everything its role says, after it applies the role and before it changes the charts, the database or anything that runs. If a permission is missing, the update stops and names it, instead of leaving the first deployment to find out:

```text
the cluster doesn't let the worker get `deployments` in `apps`, which its role allows; the worker was left as it was
```

An update that only checks says which permissions the release would add.

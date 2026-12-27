---
"leptoskit_cloud_platform": minor
---

# Choose the image of a cluster's shared Postgres

`[postgres].image` in the platform configuration sets the image that every shared CloudNativePG cluster runs, so a cluster can offer extensions such as PostGIS:

```toml
[postgres]
image = "ghcr.io/cloudnative-pg/postgis:18.7-3.7.0-system-trixie"
```

The tag starts with the Postgres version, and its major version must be the one the cluster runs already. Applying another image restarts Postgres. Without the setting nothing changes: CloudNativePG picks its default when it creates a cluster.

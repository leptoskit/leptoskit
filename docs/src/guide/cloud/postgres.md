# Managed Postgres tiers, backups, and hibernation

Early projects want near-zero idle cost, while production apps need isolated Postgres resources, reliable snapshots, and predictable recovery when an idle environment is paused.

Choose the Postgres tier in `leptoskit.toml`. This example uses the shared server for on-demand backups.

```toml
[cloud.database]
size = "shared" # Dedicated tiers are "s", "m", and "l".
```

Take on-demand snapshots, restore an earlier backup, or wake an idle-hibernated environment from the CLI:

```sh
lk cloud db backup
lk cloud db backups
lk cloud db restore <backup-id> --confirm notes/production

lk cloud env wake
lk cloud env wake staging
```

- **Shared (`shared`) vs. dedicated (`s`, `m`, `l`) Postgres:** `size = "shared"` creates an isolated database and credentials on the cluster's shared Postgres server with connection pooling and disk quota guardrails. Larger sizes (`s`, `m`, `l`) provision a dedicated CloudNativePG cluster and PgBouncer pooler inside the environment's namespace on clusters that advertise dedicated database support.
- For shared Postgres, `lk cloud db backup` streams a custom-format dump to the worker’s configured local directory or S3-compatible bucket. Restore checks its ownership and checksum, saves the current database, then swaps in the restored copy. Request backups explicitly. The `daily` setting does not schedule a job.
- **PostGIS:** when a migration in `[db].migrations` runs `CREATE EXTENSION IF NOT EXISTS postgis`, `lk cloud deploy` says so and the cloud creates the extension in the environment’s shared database before the app starts, since only a superuser may. It goes in a schema named `extensions` that is on the database’s search path, so queries need no prefix. Restoring a backup creates it again. The cluster’s operator chooses a Postgres image with PostGIS, and a deployment to a cluster without one fails and says so. Dedicated sizes don’t have it yet.
- With `sleep = "when-idle"` and `min = 0`, application instances can scale to zero. If the operator enables idle hibernation, the cluster removes an idle environment’s namespace. An external shared Postgres database survives. Keep idle hibernation disabled for applications with in-namespace CloudNativePG databases or SQLite volumes. Run `lk cloud env wake [name]` to queue a resume release.

Database hosting and hibernation live on the server side and apply equally to web, iOS, Android, macOS, Windows, Linux, the terminal, HarmonyOS (experimental), and Wear OS / watchOS (experimental) clients talking to that environment.

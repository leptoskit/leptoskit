---
"leptoskit_cli": minor
"leptoskit_cloud": minor
"leptoskit_cloud_worker": minor
---

# Deploy apps that use PostGIS or pgvector to LeptosKit Cloud

An app whose migrations run `CREATE EXTENSION IF NOT EXISTS postgis`, `vector` or `pgrouting` now deploys to LeptosKit Cloud without help from the cluster's operator, on a cluster whose Postgres image has them. Only a superuser may create these extensions, so the first migration used to fail.

`lk cloud deploy` reads the extensions from `[db].migrations`, and the cluster worker creates them as the administrator before the app starts. They go in a schema named `extensions` that the app's role can use but not change, on the database's search path. An extension that was added by hand stays where it is.

Backups of such a database can be restored too. `lk cloud db restore` used to fail on the extension, and now creates it in the new copy first.

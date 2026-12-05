---
"leptoskit_cloud": patch
---

# Deployments refuse to move a database across Postgres tiers

An environment's `[cloud.database]` size can still change inside a tier — `s`, `m`, and `l` resize the dedicated instance in place, and `shared` keeps its database and shard — but a deploy that moves the database between `shared` and a dedicated size, or drops `[cloud.database]` from an environment running one, is refused with `database_tier_change` until a migration between tiers exists: nothing tore down the dedicated CloudNativePG cluster a downgrade left behind, which kept running unbilled until the environment was deleted, and nothing dropped the shared database an upgrade left behind. Backups stay a shared-Postgres feature: `lk cloud db backup` and `restore` answer `backups_shared_only` for a dedicated instance instead of silently dumping the shared server.

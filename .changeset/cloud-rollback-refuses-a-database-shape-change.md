---
"leptoskit_cloud": patch
---

# Rollbacks refuse a database the live release changed

`lk cloud rollback` now compares the deployment it returns to with the one that is live, and answers `rollback_unavailable` when their databases differ — the app moved between SQLite and managed Postgres, or managed Postgres moved between `shared` and a dedicated size — telling the caller to deploy a fix forward instead. Rolling back used to accept those and queue the old release's recorded spec, so the environment would run again against the target's stale database while its current one kept everything written since the switch. A rollback within the same database shape works exactly as before.

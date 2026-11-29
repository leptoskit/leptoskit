---
"leptoskit_cloud": minor
"leptoskit_cloud_app": minor
"leptoskit_cloud_notifications": minor
"leptoskit_cloud_worker": minor
---

# Add worker concurrency, batch telemetry, and hibernation

Scales the LeptosKit Cloud cluster worker, control-plane telemetry path, idle environment lifecycle, and hosted notifications hub:

- **Concurrent cluster worker (`leptoskit_cloud`, `leptoskit_cloud_worker`, `leptoskit_cloud_app`):** Adds `ShippingSettings.max_cluster_worker_concurrency` (`LEPTOSKIT_CLOUD_MAX_CLUSTER_WORKER_CONCURRENCY`, default `32`, `1..=256`) and backwards-compatible `claim` `max_in_flight` so cluster workers hold multiple leases concurrently across distinct environments while preserving per-environment serialization and keeping build workers strictly single-job. `leptoskit-cloud-worker` adds per-job state files under `jobs/<id>.{marker,result}.json`, `--concurrency` (`LEPTOSKIT_CLOUD_WORKER_CONCURRENCY`, default `16` for cluster workers), and a `Semaphore` + `JoinSet` dispatch loop with graceful in-flight drain.
- **Batched status & metering (`leptoskit_cloud`, `leptoskit_cloud_worker`):** Adds `report_status_batch` (up to `MAX_STATUS_BATCH = 100` environments in one transaction with secret-redaction fast-path) and updates `ClusterRole::report_all` to scrape up to 16 environments concurrently, paginate `cluster_environments`, and submit batched reports with automatic 404 fallback to `report_status`.
- **Zero-footprint idle hibernation (`leptoskit_cloud`, `leptoskit_cloud_app`):** Adds `ShippingSettings.hibernation_after_days` (`LEPTOSKIT_CLOUD_HIBERNATION_AFTER_DAYS`, `0` disables, `1..=3650` enables), queues `SuspendEnvironment` (`Hibernate`) for sleeping zero-replica environments past the threshold during `jobs::sweep` (`Swept.hibernated`), skips hibernated namespaces in `cluster_environments`, and adds `wake_environment` to replay a hibernated environment's saved `ReleaseSpec` while enforcing billing and plan limits.
- **Sharded notifications hub (`leptoskit_cloud`, `leptoskit_cloud_worker`, `leptoskit_cloud_notifications`):** Adds deterministic SHA-256 `shard_for_environment`, optional `shard_index`/`shard_count` parameters on `notification_tenants`, and `--shard-count` / `--shard-index` / `POD_NAME` StatefulSet ordinal derivation on `leptoskit-cloud-notifications`.

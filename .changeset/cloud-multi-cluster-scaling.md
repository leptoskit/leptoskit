---
"leptoskit_cloud": minor
"leptoskit_cloud_worker": minor
"leptoskit_cloud_platform": minor
---

# Multi-cluster edge routing, sharded Postgres, and live cluster verification

LeptosKit Cloud now wires multi-cluster edge routing and multi-shard shared Postgres end-to-end across the control plane, cluster worker, and platform generator:

- **Multi-cluster edge routing (`ClusterFacts.ingress_domain`):** Clusters registering an `ingress_domain` (such as `eu-eu-2.apps.example.com`) automatically assign new placements hostnames beneath that domain, predict the same hostname in `preview_release`, return `ingress_domain` as the custom-domain CNAME target, and refuse tenants attempting to attach hostnames equal to or beneath any registered cluster's `ingress_domain`.
- **Multi-shard shared Postgres (`ClusterPostgres.shards`):** Operators can declare up to 63 additional shared CNPG shards per cluster. New shared databases are deterministically distributed across the primary server and configured shards, remain pinned to their shard across redeploys, lease the shard's PgBouncer/Postgres address, refuse removing in-use shards via `set_cluster_facts`, and propagate shard names to release, backup, restore, and destroy jobs.
- **Cluster worker shard wiring & platform manifests:** `leptoskit-cloud-worker run` adds `--postgres-shard` and `--postgres-shard-ca` (reading per-shard administrator URIs from `LEPTOSKIT_CLOUD_WORKER_POSTGRES_URL_<SHARD>` so secrets never appear in process arguments) and routes provisioning, backups, restores, drops, and storage-quota metering to the owning shard. `leptoskit-cloud-platform` wires shard secrets, CA mounts, arguments, and `up` readiness waits automatically when `[postgres].shards > 1`.
- **Live-cluster operator acceptance harness:** `leptoskit-cloud-platform verify` checks live node readiness, `RuntimeClass`, `ValidatingAdmissionPolicy`, baseline `NetworkPolicy` objects, operator CRDs, KEDA HTTP interceptor, every CNPG shard and pooler, control plane, workers, and an optional disposable `--probe-isolation` gVisor pod, outputting plain text or `--json`.

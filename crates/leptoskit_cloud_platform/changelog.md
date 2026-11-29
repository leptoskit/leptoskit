# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.3.1](https://github.com/leptoskit/leptoskit/releases/tag/v0.3.1) (2026-11-29)

### Features

#### Cloud metering, Stripe meter exports and auto-sleep

_Owner:_ Ifiok Jr. · _Introduced in:_ [3ad256a](https://github.com/leptoskit/leptoskit/commit/3ad256a811904d4ae20c3c677bd4587d911fa149)

- **Default price catalogue & unit-economics cost model (`leptoskit_cloud_platform`)**: adds `pricing.rs` with a validated USD price catalogue covering `hobby`, `pro`, and `team` plans and all 15 `Meter` codes, plus a unit-economics cost model across Launch, Growth, Scale, and Hyperscale tiers, exposed via `leptoskit-cloud-platform catalogue` and `leptoskit-cloud-platform cost-model [--json]`.
- **Complete resource metering (`leptoskit_cloud`)**: extends status-report metering to record `database_storage_mb_months`, `egress_mb`, and dedicated Postgres `database_hours_{s,m,l}` with persisted sub-unit carries on `environment_statuses`, and extends `jobs::sweep` to meter prorated `object_storage_mb_months` (with sub-unit carry in `meter_states`) and idempotent high-water `custom_hostname_months`.
- **Stripe Billing Meter Events (`leptoskit_cloud`, `leptoskit_cloud_app`)**: adds `Payments::report_meter_event` / `Stripe::report_meter_event` (`POST /v1/billing/meter_events` with `Idempotency-Key`), `LEPTOSKIT_CLOUD_STRIPE_METER_EVENTS`, the `meter_exports` table, and periodic idempotent delta exports during `jobs::sweep`. When metered billing is configured, paid organisations can raise their spend cap past the plan default.
- **Automatic spend-cap & downgrade sleep enforcement (`leptoskit_cloud_runtime`, `leptoskit_cloud`, `leptoskit_cloud_worker`)**: adds `Runtime::suspend` (scaling Deployments to 0 and deleting managed autoscalers on `Sleep`, or tearing down compute workloads on `Hibernate`, without touching managed databases or PVCs), `JobKind::SuspendEnvironment`, `Placement::{suspended_reason, suspended_at}`, automatic sleep/auto-resume enforcement on spend caps and plan downgrades, and SQLite + Postgres `metered_billing_and_suspension` migrations.

#### Add multi-cluster scaling profiles and build isolation

_Owner:_ Ifiok Jr. · _Introduced in:_ [bfde4a3](https://github.com/leptoskit/leptoskit/commit/bfde4a342d39c8432c2af9e6bf549874f6efc10c)

Adds multi-cluster placement controls, configurable high-density platform scaling profiles, and build worker sandboxing, remote caching, and static web asset offload across LeptosKit Cloud:

- **`leptoskit_cloud`:** `ClusterFacts` adds backwards-compatible `max_environments`, `cpu_capacity_millis`, `memory_capacity_mib`, `draining`, `weight` (default `100`, `1..=10_000`), and `ingress_domain` with validation and audit summaries. `choose_cluster` skips draining and full clusters (`placed >= max_environments`) and distributes new environments by exact weighted utilization (ties to oldest `created_at`), while existing placements on draining/full clusters continue deploying. `WebAssets` adds a backwards-compatible `Offloaded` variant for content-hashed static asset manifests.
- **`leptoskit_cloud_platform`:** Adds optional `[scaling]` (`invite_only`, `control_plane_db_max_connections`, `hibernation_after_days`, `traefik_daemonset`, `traefik_replicas`, `cloudflared_{replicas,memory_mib,cpu_millis}`, `keda_interceptor_{replicas,max_replicas}`, `cluster_worker_{replicas,concurrency}`, `build_worker_replicas`, `build_sandbox_profile`, `notifications_shards`, `sysctl_tuning`) and `[edge].multi_cluster` while leaving baseline `launch.toml`/`growth.toml` manifests unchanged when omitted. Replaces the hardcoded 240-node cluster ceiling with dynamic capacity derived from `private_cidr` (`/24` -> 240, `/20` -> 4,080, `/16` -> 65,520), emits `/etc/sysctl.d/99-leptoskit-scale.conf` when `sysctl_tuning = true`, and adds `examples/scale-1m.toml`.
- **`leptoskit_cloud_worker`:** `build-app` adds `--sandbox-runner` (`LEPTOSKIT_CLOUD_BUILDER_SANDBOX_RUNNER`) for direct non-shell execution under an external sandbox/microVM wrapper, remote OCI registry and S3/R2 `BuildKit` cache flags (`--cache-registry-ref`, `--cache-s3-{bucket,endpoint,region}`), and symlink-safe deterministic SHA-256 static web asset discovery/staging (`--web-assets-dir`, `--web-assets-staging-dir`, `--web-assets-prefix`).

#### Run the notifications hub on platform clusters

_Owner:_ Ifiok Jr. · _Introduced in:_ [d4f1c23](https://github.com/leptoskit/leptoskit/commit/d4f1c236b3130b7c7a9266215fc44b66fdc4054a)

`[workers] notifications_image` makes `leptoskit-cloud-platform` run each cluster's notifications hub: the `leptoskit-notifications` namespace with `Deployment/hub` and `Service/hub` on port 8080, a policy that admits the apps' namespaces on that port only, and the cluster worker told where the hub is.

The hub pairs itself from `LEPTOSKIT_CLOUD_NOTIFICATIONS_PAIRING_CODE` with `--url` and `--name` while its state isn't paired. Its image, `leptoskit-cloud-notifications`, is built from the worker's Dockerfile, and its binary ships with each release.

#### Add Postgres PgBouncer pooling, quotas, and dedicated DBs

_Owner:_ Ifiok Jr. · _Introduced in:_ [2c00ec2](https://github.com/leptoskit/leptoskit/commit/2c00ec278440fbd77c105eadb7c135b04e599c95)

Adds connection pooling, horizontal sharding, per-tenant disk quota enforcement, and dedicated managed Postgres (`s`/`m`/`l`) support across LeptosKit Cloud:

- **`leptoskit_cloud_platform`:** `[postgres]` now configures a CloudNativePG PgBouncer `Pooler` (`[postgres.pooler]`, enabled by default with `transaction` mode, 2 instances, `max_client_conn = 2000`, `default_pool_size = 25`, `max_db_connections = 50`), `tenant_storage_limit_mib` (default `1024`, forwarded to `cluster-worker` via `--postgres-storage-limit-mib`), and `shards` (`1..=64`) to emit additional shard CNPG `Cluster`, `ScheduledBackup`, and `Pooler` manifests (`shared-2`, ..., `shared-N`).
- **`leptoskit_cloud_runtime`:** `Observed` gains backwards-compatible optional `database_bytes` and `egress_bytes` telemetry fields. `ReleaseSpec` gains an optional `database: Option<DedicatedDatabase>` (`s`/`m`/`l`), rendering in-namespace CloudNativePG `Cluster/db`, `Pooler/db-pooler`, `Secret/db-credentials`, `NetworkPolicy/allow-dedicated-database`, and `LimitRange` ephemeral-storage defaults with `Quota::for_release` accounting. `DatabaseAccess` adds optional `pooler_port`.
- **`leptoskit_cloud`:** `ClusterPostgres` adds optional `pooler_host`, `pooler_port`, `dedicated_supported`, `dedicated_storage_class`, and `shared_storage_limit_mib`. App `DATABASE_URL` routes through `pooler_host`/`pooler_port` while worker admin and hosted notifications retain direct `host` access. Managed Postgres processes automatically receive `LEPTOSKIT_DB_MAX_CONNECTIONS` (`4` direct shared, `8` pooled shared, `20`/`40`/`80` dedicated `s`/`m`/`l`) unless overridden. Dedicated Postgres tiers (`s`/`m`/`l`) plan and lease `DATABASE_URL` (via `db-pooler:5432`) plus `LEPTOSKIT_DB_PASSWORD` when `dedicated_supported` is enabled, and `DatabaseStep` carries `storage_limit_bytes` and `dedicated`.
- **`leptoskit_cloud_worker`:** `Postgres` adds single-DB and single-query batch size metering (`measure_database_bytes`, `measure_all_database_bytes`), read-only toggling (`set_read_only`), and `enforce_storage_quota`. `ClusterRole::report_all` populates `Observed::database_bytes`, flips over-quota shared databases read-only (`default_transaction_read_only = on`), and restores read-write once back within quota, controlled by `--postgres-storage-limit-mib` (default `1024`, `0` = unlimited). Dedicated database releases skip shared-server provisioning.

#### Publish cloud CLI crates and prebuilt release binaries

_Owner:_ Ifiok Jr. · _Introduced in:_ [e47b3de](https://github.com/leptoskit/leptoskit/commit/e47b3de2192792651b71741c9094b14cf49492be)

- Registers `leptoskit_cloud_platform` (`leptoskit-cloud-platform`), `leptoskit_cloud_worker` (`leptoskit-cloud-worker`), and `leptoskit_cloud_app` (`leptoskit-cloud-control`) in `monochange.toml` and removes `publish = false` so all three crates version and publish with the main release group.
- Adds `[package.metadata.binstall]` to all three crates and extends `.github/workflows/publish.yml` to build, archive, upload, and provenance-attest prebuilt binaries for all release targets alongside `leptoskit` and `lk`.
- Bundles the console's two Latin font subsets inside `crates/leptoskit_cloud_app/assets/fonts/` so `leptoskit_cloud_app` packages cleanly for crates.io.
- Updates `lk cloud <name>` missing-binary hints to recommend `cargo binstall` and `cargo install`.

### Fixes

- **Promote the bootstrap operator once per database.** With `LEPTOSKIT_CLOUD_BOOTSTRAP_OPERATOR_EMAIL` set, `leptoskit-cloud-control` makes that address an operator while the database has never had one. Before, it did so again at every start or `migrate` that found no operator, so revoking that address was undone by the next start. The promotion now stops once the audit log holds an `operator.bootstrap` or `operator.grant` entry, so `operator revoke` stays final. `operator revoke` says so when it removes the configured address and no operator remains. _Owner:_ Ifiok Jr. · _Introduced in:_ [a53a454](https://github.com/leptoskit/leptoskit/commit/a53a4542f7ffd915ae725ede071581ebb9891300)

#### The control plane's sweeper runs with several replicas

_Owner:_ Ifiok Jr. · _Introduced in:_ [1dc5cd4](https://github.com/leptoskit/leptoskit/commit/1dc5cd4261a10990a6b1a49726698cca5f276ed6)

A control plane generated with two or more `[control_plane] replicas` was deployed with `LEPTOSKIT_CLOUD_SWEEPER=false`. A Deployment gives that value to every replica, so none of them ran the background sweeper: a worker's expired lease was not taken back, and expired archives and logs were not deleted. The generated manifest now sets the variable to `true` whatever the replica count. The sweeper already lets one replica sweep at a time with a Postgres advisory lock, and `LEPTOSKIT_CLOUD_SWEEPER=false` still switches it off.

The documentation of `LEPTOSKIT_CLOUD_SWEEPER` in `leptoskit_cloud_app` no longer says to set it to `false` on secondary replicas. The `run_sweeper` setting's documentation in `leptoskit_cloud` no longer tells operators to set it to `false` on secondary replicas.

# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-19)

### Changed

- **No package-specific changes were recorded; `leptoskit_cloud_platform` was updated to 0.5.2 as part of group `release`.**

## [0.5.1](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.1) (2026-12-14)

### Changed

- **No package-specific changes were recorded; `leptoskit_cloud_platform` was updated to 0.5.1 as part of group `release`.**

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-12)

### Features

#### Grant cloud plans, invite with a plan, and a trial

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1148](https://github.com/leptoskit/leptoskit/pull/1148) · _Related issues:_ [#1142](https://github.com/leptoskit/leptoskit/issues/1142)

An operator can now put an organisation on a plan without payment: `lk cloud operator plan grant <org> --plan pro --days 30` for a month, or with no `--days` until `lk cloud operator plan revoke <org>`. `lk cloud operator plan list` shows every live grant and when it ends. A plan is granted only to an organisation nothing pays for: granting one to an organisation with a running subscription is refused with `subscribed`, naming the plan it pays for. An organisation on a grant may subscribe, and the grant outlasts the subscription's events: while it lasts the organisation stays on the granted plan, and when it ends, on its date or revoked, the organisation is on the plan its subscription pays for, or on `hobby`. Nothing is deleted when a plan ends; environments the new plan doesn't allow are put to sleep.

On a granted plan with a monthly price and no subscription paying, usage stops at what the plan includes, as it does on a free plan: deploys are refused, environments sleep, hosted pushes pause (from the start of the month on a plan that includes none), and the spend cap can't be raised. A grant decides nothing once its date has passed, whether or not the sweeper has ended it yet, and an environment is woken or put to sleep only by the plan in force when that is queued.

A subscription is always charged for the plan it was started on, on Stripe and on Solana, never for a granted one. From the moment an organisation holds a grant or a trial, no usage beyond a plan's allowance is charged for the rest of that calendar month (UTC), nor for any later month in which it still holds the grant at any moment, even after the grant ends or once a subscription starts; what was already charged stays charged. A plan with no monthly price is priced by agreement and keeps the catalogue's own limits; the default catalogue now has such a plan, `staff`, for operators to grant themselves.

Invites can carry a plan: `lk cloud operator invite issue --plan pro --plan-days 30` gives that plan to whoever redeems it, replacing a trial or an expired grant; an already-admitted organisation with a live non-trial grant or a running subscription keeps its plan and is refused with `plan_not_applied` without consuming a use. Someone admitted with an invite by an earlier release who redeems it again spends no second use. Issue invites with a plan once every control-plane pod runs this release.

A control plane can give every new personal organisation a trial with `LEPTOSKIT_CLOUD_TRIAL_PLAN` and `LEPTOSKIT_CLOUD_TRIAL_DAYS` (`[scaling] trial_plan` and `trial_days` in the platform config), once per person. It refuses to start with a trial plan its catalogue doesn't have. `lk cloud billing status` shows the grant or trial and when it ends.

When it starts, a control plane asks the payment provider about every running Stripe subscription once, before it exports any metered usage, so a plan change it missed is charged on the right plan.

#### A control plane starts priced, or says so

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1267](https://github.com/leptoskit/leptoskit/pull/1267)

A control plane with no price catalogue used to start anyway, and then nothing capped or limited an organisation: no plan limits, no spend cap, no sweeper suspension. The platform generator's generated deployments had this hole out of the box, because they mounted no catalogue.

Three things changed:

- `leptoskit-cloud-control serve` refuses to start without a price catalogue (`LEPTOSKIT_CLOUD_PRICE_CATALOGUE`). Only `serve --dev` can run without one, and only with `LEPTOSKIT_CLOUD_ALLOW_UNPRICED=true` written beside it: the control plane then prints a line saying it runs unpriced.
- An organisation whose plan the catalogue doesn't have — one whose plan was dropped since it moved onto it — is refused instead of unlimited: it makes no new project or domain, deploys nothing, its hosted pushes stop, and the sweeper puts what it runs to sleep, until its plan returns or it moves to a priced one. Its usage is still counted and shown. (A `--dev` control plane running unpriced by its operator's opt-in keeps letting everything through, as before.)
- The platform generator's `[control_plane]` gained `price_catalogue`: the operator's catalogue as JSON. Without it, the shipped catalogue is mounted read-only into the control plane and given to it as `LEPTOSKIT_CLOUD_PRICE_CATALOGUE`, so a generated deployment can no longer boot uncapped.

### Fixes

- **Sharded notifications hubs pair every shard with one code.** `issue_pairing` takes `uses` for the `notifications` role, so one code pairs one worker per hub shard (up to 64, the most shards a cluster runs) instead of only the first shard that asks. The platform's sharded render names that count in the `hub-pairing` requirement it asks the operator to issue, and every hub pod now receives its `StatefulSet` pod name as `POD_NAME`, which is the variable `leptoskit-cloud-notifications` reads its shard index from. Unsharded codes pair once, as before. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1327](https://github.com/leptoskit/leptoskit/pull/1327)
- **Undelivered build sandbox profile is refused.** Setting `scaling.build_sandbox_profile = "external-microvm"` in the platform configuration used to generate build workers that ran tenant builds with no sandbox at all: the generator only emitted a `LEPTOSKIT_CLOUD_BUILDER_SANDBOX_PROFILE` label that no code read, and the runner mechanism the worker understands was never configured. Nothing ships a microVM runner in the build-worker image, so the platform generator now refuses the profile at generation time with an error that says so, and `examples/scale-1m.toml` uses `hardened-container`, whose pod hardening (RuntimeDefault seccomp, no privilege escalation, all capabilities dropped) is delivered as documented. A build worker that starts with `LEPTOSKIT_CLOUD_BUILDER_SANDBOX_PROFILE` naming a profile it cannot honour — anything other than the default or `hardened-container` — now refuses to start unless `--build-sandbox` or, for the built-in builder, `LEPTOSKIT_CLOUD_BUILDER_SANDBOX_RUNNER` configures a real sandbox, so a hand-edited or stale manifest can no longer silently run tenant builds unsandboxed. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1269](https://github.com/leptoskit/leptoskit/pull/1269)

#### Harden worker sandboxes, desktop plugins, and releases

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1411](https://github.com/leptoskit/leptoskit/pull/1411)

Completed Track D runtime and release hardening across cloud workers, desktop/terminal hosts, Android builds, and infrastructure graph releases:

- **Fail-closed build worker sandboxing (`leptoskit_cloud_worker`, `leptoskit_cloud_platform`)**: `leptoskit-cloud-worker run` for `build` workers now requires an explicit sandbox (`--build-sandbox`, `LEPTOSKIT_CLOUD_BUILDER_SANDBOX_RUNNER`, or a hardened built-in profile) unless `--allow-unsandboxed-builds` is explicitly passed. `external-microvm` fails closed without a sandbox runner in both the worker and `build-app`, hyphen-prefixed sandbox arguments (`--build-sandbox --unshare-pid`) are accepted by clap, and `leptoskit_cloud_platform` emits `LEPTOSKIT_CLOUD_BUILDER_SANDBOX_PROFILE=rootless-buildkit` on rootless build-worker pods.
- **Windows & terminal `PluginHost` wiring (`leptoskit_cli`, `leptoskit_bridge_ffi`)**: Enabled Sync, Worker, and Async Rust plugins on Windows and terminal runners (`HostCapabilities`, `rust_desktop.rs`, `WindowsMain.rs`, `TuiMain.rs`, and `new_project.rs`), removed the obsolete `without_plugins` workaround, and added `PluginHost::has_running` and `PluginHost::pump_changed` for poll-driven runners.
- **Android Studio JBR auto-detection (`leptoskit_cli`)**: `gradle_build` and `gradle_release` automatically detect Android Studio's bundled JetBrains Runtime (macOS, Linux, Windows) when `JAVA_HOME` is unset or invalid without overriding a valid user `JAVA_HOME`.
- **Strict graph approvals & ordered dependency activation (`leptoskit_cli`)**: Implemented `--policy strict` Ed25519 quorum verification (`--approval`, `--approval-trust`, independent pins, TOCTOU recheck before activation) and deterministic topological host/unit dependency activation (`ordering.rs` + `unit_order` enforcement in `instances.py`).

## [0.4.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.4.0) (2026-12-02)

### Features

#### Cloud metering, Stripe meter exports and auto-sleep

_Owner:_ Ifiok Jr. · _Introduced in:_ [3ad256a](https://github.com/leptoskit/leptoskit/commit/3ad256a811904d4ae20c3c677bd4587d911fa149) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

- **Default price catalogue & unit-economics cost model (`leptoskit_cloud_platform`)**: adds `pricing.rs` with a validated USD price catalogue covering `hobby`, `pro`, and `team` plans and all 15 `Meter` codes, plus a unit-economics cost model across Launch, Growth, Scale, and Hyperscale tiers, exposed via `leptoskit-cloud-platform catalogue` and `leptoskit-cloud-platform cost-model [--json]`.
- **Complete resource metering (`leptoskit_cloud`)**: extends status-report metering to record `database_storage_mb_months`, `egress_mb`, and dedicated Postgres `database_hours_{s,m,l}` with persisted sub-unit carries on `environment_statuses`, and extends `jobs::sweep` to meter prorated `object_storage_mb_months` (with sub-unit carry in `meter_states`) and idempotent high-water `custom_hostname_months`.
- **Stripe Billing Meter Events (`leptoskit_cloud`, `leptoskit_cloud_app`)**: adds `Payments::report_meter_event` / `Stripe::report_meter_event` (`POST /v1/billing/meter_events` with `Idempotency-Key`), `LEPTOSKIT_CLOUD_STRIPE_METER_EVENTS`, the `meter_exports` table, and periodic idempotent delta exports during `jobs::sweep`. When metered billing is configured, paid organisations can raise their spend cap past the plan default.
- **Automatic spend-cap & downgrade sleep enforcement (`leptoskit_cloud_runtime`, `leptoskit_cloud`, `leptoskit_cloud_worker`)**: adds `Runtime::suspend` (scaling Deployments to 0 and deleting managed autoscalers on `Sleep`, or tearing down compute workloads on `Hibernate`, without touching managed databases or PVCs), `JobKind::SuspendEnvironment`, `Placement::{suspended_reason, suspended_at}`, automatic sleep/auto-resume enforcement on spend caps and plan downgrades, and SQLite + Postgres `metered_billing_and_suspension` migrations.

#### Add multi-cluster scaling profiles and build isolation

_Owner:_ Ifiok Jr. · _Introduced in:_ [bfde4a3](https://github.com/leptoskit/leptoskit/commit/bfde4a342d39c8432c2af9e6bf549874f6efc10c) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

Adds multi-cluster placement controls, configurable high-density platform scaling profiles, and build worker sandboxing, remote caching, and static web asset offload across LeptosKit Cloud:

- **`leptoskit_cloud`:** `ClusterFacts` adds backwards-compatible `max_environments`, `cpu_capacity_millis`, `memory_capacity_mib`, `draining`, `weight` (default `100`, `1..=10_000`), and `ingress_domain` with validation and audit summaries. `choose_cluster` skips draining and full clusters (`placed >= max_environments`) and distributes new environments by exact weighted utilization (ties to oldest `created_at`), while existing placements on draining/full clusters continue deploying. `WebAssets` adds a backwards-compatible `Offloaded` variant for content-hashed static asset manifests.
- **`leptoskit_cloud_platform`:** Adds optional `[scaling]` (`invite_only`, `control_plane_db_max_connections`, `hibernation_after_days`, `traefik_daemonset`, `traefik_replicas`, `cloudflared_{replicas,memory_mib,cpu_millis}`, `keda_interceptor_{replicas,max_replicas}`, `cluster_worker_{replicas,concurrency}`, `build_worker_replicas`, `build_sandbox_profile`, `notifications_shards`, `sysctl_tuning`) and `[edge].multi_cluster` while leaving baseline `launch.toml`/`growth.toml` manifests unchanged when omitted. Replaces the hardcoded 240-node cluster ceiling with dynamic capacity derived from `private_cidr` (`/24` -> 240, `/20` -> 4,080, `/16` -> 65,520), emits `/etc/sysctl.d/99-leptoskit-scale.conf` when `sysctl_tuning = true`, and adds `examples/scale-1m.toml`.
- **`leptoskit_cloud_worker`:** `build-app` adds `--sandbox-runner` (`LEPTOSKIT_CLOUD_BUILDER_SANDBOX_RUNNER`) for direct non-shell execution under an external sandbox/microVM wrapper, remote OCI registry and S3/R2 `BuildKit` cache flags (`--cache-registry-ref`, `--cache-s3-{bucket,endpoint,region}`), and symlink-safe deterministic SHA-256 static web asset discovery/staging (`--web-assets-dir`, `--web-assets-staging-dir`, `--web-assets-prefix`).

#### Multi-cluster routing, sharded Postgres, and verify

_Owner:_ Ifiok Jr. · _Introduced in:_ [23e2249](https://github.com/leptoskit/leptoskit/commit/23e224929eb38a221408e089ef0d87f2147d05c2)

LeptosKit Cloud now wires multi-cluster edge routing and multi-shard shared Postgres end-to-end across the control plane, cluster worker, and platform generator:

- **Multi-cluster edge routing (`ClusterFacts.ingress_domain`):** Clusters registering an `ingress_domain` (such as `eu-eu-2.apps.example.com`) automatically assign new placements hostnames beneath that domain, predict the same hostname in `preview_release`, return `ingress_domain` as the custom-domain CNAME target, and refuse tenants attempting to attach hostnames equal to or beneath any registered cluster's `ingress_domain`.
- **Multi-shard shared Postgres (`ClusterPostgres.shards`):** Operators can declare up to 63 additional shared CNPG shards per cluster. New shared databases are deterministically distributed across the primary server and configured shards, remain pinned to their shard across redeploys, lease the shard's PgBouncer/Postgres address, refuse removing in-use shards via `set_cluster_facts`, and propagate shard names to release, backup, restore, and destroy jobs.
- **Cluster worker shard wiring & platform manifests:** `leptoskit-cloud-worker run` adds `--postgres-shard` and `--postgres-shard-ca` (reading per-shard administrator URIs from `LEPTOSKIT_CLOUD_WORKER_POSTGRES_URL_<SHARD>` so secrets never appear in process arguments) and routes provisioning, backups, restores, drops, and storage-quota metering to the owning shard. `leptoskit-cloud-platform` wires shard secrets, CA mounts, arguments, and `up` readiness waits automatically when `[postgres].shards > 1`.
- **Live-cluster operator acceptance harness:** `leptoskit-cloud-platform verify` checks live node readiness, `RuntimeClass`, `ValidatingAdmissionPolicy`, baseline `NetworkPolicy` objects, operator CRDs, KEDA HTTP interceptor, every CNPG shard and pooler, control plane, workers, and an optional disposable `--probe-isolation` gVisor pod, outputting plain text or `--json`.

#### Run the notifications hub on platform clusters

_Owner:_ Ifiok Jr. · _Introduced in:_ [d4f1c23](https://github.com/leptoskit/leptoskit/commit/d4f1c236b3130b7c7a9266215fc44b66fdc4054a) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`[workers] notifications_image` makes `leptoskit-cloud-platform` run each cluster's notifications hub: the `leptoskit-notifications` namespace with `Deployment/hub` and `Service/hub` on port 8080, a policy that admits the apps' namespaces on that port only, and the cluster worker told where the hub is.

The hub pairs itself from `LEPTOSKIT_CLOUD_NOTIFICATIONS_PAIRING_CODE` with `--url` and `--name` while its state isn't paired. Its image, `leptoskit-cloud-notifications`, is built from the worker's Dockerfile, and its binary ships with each release.

#### Add Postgres PgBouncer pooling, quotas, and dedicated DBs

_Owner:_ Ifiok Jr. · _Introduced in:_ [2c00ec2](https://github.com/leptoskit/leptoskit/commit/2c00ec278440fbd77c105eadb7c135b04e599c95) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

Adds connection pooling, horizontal sharding, per-tenant disk quota enforcement, and dedicated managed Postgres (`s`/`m`/`l`) support across LeptosKit Cloud:

- **`leptoskit_cloud_platform`:** `[postgres]` now configures a CloudNativePG PgBouncer `Pooler` (`[postgres.pooler]`, enabled by default with `transaction` mode, 2 instances, `max_client_conn = 2000`, `default_pool_size = 25`, `max_db_connections = 50`), `tenant_storage_limit_mib` (default `1024`, forwarded to `cluster-worker` via `--postgres-storage-limit-mib`), and `shards` (`1..=64`) to emit additional shard CNPG `Cluster`, `ScheduledBackup`, and `Pooler` manifests (`shared-2`, ..., `shared-N`).
- **`leptoskit_cloud_runtime`:** `Observed` gains backwards-compatible optional `database_bytes` and `egress_bytes` telemetry fields. `ReleaseSpec` gains an optional `database: Option<DedicatedDatabase>` (`s`/`m`/`l`), rendering in-namespace CloudNativePG `Cluster/db`, `Pooler/db-pooler`, `Secret/db-credentials`, `NetworkPolicy/allow-dedicated-database`, and `LimitRange` ephemeral-storage defaults with `Quota::for_release` accounting. `DatabaseAccess` adds optional `pooler_port`.
- **`leptoskit_cloud`:** `ClusterPostgres` adds optional `pooler_host`, `pooler_port`, `dedicated_supported`, `dedicated_storage_class`, and `shared_storage_limit_mib`. App `DATABASE_URL` routes through `pooler_host`/`pooler_port` while worker admin and hosted notifications retain direct `host` access. Managed Postgres processes automatically receive `LEPTOSKIT_DB_MAX_CONNECTIONS` (`4` direct shared, `8` pooled shared, `20`/`40`/`80` dedicated `s`/`m`/`l`) unless overridden. Dedicated Postgres tiers (`s`/`m`/`l`) plan and lease `DATABASE_URL` (via `db-pooler:5432`) plus `LEPTOSKIT_DB_PASSWORD` when `dedicated_supported` is enabled, and `DatabaseStep` carries `storage_limit_bytes` and `dedicated`.
- **`leptoskit_cloud_worker`:** `Postgres` adds single-DB and single-query batch size metering (`measure_database_bytes`, `measure_all_database_bytes`), read-only toggling (`set_read_only`), and `enforce_storage_quota`. `ClusterRole::report_all` populates `Observed::database_bytes`, flips over-quota shared databases read-only (`default_transaction_read_only = on`), and restores read-write once back within quota, controlled by `--postgres-storage-limit-mib` (default `1024`, `0` = unlimited). Dedicated database releases skip shared-server provisioning.

#### Add cloud backups, egress metering, and CDN asset offload

_Owner:_ Ifiok Jr. · _Introduced in:_ [0eb7d37](https://github.com/leptoskit/leptoskit/commit/0eb7d37bafde53ad211ab73615c3e912cd325ad9)

Completes three LeptosKit Cloud cluster/build worker and platform capabilities:

- **Managed Postgres backups and restores (`leptoskit_cloud_worker`):** implements `BackupDatabase` (`pg_dump --format=custom --no-owner --no-privileges` with streaming `max_bytes` abort and atomic `.meta.json` ownership/SHA-256 sidecars) and `RestoreDatabase` (ownership + checksum verification, safety backup before restore, locked-down staging restore via `pg_restore`, connection termination + atomic database rename swap with rollback on failure) across both local directory storage (`--backup-dir`) and SigV4 S3/R2 buckets (`--backup-s3-*`), plus expired-backup pruning and destroy cleanup.
- **Real pod network egress telemetry (`leptoskit_cloud_runtime`, `leptoskit_cloud_worker`, `leptoskit_cloud_platform`):** populates `Observed::egress_bytes` from an optional Prometheus/Traefik exposition scrape URL (`--egress-metrics-url` / `Cluster::with_egress_metrics_url`) with automatic fallback to deduplicated kubelet `/api/v1/nodes/{node}/proxy/stats/summary` queries (including interface-level `txBytes` fallback and graceful `None` degradation), and adds `nodes/proxy` + `nodes/stats` read access to `worker_rbac`.
- **Static web-asset SigV4 offload and CDN routing (`leptoskit_cloud_worker`, `leptoskit_cloud_platform`):** adds `--web-assets-s3-*` flags and concurrency-bounded AWS SigV4 `HEAD`-deduplicated immutable `PUT` uploads with accurate `Content-Type` / `Content-Encoding` headers in `build-app`, plus `object_storage.web_assets_public_url` validation, Traefik `/pkg/*` CDN offload manifests, build-worker offload environment wiring, and OpenTofu `cloudflare_r2_custom_domain` generation.

#### Publish cloud CLI crates and prebuilt release binaries

_Owner:_ Ifiok Jr. · _Introduced in:_ [e47b3de](https://github.com/leptoskit/leptoskit/commit/e47b3de2192792651b71741c9094b14cf49492be) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

- Registers `leptoskit_cloud_platform` (`leptoskit-cloud-platform`), `leptoskit_cloud_worker` (`leptoskit-cloud-worker`), and `leptoskit_cloud_app` (`leptoskit-cloud-control`) in `monochange.toml` and removes `publish = false` so all three crates version and publish with the main release group.
- Adds `[package.metadata.binstall]` to all three crates and extends `.github/workflows/publish.yml` to build, archive, upload, and provenance-attest prebuilt binaries for all release targets alongside `leptoskit` and `lk`.
- Bundles the console's two Latin font subsets inside `crates/leptoskit_cloud_app/assets/fonts/` so `leptoskit_cloud_app` packages cleanly for crates.io.
- Updates `lk cloud <name>` missing-binary hints to recommend `cargo binstall` and `cargo install`.

### Fixes

#### Automate Cloud provisioning, rollouts, and access setup

_Owner:_ Ifiok Jr. · _Introduced in:_ [9dc4d27](https://github.com/leptoskit/leptoskit/commit/9dc4d2763b96714f5d67a5c75b626c06d9ad9880)

- `leptoskit-cloud-platform up` now runs OpenTofu inside each generated `<out>/<region>/<cluster>` directory (where `main.tf.json` is written), resolves Hetzner Cloud public IPs from `tofu output -json`, transfers each generated `<region>/<cluster>/<node>.sh` script over SSH, and waits on the generated workload kind (`Deployment` or `StatefulSet`) for `cluster-worker` and optional `build-worker`.
- `setup/scripts/deploy_cloud_release.sh` and the namespaced RBAC manifests (`cloud_release_rbac.yaml`, `cloud_release_rbac_notifications.yaml`) now auto-detect and roll both `Deployment` and scaled `StatefulSet` workloads for `cluster-worker`, `build-worker`, and the notifications `hub`, and support automatic post-rollout `https://<LEPTOSKIT_CLOUD_ORIGIN>/readyz` verification (`LK_DEPLOY_VERIFY_READYZ=1`).
- `.github/workflows/deploy-cloud-release.yml` now verifies `/readyz` on live production rollouts and exposes a `preflight_only` workflow dispatch input (`LK_DEPLOY_PREFLIGHT=1`) for server-side dry-runs on the deployment runner.
- Added `setup/scripts/bootstrap_cloud_release_access.sh` to automate one-time workload/Secret discovery, RBAC application, mTLS client certificate and self-contained kubeconfig issuance, positive/negative `kubectl auth can-i` checks, optional 1Password `LeptosKit` vault population, and optional `LEPTOSKIT_DEPLOY_RUNNER` configuration.

- **Promote the bootstrap operator once per database.** With `LEPTOSKIT_CLOUD_BOOTSTRAP_OPERATOR_EMAIL` set, `leptoskit-cloud-control` makes that address an operator while the database has never had one. Before, it did so again at every start or `migrate` that found no operator, so revoking that address was undone by the next start. The promotion now stops once the audit log holds an `operator.bootstrap` or `operator.grant` entry, so `operator revoke` stays final. `operator revoke` says so when it removes the configured address and no operator remains. _Owner:_ Ifiok Jr. · _Introduced in:_ [a53a454](https://github.com/leptoskit/leptoskit/commit/a53a4542f7ffd915ae725ede071581ebb9891300) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### The control plane's sweeper runs with several replicas

_Owner:_ Ifiok Jr. · _Introduced in:_ [1dc5cd4](https://github.com/leptoskit/leptoskit/commit/1dc5cd4261a10990a6b1a49726698cca5f276ed6) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

A control plane generated with two or more `[control_plane] replicas` was deployed with `LEPTOSKIT_CLOUD_SWEEPER=false`. A Deployment gives that value to every replica, so none of them ran the background sweeper: a worker's expired lease was not taken back, and expired archives and logs were not deleted. The generated manifest now sets the variable to `true` whatever the replica count. The sweeper already lets one replica sweep at a time with a Postgres advisory lock, and `LEPTOSKIT_CLOUD_SWEEPER=false` still switches it off.

The documentation of `LEPTOSKIT_CLOUD_SWEEPER` in `leptoskit_cloud_app` no longer says to set it to `false` on secondary replicas. The `run_sweeper` setting's documentation in `leptoskit_cloud` no longer tells operators to set it to `false` on secondary replicas.

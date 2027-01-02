# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.6.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.6.0) (2027-01-02)

### Features

#### Let apps on LeptosKit Cloud check their Postgres server

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1753](https://github.com/leptoskit/leptoskit/pull/1753)

An app that uses `leptoskit_db` now connects to the managed Postgres of a LeptosKit Cloud cluster. It checks the server's certificate, which CloudNativePG signs with an authority of the cluster's own. Nothing told the app of that authority, so it stopped at startup with `InvalidCertificate(UnknownIssuer)`.

For a process with `DATABASE_URL`, `PGSSLROOTCERT` names the authority's certificate file. The default is `/etc/leptoskit/postgres-ca/ca.crt`. If an app already mounts a volume there or above it, the worker uses a free directory instead. `leptoskit_db` and libpq read it by themselves. A process that sets `PGSSLROOTCERT` itself keeps its own.

CloudNativePG renews the authority about a week before its 90 days are over. For a dedicated database, running apps get the new file by themselves. For the shared one, operators bring it in: `leptoskit-cloud-platform update` copies it to the cluster's worker, which gives it to running apps without a deployment. A cluster that isn't updated in that week needs `Secret/cluster-worker-postgres-ca` copied from `Secret/shared-ca` again. Otherwise clients that check the authority's own dates, such as libpq, refuse to connect once the old one ends.

The certificate of a server behind a pooler is now good for the pooler's name too. Operators apply the platform's addons once to add it. CloudNativePG issues the new certificate without a restart.

#### Add platform-witnessed verifiable deployments for LeptosKit Cloud.

These are the parts: LeptosKit Cloud accepts `[cloud.verify]` but does not act on it yet, so a deploy ignores the settings:

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1800](https://github.com/leptoskit/leptoskit/pull/1800)

- `[cloud.verify]` configuration (`enabled`, `mode`, `repository`, `require_reproducible`, public-only `egress_allowlist`, `transparency_log`) with regenerated JSON schemas.
- `CloudAttestation`, `VerificationBundle`, and explicit fail-closed `CloudVerificationMachine` in `leptoskit_cloud::verify`, plus edge-owned `CloudWitnessService` and `/.well-known/leptoskit/*` witness/transparency Axum routes in `leptoskit_cloud::server::verify`.
- Signed in-toto SLSA v1 provenance generation and `--verified` / `--witness-key-file` worker build mode in `leptoskit_cloud_worker`.
- Egress CIDR allowlist `NetworkPolicy` enforcement (`allow-egress-allowlist`) and digest-pinned `verified_release_admission_policy` in `leptoskit_cloud_runtime`.

- **Isolate analytics databases by environment.** The Cloud worker can provision and remove a private analytics database for each environment. Rotating its login ends previous sessions. Application jobs cannot back up, restore, or change quotas on these databases. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1986](https://github.com/leptoskit/leptoskit/pull/1986)

### Fixes

#### Give each environment its own managed analytics tenant

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #2013](https://github.com/leptoskit/leptoskit/pull/2013)

The control plane can now assign environments to a shared analytics collector on their cluster. Each environment gets its own database name, password and token, sealed for its organisation. The collector pairs as a worker with the new `analytics` role. It asks `analytics_tenants` what changed, and reports each tenant's state and event count with `report_analytics`.

The owner's collection choices, verified domains, replaced credentials and project transfers reach the collector without a deployment. A tenant stays assigned after its app drops the service, so stored events still expire. Event counts are never charged for.

No cluster runs the collector yet, so apps keep the analytics service they have today.

#### Keep hand-added Postgres authorities, and name conflicts

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1828](https://github.com/leptoskit/leptoskit/pull/1828)

LeptosKit Cloud now gives apps the certificate authority of their Postgres server. If someone had already added `PGSSLROOTCERT` to an app's running Deployment, every deployment after that was refused with "the environment already holds a different release". The app now keeps the authority it was given on the cluster, and the deployment's log says who set it and that LeptosKit will not update it when the server's authority changes. Nothing set by hand is overwritten.

Any other change made on the cluster that a release would undo still refuses the release. The error now names the object, the fields, and what set them, and never what is in them:

```text
Deployment/app is in conflict: something else has set fields that this release sets too. Contact LeptosKit Cloud support with this message: `.spec.replicas` belongs to `kubectl-edit`
```

`RuntimeError::Conflict` now carries the `object` and the `reason`, and `Applied` lists what a release left as it was in `kept`.

#### Give the cluster worker the permissions its releases need

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1943](https://github.com/leptoskit/leptoskit/pull/1943)

LeptosKit Cloud's cluster worker reads a Deployment before it releases over a Postgres authority that was added by hand, and before it starts a suspended app again. Its role in the cluster didn't allow that read, so those deployments failed with "the credentials do not allow it". The role also didn't allow the worker to create objects, which Kubernetes asks for when a release has an object the environment doesn't have yet. It now allows both. Update the platform to apply the role.

A call the cluster refuses now says which permission is missing:

```text
the runtime refused the call: the worker's role does not allow it to get `deployments` in `apps`. Contact LeptosKit Cloud support with this message
```

`RuntimeError::Forbidden` now carries the `reason`.

#### CodePush caching and Cloud bandwidth and scrape perf

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1902](https://github.com/leptoskit/leptoskit/pull/1902)

Cuts bandwidth, round-trips, redundant I/O, and database query fan-out across CodePush update delivery and LeptosKit Cloud control plane, console, runtime, and worker components:

- **`leptoskit_codepush`**: Switches `index.json` to compact JSON with strong SHA-256 `ETag` / `If-None-Match` `304 Not Modified` responses, precompressed `.br`/`.gz` serving, and isolated metadata-poll vs binary-download concurrency limits; adds conditional `304` polling, persistent `ureq::Agent` reuse, bounded gzip decoding, `(len, mtime)` verified-bundle poll caching, and single-pass verification on clients; advertises `delta_bases` to skip wasted 404 delta probes, caches `ReleaseStore` metadata in memory, and uses `Bucket::head` for publish deduplication.
- **`leptoskit_cloud` and `leptoskit_cloud_app`**: Mounts `leptoskit_axum::compression_layer()` on the control-plane and console SSR routers, enables `reqwest` Brotli/Gzip decompression, gzip-compresses S3 log chunks with backward-compatible magic-byte decoding and 16-way concurrent S3 `PUT`/`GET`/`DELETE`, replaces N+1 queries across operator/token/billing/cluster endpoints with batched `in_list` lookups and aggregate/projected archive totals, and adds `ETag`/`304`/`Cache-Control` caching to `/.well-known/leptoskit-cloud` and OCI manifest responses.
- **`leptoskit_cloud_runtime` and `leptoskit_cloud_worker`**: Adds tick-scoped singleflight Prometheus and kubelet scrape caching so cluster-wide metrics are fetched and parsed once per tick instead of once per environment, parallelizes K8s `observe_inner` `LIST` calls and pod log reads while reusing observed pods, enables `reqwest` Brotli/Gzip decompression, and parallelizes S3 backup inspection and pruning.

#### Apps without a Dockerfile go live on Cloud again

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1786](https://github.com/leptoskit/leptoskit/pull/1786)

With `lk` 0.5.2, an app without a Dockerfile of its own was built on LeptosKit Cloud but never started. The generated Dockerfile ended with `USER app`, and Kubernetes can't tell from a name that a container doesn't run as root. It ends with the user's number now. Cloud also writes that number for you when a Dockerfile creates its user with one, so a Dockerfile you generated earlier works as it is.

An image that runs as root, or names a user Cloud can't look up, fails its deployment at once and says what to change. It had waited ten minutes first.

`lk cloud deploy` prints each line of the build log once. While a release rolled out, it printed the last page again every two seconds.

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-27)

### Features

#### Run Cloud builds apart from their worker

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1529](https://github.com/leptoskit/leptoskit/pull/1529)

With the `rootless-buildkit` profile, a build worker's pod runs in a user namespace of its own and has two containers. The new `leptoskit-cloud-worker serve-builds` runs builds in one, with the projects' caches and no credentials; the worker keeps its key and credentials in the other, and reaches it with `build-app --daemon <socket>`. Each step of a build has its own processes and can't see the worker.

Deploy this release's builder image, run the generated bootstrap script again on every node that runs builds, then apply the manifests. The script has the node's kubelet give such a pod the 131,072 ids it needs, and a build worker that doesn't have them refuses to start and says so.

#### Keep build caches and update the build worker's BuildKit

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1528](https://github.com/leptoskit/leptoskit/pull/1528)

The build worker image includes everything rootless BuildKit needs to run a build, and moves from BuildKit 0.19.0 to 0.35.2. The built-in builder now keeps each project's own BuildKit state between its builds, so a source change no longer recompiles every dependency. `--build-cache-max-mib` limits it.

A Dockerfile's `# syntax=` line may name only `docker/dockerfile`. Processes a build leaves running are ended before the next job starts.

#### Deploy apps that use PostGIS or pgvector to LeptosKit Cloud

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1621](https://github.com/leptoskit/leptoskit/pull/1621)

An app whose migrations run `CREATE EXTENSION IF NOT EXISTS postgis`, `vector` or `pgrouting` now deploys to LeptosKit Cloud without help from the cluster's operator, on a cluster whose Postgres image has them. Only a superuser may create these extensions, so the first migration used to fail.

`lk cloud deploy` reads the extensions from `[db].migrations`, and the cluster worker creates them as the administrator before the app starts. They go in a schema named `extensions` that the app's role can use but not change, on the database's search path. An extension that was added by hand stays where it is.

Backups of such a database can be restored too. `lk cloud db restore` used to fail on the extension, and now creates it in the new copy first.

#### Let Cloud store app images itself

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1560](https://github.com/leptoskit/leptoskit/pull/1560)

LeptosKit Cloud now stores the images of your apps itself, in place of a separate image registry. A new project can be deployed as soon as it exists. Before, its first deployment failed with `403 Forbidden` when the cluster's registry didn't know the project, and only someone with access to the cluster could fix that.

The build worker hands each image over to the control plane, layer by layer and without a registry login, and sends only the layers the project doesn't have. A cluster pulls the image from the control plane's own address with a login that opens that project's images and nothing else.

**For operators:** a control plane that names the platform's Zot in `LEPTOSKIT_CLOUD_REGISTRY` switches when it is updated, with no change to its settings. Update the control plane, then the cluster worker, then the build worker: builds wait for a worker that can hand images over. Apps keep pulling the image they run from Zot until they are deployed again.

- To keep pushing to a registry of your own, set `LEPTOSKIT_CLOUD_IMAGES=registry`. A registry outside the cluster is still used without it.
- In the platform's configuration, `[registry] kind = "cloud"` runs no registry. Keep `kind = "zot"` until every environment has been deployed again.
- `ControlConfig::registry` is now an `Option`: `None` has the control plane store images.
- A build command of your own finds `image_layout` in its input: write the image there as an OCI layout and push nothing.
- Deploy every environment again before you remove a key from `LEPTOSKIT_CLOUD_VAULT_KEYS`, as its image login comes from the newest one.

### Fixes

#### Have a release update the whole Cloud cluster

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1617](https://github.com/leptoskit/leptoskit/pull/1617)

A release can now bring a LeptosKit Cloud cluster its settings, chart versions and node setup along with its images, so nothing is left to apply by hand. Add `[updates]` to the platform's configuration and run `leptoskit-cloud-platform up` once. From then on, `setup/scripts/release_cloud.sh`, which the deploy workflows run, has the cluster update itself before it rolls the images out.

- **What a release may do:** start a copy of a Job template the cluster keeps, and say which release it wants. The access that changes the cluster never leaves it.
- **What happens first:** the cluster tries every setting without applying it, and looks for the Secrets it needs. If something is refused or missing, nothing changes.
- **When something goes wrong:** a workload that doesn't become ready goes back to what it ran before, and a node whose setup fails gets its files back.
- **Private images:** `image_pull_secret` names the Secret that pulls them.
- **Versions:** the ones in `[addons]` can be left out, and then follow the release.

It also fixes clusters set up from generated files:

- `up` waits for the resources a chart brings, where it stopped on a new cluster before.
- Traefik's chart accepts its values, and the connection pooler its pods.
- The control plane trusts its database's certificate and gets its mail settings.
- The workers and the notifications hub can write their state.
- A node's setup no longer stops at the check of its SSH settings after a restart.

`UpOptions` has a new field, `declaration`: the text of the configuration.

- **Say why a cloud worker stopped.** A worker that ends with an error now leaves it as its container's termination message, so `kubectl get pod` shows why it keeps restarting. The scripts that update a cloud name every container that isn't running, and fail an update after which a worker doesn't keep running. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1744](https://github.com/leptoskit/leptoskit/pull/1744)

## [0.5.1](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.1) (2026-12-14)

### Changed

- **No package-specific changes were recorded; `leptoskit_cloud_worker` was updated to 0.5.1 as part of group `release`.**

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-12)

### Features

#### Support monorepo contexts, Dockerfiles, and services

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1458](https://github.com/leptoskit/leptoskit/pull/1458)

- Add optional `[cloud] context` and `[cloud] dockerfile` settings to `leptoskit.toml`, automatic Cargo workspace root detection for nested workspace crates, and app-scoped `.leptoskitignore` merging (`archive::pack_with_app_ignore`) when packing from a parent build context.
- Detect `rust-toolchain.toml` / `rust-toolchain` channels and propagate `[serve] port`, `app_dir`, `dockerfile`, and `toolchain` in `AppFacts` to control-plane build jobs and `leptoskit-cloud-worker build-app`.
- Add `[services.<name>] share_database = true` so `first-party` companion services can share the app's managed Postgres database (`DATABASE_URL` and pool cap `LEPTOSKIT_DB_MAX_CONNECTIONS`).
- Propagate per-service `env`, custom public `routes`, `port`, and `/app/services/<name>` commands into `ReleaseSpec`, along with cloud-managed `PORT`, `LEPTOSKIT_PUBLIC_ORIGIN`, `LEPTOSKIT_SERVICE_NAME`, `LEPTOSKIT_SERVICE_ADDR`, `LEPTOSKIT_APP_URL`, and `LEPTOSKIT_SERVICE_<NAME>_URL` variables.
- Validate `[cloud]` configuration, project slug collisions, and custom domain collisions across workspace apps in `lk workspace check` and report `cloud_project` in `lk workspace explain`.

#### Harden worker sandboxes, desktop plugins, and releases

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1411](https://github.com/leptoskit/leptoskit/pull/1411)

Completed Track D runtime and release hardening across cloud workers, desktop/terminal hosts, Android builds, and infrastructure graph releases:

- **Fail-closed build worker sandboxing (`leptoskit_cloud_worker`, `leptoskit_cloud_platform`)**: `leptoskit-cloud-worker run` for `build` workers now requires an explicit sandbox (`--build-sandbox`, `LEPTOSKIT_CLOUD_BUILDER_SANDBOX_RUNNER`, or a hardened built-in profile) unless `--allow-unsandboxed-builds` is explicitly passed. `external-microvm` fails closed without a sandbox runner in both the worker and `build-app`, hyphen-prefixed sandbox arguments (`--build-sandbox --unshare-pid`) are accepted by clap, and `leptoskit_cloud_platform` emits `LEPTOSKIT_CLOUD_BUILDER_SANDBOX_PROFILE=rootless-buildkit` on rootless build-worker pods.
- **Windows & terminal `PluginHost` wiring (`leptoskit_cli`, `leptoskit_bridge_ffi`)**: Enabled Sync, Worker, and Async Rust plugins on Windows and terminal runners (`HostCapabilities`, `rust_desktop.rs`, `WindowsMain.rs`, `TuiMain.rs`, and `new_project.rs`), removed the obsolete `without_plugins` workaround, and added `PluginHost::has_running` and `PluginHost::pump_changed` for poll-driven runners.
- **Android Studio JBR auto-detection (`leptoskit_cli`)**: `gradle_build` and `gradle_release` automatically detect Android Studio's bundled JetBrains Runtime (macOS, Linux, Windows) when `JAVA_HOME` is unset or invalid without overriding a valid user `JAVA_HOME`.
- **Strict graph approvals & ordered dependency activation (`leptoskit_cli`)**: Implemented `--policy strict` Ed25519 quorum verification (`--approval`, `--approval-trust`, independent pins, TOCTOU recheck before activation) and deterministic topological host/unit dependency activation (`ordering.rs` + `unit_order` enforcement in `instances.py`).

### Fixes

#### Name build caches and collections by organisation ID

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1138](https://github.com/leptoskit/leptoskit/pull/1138)

A build worker's caches are now named by the organisation's and project's IDs instead of their slugs: the folder that holds Cargo, sccache and BuildKit state (`tenants/org_<id>/project_<id>`), the remote S3 cache, and the fallback Dockerfile's cache mounts. A slug can be given up and taken by another organisation, and a cache named by it would have handed the new holder the last one's compiled output and private checkouts. `claim` sends the IDs with every build and publish as `tenant`, read from the job's row, so a build queued before a slug changed is named the same as one queued after. A job from a control plane that sends no IDs is still named by its slugs, apart from any ID's.

The upgrade costs each project one cold build on each worker; the caches named by slugs expire as any unused cache does, after 7 idle days by default.

Solana collection is now settled against the organisation ID a quote names. `reserve_solana_collection` and `record_solana_collection` take `organization_id` in place of the `organization` slug, and `lk cloud operator solana collect` sends it, so a slug that changes hands between quoting and recording never moves a payment to another organisation.

#### Remove dead Cloud/RPC code and pre-launch rollout shims

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1408](https://github.com/leptoskit/leptoskit/pull/1408)

- Delete the orphaned `leptoskit_rpc/src/server/effects.rs` legacy stub.
- Remove obsolete pre-launch Cloud rollout shims (`plans::repair_redemptions`, `account::admitted_with`, and `subscriptions::misplaced`), eliminating per-sweep full-table scans over `cloud_grants` and Stripe `billing_accounts` while retaining startup reconciliation (`reconcile_at_start`).
- Delete unused write-only `Org.created_by`, dead `FakeSolanaRpc` helpers (`remove_account`, `account_calls`), unused `Stop::is_stopped`, and redundant `build_server_output` wrapper.
- Unify `leptoskit_cloud_worker` job reporting (`finish_and_clear_job`) and crash-recovery state on per-job `jobs/<job>.{marker,result}.json` files, deleting the legacy single-file state path.
- Remove dead `Deployments`/`Billing` trait-object indirection and `NotAvailableYet`/`Services` allocations in `leptoskit_cloud_app`.

#### Keep tenant Cargo configuration off the build worker's host

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1279](https://github.com/leptoskit/leptoskit/pull/1279)

A cloud build's first step for a project without a Dockerfile, `lk generate deploy --target docker`, now runs under the same sandbox runner as the build steps it precedes, instead of directly on the worker host.

The installed-service fetch inside generation no longer reads the project's `.cargo/config.toml`: resolving a `[services]` entry runs cargo from a directory outside the project, because cargo discovers configuration from the working directory, and a tenant's checked-in configuration names programs cargo executes while resolving (a registry credential provider above all). On your own machine this means fetch resolves from the default registry source: a project-level mirror or credential provider in `.cargo/config.toml` no longer applies to installed-service fetching, while the `--no-deps` metadata reads keep honouring it.

- **Undelivered build sandbox profile is refused.** Setting `scaling.build_sandbox_profile = "external-microvm"` in the platform configuration used to generate build workers that ran tenant builds with no sandbox at all: the generator only emitted a `LEPTOSKIT_CLOUD_BUILDER_SANDBOX_PROFILE` label that no code read, and the runner mechanism the worker understands was never configured. Nothing ships a microVM runner in the build-worker image, so the platform generator now refuses the profile at generation time with an error that says so, and `examples/scale-1m.toml` uses `hardened-container`, whose pod hardening (RuntimeDefault seccomp, no privilege escalation, all capabilities dropped) is delivered as documented. A build worker that starts with `LEPTOSKIT_CLOUD_BUILDER_SANDBOX_PROFILE` naming a profile it cannot honour — anything other than the default or `hardened-container` — now refuses to start unless `--build-sandbox` or, for the built-in builder, `LEPTOSKIT_CLOUD_BUILDER_SANDBOX_RUNNER` configures a real sandbox, so a hand-edited or stale manifest can no longer silently run tenant builds unsandboxed. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1269](https://github.com/leptoskit/leptoskit/pull/1269)
- **A stopped build waits for the unpack it started.** When a deployment was cancelled or its lease lapsed while the worker was still unpacking the source archive, the unpack kept writing after the build had reported stopped, and the cancelled build's directory was left on the worker until it restarted. The worker now waits for the unpack to finish before it tidies up, so a stopped build leaves nothing behind. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1292](https://github.com/leptoskit/leptoskit/pull/1292)
- **Wait for a role's old sessions on password change.** When the worker gives a tenant's database role a new password, it ends the sessions opened with the old one. It now waits up to five seconds for each to exit, as it already did for a database's sessions before a restore. Before, it only signalled them, so a session could still be open after the step reported them ended. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1448](https://github.com/leptoskit/leptoskit/pull/1448)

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

#### Add worker concurrency, batch telemetry, and hibernation

_Owner:_ Ifiok Jr. · _Introduced in:_ [0ac67f4](https://github.com/leptoskit/leptoskit/commit/0ac67f44bbf2ec11dd8324b009a5b858b664f0d7)

Scales the LeptosKit Cloud cluster worker, control-plane telemetry path, idle environment lifecycle, and hosted notifications hub:

- **Concurrent cluster worker (`leptoskit_cloud`, `leptoskit_cloud_worker`, `leptoskit_cloud_app`):** Adds `ShippingSettings.max_cluster_worker_concurrency` (`LEPTOSKIT_CLOUD_MAX_CLUSTER_WORKER_CONCURRENCY`, default `32`, `1..=256`) and backwards-compatible `claim` `max_in_flight` so cluster workers hold multiple leases concurrently across distinct environments while preserving per-environment serialization and keeping build workers strictly single-job. `leptoskit-cloud-worker` adds per-job state files under `jobs/<id>.{marker,result}.json`, `--concurrency` (`LEPTOSKIT_CLOUD_WORKER_CONCURRENCY`, default `16` for cluster workers), and a `Semaphore` + `JoinSet` dispatch loop with graceful in-flight drain.
- **Batched status & metering (`leptoskit_cloud`, `leptoskit_cloud_worker`):** Adds `report_status_batch` (up to `MAX_STATUS_BATCH = 100` environments in one transaction with secret-redaction fast-path) and updates `ClusterRole::report_all` to scrape up to 16 environments concurrently, paginate `cluster_environments`, and submit batched reports with automatic 404 fallback to `report_status`.
- **Zero-footprint idle hibernation (`leptoskit_cloud`, `leptoskit_cloud_app`):** Adds `ShippingSettings.hibernation_after_days` (`LEPTOSKIT_CLOUD_HIBERNATION_AFTER_DAYS`, `0` disables, `1..=3650` enables), queues `SuspendEnvironment` (`Hibernate`) for sleeping zero-replica environments past the threshold during `jobs::sweep` (`Swept.hibernated`), skips hibernated namespaces in `cluster_environments`, and adds `wake_environment` to replay a hibernated environment's saved `ReleaseSpec` while enforcing billing and plan limits.
- **Sharded notifications hub (`leptoskit_cloud`, `leptoskit_cloud_worker`, `leptoskit_cloud_notifications`):** Adds deterministic SHA-256 `shard_for_environment`, optional `shard_index`/`shard_count` parameters on `notification_tenants`, and `--shard-count` / `--shard-index` / `POD_NAME` StatefulSet ordinal derivation on `leptoskit-cloud-notifications`.

#### Cluster worker makes notifications databases

_Owner:_ Ifiok Jr. · _Introduced in:_ [22c2e0e](https://github.com/leptoskit/leptoskit/commit/22c2e0e2a9fe938b58fe8cc9b66c1c0702a55d49) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

A cluster's worker now makes sure of an environment's hosted notifications database, `ntf_` and the environment's ID, with each release that uses its cluster's notifications hub, and drops it with the environment. The database and its role are made and checked as an app's managed database is. The password, leased as `LEPTOSKIT_NOTIFICATIONS_DATABASE_URL`, is used by the worker alone and never given to the release's processes or written into a Secret.

A release bridged to a platform service is refused unless that service is the hub the new `--notifications-namespace`, `--notifications-host` and `--notifications-port` options name, exactly. Without them, every release that names a platform service is refused.

#### Publish cloud CLI crates and prebuilt release binaries

_Owner:_ Ifiok Jr. · _Introduced in:_ [e47b3de](https://github.com/leptoskit/leptoskit/commit/e47b3de2192792651b71741c9094b14cf49492be) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

- Registers `leptoskit_cloud_platform` (`leptoskit-cloud-platform`), `leptoskit_cloud_worker` (`leptoskit-cloud-worker`), and `leptoskit_cloud_app` (`leptoskit-cloud-control`) in `monochange.toml` and removes `publish = false` so all three crates version and publish with the main release group.
- Adds `[package.metadata.binstall]` to all three crates and extends `.github/workflows/publish.yml` to build, archive, upload, and provenance-attest prebuilt binaries for all release targets alongside `leptoskit` and `lk`.
- Bundles the console's two Latin font subsets inside `crates/leptoskit_cloud_app/assets/fonts/` so `leptoskit_cloud_app` packages cleanly for crates.io.
- Updates `lk cloud <name>` missing-binary hints to recommend `cargo binstall` and `cargo install`.

### Fixes

#### Cloud serves notifications from a shared hub

_Owner:_ Ifiok Jr. · _Introduced in:_ [78c0bf4](https://github.com/leptoskit/leptoskit/commit/78c0bf47afd1e2e6c741d5d3cb79f0692ef0b985) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

An app that declares `[services.notifications]` with `crate = "leptoskit_notifications"` runs no process for it in LeptosKit Cloud. Its environment becomes a tenant of its cluster's notifications hub, a worker of the new role `notifications`:

- `lk cloud deploy` reports the service as `hosted = "notifications"`, with whether the app forwards identity. The build worker builds nothing for it.
- A deployment makes the tenant once: a database of its own, `ntf_` and the environment's ID, on the cluster's Postgres server, and a token the app and the hub share, both sealed in the vault. A cluster without a hub or a Postgres server refuses the deployment as `notifications_unavailable`.
- The release bridges to the hub as a platform service, routes `/_leptoskit/services/notifications/` on every hostname to it when the service is public, and gives the app `LEPTOSKIT_SERVICE_NOTIFICATIONS_URL`, `_IDENTITY` and, leased with the release, `_TOKEN`. The cluster's worker is leased the database's address as `LEPTOSKIT_NOTIFICATIONS_DATABASE_URL`.
- Push credentials and settings are the service's own `LEPTOSKIT_NOTIFICATIONS_*` names, set as secrets or variables. They are exempt from the reserved prefix, never given to the app's processes, and changing one reloads the tenant on the hub without a deployment.
- The hub asks for its cluster's tenants with `notification_tenants`, is given each changed one's values (recorded in `notification_leases` first), and reports how each is doing and how many pushes each sent with `report_notifications`. Pushes are the new meter `notification_pushes`.
- `notifications` tells anyone who can view the project the tenant's state, which providers have settings, and the project's pushes this month.

#### Invite-only launch mode and control-plane scaling controls

_Owner:_ Ifiok Jr. · _Introduced in:_ [9885c2a](https://github.com/leptoskit/leptoskit/commit/9885c2ad26b99a71175efffd1779f43e6332638d) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

- **Invite-only launch mode (`LEPTOSKIT_CLOUD_INVITE_ONLY=true`)**: adds `cloud_invites` and `cloud_grants` tables (SQLite and Postgres migrations), operator RPCs (`issue_cloud_invite`, `cloud_invites`, `revoke_cloud_invite`), person redemption (`redeem_cloud_invite`), and `lk cloud invite redeem <code>` with redacted error handling. When enabled, uninvited accounts see `admitted: false` from `whoami`, receive `403 invite_required` on other operations until they redeem an invite code (`lki_<8hex>_<32hex>`) or accept an organisation invitation, and operators remain unconditionally admitted.
- **High-concurrency control-plane scaling**: shards the in-memory `Throttle` across 64 hash-partitioned buckets, exposes `LEPTOSKIT_CLOUD_DB_MAX_CONNECTIONS` (default 32 on Postgres, 1..=512), `LEPTOSKIT_CLOUD_RATE_LIMIT_*` overrides, and `LEPTOSKIT_CLOUD_SWEEP_BATCH` / `LEPTOSKIT_CLOUD_SWEEP_INTERVAL_SECONDS` settings.
- **Worker hot-path optimizations**: replaces the 3N+1 query loop in `cluster_environments` with chunked batched lookups (skipping `removing` placements) and backwards-compatible keyset pagination (`after`, `limit`), and adds a fast path in `report_status` that skips vault decryption on clean heartbeats with no logs or failure diagnostics while preserving authorization and full secret redaction whenever diagnostic text is present.

#### Add the cloud notifications hub

_Owner:_ Ifiok Jr. · _Introduced in:_ [abe023c](https://github.com/leptoskit/leptoskit/commit/abe023cd7fd875aff9cb3098439359bed61bd26e) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`leptoskit-cloud-notifications` serves the hosted notifications of every environment on one cluster. It runs from a worker paired for the `notifications` role. Each round, it asks the control plane which tenants changed, and opens each tenant's database, migrated, with that tenant's token and push settings. It drops the tenants it is told to, and reports how each tenant is doing and how many pushes each one's providers accepted.

The hub serves a tenant's `/_leptoskit/services/notifications/` routes in two ways: by the tenant's hostname, for the edge, and under `/t/<tenant>/`, for the app's own calls.

The worker's control-plane client gains `notification_tenants` and `report_notifications`.

The notifications service keeps a ledger of accepted pushes, `push_acceptances`, written with each acceptance. It names no person, so `forget_person` and retention leave it, and the retention sweep deletes its rows after 90 days. A host that meters pushes counts it. Run the new migration before deploying. The service's settings wrapper now passes the callers' socket leases and limits through, so a lease the app's callers set expires a socket as it does without settings.

#### Run the notifications hub on platform clusters

_Owner:_ Ifiok Jr. · _Introduced in:_ [d4f1c23](https://github.com/leptoskit/leptoskit/commit/d4f1c236b3130b7c7a9266215fc44b66fdc4054a) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`[workers] notifications_image` makes `leptoskit-cloud-platform` run each cluster's notifications hub: the `leptoskit-notifications` namespace with `Deployment/hub` and `Service/hub` on port 8080, a policy that admits the apps' namespaces on that port only, and the cluster worker told where the hub is.

The hub pairs itself from `LEPTOSKIT_CLOUD_NOTIFICATIONS_PAIRING_CODE` with `--url` and `--name` while its state isn't paired. Its image, `leptoskit-cloud-notifications`, is built from the worker's Dockerfile, and its binary ships with each release.

#### Rotate notifications credentials when a worker is revoked

_Owner:_ Ifiok Jr. · _Introduced in:_ [188e2b9](https://github.com/leptoskit/leptoskit/commit/188e2b93aa068084af3ef2791751026d83ee9465) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

Revoking a cluster's worker or its notifications hub now gives every hosted notifications tenant on that cluster a new database password and token. The next deployment applies them: until then, the hub accepts the old and the new values, and the `notifications` summary reports `rotating`.

`ServiceCallers::forwarded_identity` can now be called more than once, so a service accepts people forwarded with either token while its token is being replaced.

When the cluster's worker sets a notifications tenant's database password, it now ends that role's other sessions, so a connection made with the old password doesn't outlive it. Its Postgres administrator needs superuser access or the `pg_signal_backend` role.

#### A build worker's shared build cache is bounded

_Owner:_ Ifiok Jr. · _Introduced in:_ [e5fee56](https://github.com/leptoskit/leptoskit/commit/e5fee56762346d7604212ec733e30dcd273bca21) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

A build worker keeps each project's build cache on one volume that every organisation whose builds run on the worker shares. Nothing capped a cache and nothing removed another project's, so one build with a large layer could fill the volume, and every organisation's next build then failed for want of space until someone deleted directories by hand.

Now a cache export larger than `--build-cache-max-mib` is removed once its build has succeeded. Before each build, the caches of other projects that no build has used for `--build-cache-idle-days` are removed, then the least recently used until no more than `--build-cache-max-used-percent` of the volume is taken. A build never removes the cache of the project it builds, and no build's result changes: a build whose cache was removed is only slower next time.

- **Keep concurrent release jobs running through journal cleanup.** The cluster worker now removes its empty job journal directory only when no assignments are active. Finishing one job can no longer remove the directory while another job is syncing its marker removal. _Owner:_ Ifiok Jr. · _Introduced in:_ [d642408](https://github.com/leptoskit/leptoskit/commit/d6424088b00701637a131e5f0312683a60d3ed47)

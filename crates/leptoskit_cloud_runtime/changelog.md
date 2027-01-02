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

#### Keep hand-added Postgres authorities, and name conflicts

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1828](https://github.com/leptoskit/leptoskit/pull/1828)

LeptosKit Cloud now gives apps the certificate authority of their Postgres server. If someone had already added `PGSSLROOTCERT` to an app's running Deployment, every deployment after that was refused with "the environment already holds a different release". The app now keeps the authority it was given on the cluster, and the deployment's log says who set it and that LeptosKit will not update it when the server's authority changes. Nothing set by hand is overwritten.

Any other change made on the cluster that a release would undo still refuses the release. The error now names the object, the fields, and what set them, and never what is in them:

```text
Deployment/app is in conflict: something else has set fields that this release sets too. Contact LeptosKit Cloud support with this message: `.spec.replicas` belongs to `kubectl-edit`
```

`RuntimeError::Conflict` now carries the `object` and the `reason`, and `Applied` lists what a release left as it was in `kept`.

#### Add platform-witnessed verifiable deployments for LeptosKit Cloud.

These are the parts: LeptosKit Cloud accepts `[cloud.verify]` but does not act on it yet, so a deploy ignores the settings:

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1800](https://github.com/leptoskit/leptoskit/pull/1800)

- `[cloud.verify]` configuration (`enabled`, `mode`, `repository`, `require_reproducible`, public-only `egress_allowlist`, `transparency_log`) with regenerated JSON schemas.
- `CloudAttestation`, `VerificationBundle`, and explicit fail-closed `CloudVerificationMachine` in `leptoskit_cloud::verify`, plus edge-owned `CloudWitnessService` and `/.well-known/leptoskit/*` witness/transparency Axum routes in `leptoskit_cloud::server::verify`.
- Signed in-toto SLSA v1 provenance generation and `--verified` / `--witness-key-file` worker build mode in `leptoskit_cloud_worker`.
- Egress CIDR allowlist `NetworkPolicy` enforcement (`allow-egress-allowlist`) and digest-pinned `verified_release_admission_policy` in `leptoskit_cloud_runtime`.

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

#### Add confidential-computing RA-TLS session verification and confidential Kubernetes runtime support:

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1802](https://github.com/leptoskit/leptoskit/pull/1802)

- `leptoskit_codepush::verify::attestation`: `wasm32`-compatible `TeeKind` (AMD SEV-SNP, Intel TDX, AWS Nitro, Contrast), `HardwareMeasurement`, `AttestationPolicy`, `AttestationEvidence`, `TlsChannelBinding`, `expected_ratls_report_data`, and explicit fail-closed `AttestedSessionMachine` requiring pinned hardware root verification with zero mock/self-reported approvals.
- `leptoskit_cloud_runtime`: `ConfidentialTee`, `RuntimeProfile`, `Policy::confidential` (enforcing exact TEE `runtimeClassName` match and forbidding gateway-terminating HTTP wake interceptors), Traefik `IngressRouteTCP` TLS pass-through (`tls.passthrough: true`, `HostSNI`, port 443, TCP health probes), `confidential_runtime_class`, and fail-closed `confidential_exec_block_admission_policy` blocking `pods/exec`, `pods/attach`, `pods/portforward`, and `pods/ephemeralcontainers`.
- `leptoskit_cloud_platform`: `confidential_platform_addons` combining the TEE `RuntimeClass` and exec-blocking `ValidatingAdmissionPolicy` for confidential tenant namespaces.
- Updated `docs/agents/verification-plan.md` and `docs/src/guide/30-verifying-releases.md`.

### Fixes

- **The Cloud worker may read pass-through routes.** Every release on LeptosKit Cloud now also looks for `IngressRouteTCP` routes it no longer needs, but the worker's role didn't include that kind. On a cluster that serves web assets from object storage, each release would have been refused. The role now covers every kind the worker manages. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1806](https://github.com/leptoskit/leptoskit/pull/1806)

#### Harden cloud worker RBAC and control-plane isolation

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #2016](https://github.com/leptoskit/leptoskit/pull/2016)

Removes cluster-wide Kubernetes `Secret` read (`list`/`get`/`watch`) permissions from the cluster worker and isolates the control-plane namespace with scoped ingress and worker egress network policies.

- Splits `"secrets"` in `leptoskit_cloud_runtime::kubernetes::worker_rbac` into a write-only rule (`create`, `patch`, `delete`) with no `get`, `list`, or `watch` verbs, and rewrites `Cluster::prune` to delete stale `<process>-secrets` and unused fixed secrets (`db-credentials`, `postgres-ca`, `image-pull`) deterministically without listing Secrets.
- Adds `100.64.0.0/10` and `0.0.0.0/8` (and the remaining non-public IPv4 ranges checked by `is_public_cidr`) to `ClusterProfile::platform_defaults().blocked_egress_cidrs`.
- Removes `leptoskit-cloud-control` from the shared `platform-ingress` mutual-ingress peer group in `leptoskit_cloud_platform`, replacing it with `default-deny-ingress`, scoped `control-ingress` (TCP 8080), `relay-ingress` (TCP 8080), `control-db-ingress` (CNPG Postgres TCP 5432/8000/9127), `kube-system/control-dns`, and an explicit `kube-system/cluster-worker-egress` `NetworkPolicy`.
- Updates `leptoskit-cloud-platform verify` to enforce write-only `secrets` verbs on `ClusterRole/leptoskit-cloud-runtime` and check the new control-plane and worker network policies.

#### Apps without a Dockerfile go live on Cloud again

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1786](https://github.com/leptoskit/leptoskit/pull/1786)

With `lk` 0.5.2, an app without a Dockerfile of its own was built on LeptosKit Cloud but never started. The generated Dockerfile ended with `USER app`, and Kubernetes can't tell from a name that a container doesn't run as root. It ends with the user's number now. Cloud also writes that number for you when a Dockerfile creates its user with one, so a Dockerfile you generated earlier works as it is.

An image that runs as root, or names a user Cloud can't look up, fails its deployment at once and says what to change. It had waited ten minutes first.

`lk cloud deploy` prints each line of the build log once. While a release rolled out, it printed the last page again every two seconds.

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-27)

### Features

#### Start apps faster and keep failed releases serving

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1528](https://github.com/leptoskit/leptoskit/pull/1528)

Every process now has a startup probe that asks once a second for up to five minutes. Releases, and apps that wake from sleep, take traffic as soon as they answer instead of after a fixed five-second delay, and a server that runs a long migration at start-up is no longer restarted by its liveness probe halfway through.

A release now removes the processes, routes, services and secrets it no longer names only once it is ready, so a release that never becomes ready leaves the version before it whole. A rollout also carries on when the Kubernetes API stops answering for a moment.

- **Start a sleeping app before its release goes live.** A release to an app that sleeps when idle now starts it once and waits until it is ready, then lets it sleep again. Before, a sleeping app's release went live without ever running, and a version that couldn't start failed its first visitor. It now fails the deployment, with the reason. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1530](https://github.com/leptoskit/leptoskit/pull/1530)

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

#### Give volume-backed applications time to restore data

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1490](https://github.com/leptoskit/leptoskit/pull/1490)

Cloud Kubernetes deployments with persistent volumes now give non-root containers access through filesystem group 1000 on supported storage drivers. A startup probe allows five minutes for database restore, backup or migration before regular liveness checks begin. Processes without persistent volumes keep their existing groups.

#### Resume suspended environments from zero

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1491](https://github.com/leptoskit/leptoskit/pull/1491)

Suspending an environment scales its Deployments to zero in place, and resuming quickly brings them back from zero. Resume respects external scaling changes and only recovers Deployments this runtime suspended; autoscaled processes return to their configured minimum, while later scale changes update their autoscalers without resetting running replicas.

Suspending also removes managed autoscalers, including when Kubernetes list items omit individual kinds.

## [0.5.1](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.1) (2026-12-14)

### Changed

- **No package-specific changes were recorded; `leptoskit_cloud_runtime` was updated to 0.5.1 as part of group `release`.**

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-12)

### Changed

#### No package-specific changes were recorded; `leptoskit_cloud_runtime` was updated to 0.5.0 as part of group `release`.

## [0.4.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.4.0) (2026-12-02)

### Features

#### Cloud metering, Stripe meter exports and auto-sleep

_Owner:_ Ifiok Jr. · _Introduced in:_ [3ad256a](https://github.com/leptoskit/leptoskit/commit/3ad256a811904d4ae20c3c677bd4587d911fa149) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

- **Default price catalogue & unit-economics cost model (`leptoskit_cloud_platform`)**: adds `pricing.rs` with a validated USD price catalogue covering `hobby`, `pro`, and `team` plans and all 15 `Meter` codes, plus a unit-economics cost model across Launch, Growth, Scale, and Hyperscale tiers, exposed via `leptoskit-cloud-platform catalogue` and `leptoskit-cloud-platform cost-model [--json]`.
- **Complete resource metering (`leptoskit_cloud`)**: extends status-report metering to record `database_storage_mb_months`, `egress_mb`, and dedicated Postgres `database_hours_{s,m,l}` with persisted sub-unit carries on `environment_statuses`, and extends `jobs::sweep` to meter prorated `object_storage_mb_months` (with sub-unit carry in `meter_states`) and idempotent high-water `custom_hostname_months`.
- **Stripe Billing Meter Events (`leptoskit_cloud`, `leptoskit_cloud_app`)**: adds `Payments::report_meter_event` / `Stripe::report_meter_event` (`POST /v1/billing/meter_events` with `Idempotency-Key`), `LEPTOSKIT_CLOUD_STRIPE_METER_EVENTS`, the `meter_exports` table, and periodic idempotent delta exports during `jobs::sweep`. When metered billing is configured, paid organisations can raise their spend cap past the plan default.
- **Automatic spend-cap & downgrade sleep enforcement (`leptoskit_cloud_runtime`, `leptoskit_cloud`, `leptoskit_cloud_worker`)**: adds `Runtime::suspend` (scaling Deployments to 0 and deleting managed autoscalers on `Sleep`, or tearing down compute workloads on `Hibernate`, without touching managed databases or PVCs), `JobKind::SuspendEnvironment`, `Placement::{suspended_reason, suspended_at}`, automatic sleep/auto-resume enforcement on spend caps and plan downgrades, and SQLite + Postgres `metered_billing_and_suspension` migrations.

#### Harden cloud manifests and fix Day-1 platform blockers

_Owner:_ Ifiok Jr. · _Introduced in:_ [29e916b](https://github.com/leptoskit/leptoskit/commit/29e916be038faad465ec62d3fc0e0dff905cfd56) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`ClusterProfile` gains `Serialize`/`Deserialize`, `edge_terminated_custom_domains` (for Cloudflare for SaaS custom domains without cert-manager annotations), `tenant_node_selector` and `tenant_tolerations` (to isolate tenant pods onto dedicated tenant pools), and `tmp_size_limit_mib` (bounding `/tmp` `emptyDir` and container/namespace `ephemeral-storage`). `worker_admission_policy` emits a `ValidatingAdmissionPolicy` restricting cluster-worker mutations to `lk-*` tenant namespaces.

The platform generator fixes CloudNativePG superuser access, `max_connections` (300), and `pg_hba`; renames the KEDA HTTP `HelmChart` to `keda-add-ons-http`; re-enables `metrics-server` and kubelet metrics scraping for CPU HPAs; adds k3s `secrets-encryption`; fixes Cloudflare Tunnel catch-all routing for custom domains and adds an `apps-http01` HTTP-01 `ClusterIssuer` for `cert-manager` mode; keeps Zot cluster-local by default; hardens `cloudflared` and `platform-ingress` allowlist policies; allows ICMP in `nftables`; supports per-node `isolation_platform` overrides and hot/cold S3 backup splits; and fixes hybrid `growth.toml` disk sizing and `advertise-address`.

#### Add Postgres PgBouncer pooling, quotas, and dedicated DBs

_Owner:_ Ifiok Jr. · _Introduced in:_ [2c00ec2](https://github.com/leptoskit/leptoskit/commit/2c00ec278440fbd77c105eadb7c135b04e599c95) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

Adds connection pooling, horizontal sharding, per-tenant disk quota enforcement, and dedicated managed Postgres (`s`/`m`/`l`) support across LeptosKit Cloud:

- **`leptoskit_cloud_platform`:** `[postgres]` now configures a CloudNativePG PgBouncer `Pooler` (`[postgres.pooler]`, enabled by default with `transaction` mode, 2 instances, `max_client_conn = 2000`, `default_pool_size = 25`, `max_db_connections = 50`), `tenant_storage_limit_mib` (default `1024`, forwarded to `cluster-worker` via `--postgres-storage-limit-mib`), and `shards` (`1..=64`) to emit additional shard CNPG `Cluster`, `ScheduledBackup`, and `Pooler` manifests (`shared-2`, ..., `shared-N`).
- **`leptoskit_cloud_runtime`:** `Observed` gains backwards-compatible optional `database_bytes` and `egress_bytes` telemetry fields. `ReleaseSpec` gains an optional `database: Option<DedicatedDatabase>` (`s`/`m`/`l`), rendering in-namespace CloudNativePG `Cluster/db`, `Pooler/db-pooler`, `Secret/db-credentials`, `NetworkPolicy/allow-dedicated-database`, and `LimitRange` ephemeral-storage defaults with `Quota::for_release` accounting. `DatabaseAccess` adds optional `pooler_port`.
- **`leptoskit_cloud`:** `ClusterPostgres` adds optional `pooler_host`, `pooler_port`, `dedicated_supported`, `dedicated_storage_class`, and `shared_storage_limit_mib`. App `DATABASE_URL` routes through `pooler_host`/`pooler_port` while worker admin and hosted notifications retain direct `host` access. Managed Postgres processes automatically receive `LEPTOSKIT_DB_MAX_CONNECTIONS` (`4` direct shared, `8` pooled shared, `20`/`40`/`80` dedicated `s`/`m`/`l`) unless overridden. Dedicated Postgres tiers (`s`/`m`/`l`) plan and lease `DATABASE_URL` (via `db-pooler:5432`) plus `LEPTOSKIT_DB_PASSWORD` when `dedicated_supported` is enabled, and `DatabaseStep` carries `storage_limit_bytes` and `dedicated`.
- **`leptoskit_cloud_worker`:** `Postgres` adds single-DB and single-query batch size metering (`measure_database_bytes`, `measure_all_database_bytes`), read-only toggling (`set_read_only`), and `enforce_storage_quota`. `ClusterRole::report_all` populates `Observed::database_bytes`, flips over-quota shared databases read-only (`default_transaction_read_only = on`), and restores read-write once back within quota, controlled by `--postgres-storage-limit-mib` (default `1024`, `0` = unlimited). Dedicated database releases skip shared-server provisioning.

- **Apply tenant releases through Kubernetes with bounded rollout waits, observed status, logs, safe pruning and namespace deletion.** Align sleep routing and cluster profiles with the platform add-ons and generate the worker's permissions. _Owner:_ Ifiok Jr. · _Introduced in:_ [ce06091](https://github.com/leptoskit/leptoskit/commit/ce06091df4bfe19985bb279678f2776aea1744dd) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **LeptosKit Cloud's runtime crate: a release as data, and the Kubernetes objects that carry it.** `ReleaseSpec` is the whole desired state of one environment — the app and its services with exact image digests, ports, health paths, environment and secret variables, resources, scale, and volumes; the routes; and the policy — with typed validation that refuses a spec no runtime could honor, and a namespace hashed from the organisation, project, and environment ids so no customer-chosen name ever reaches Kubernetes. The `Runtime` trait is the adapter boundary (`apply`, `status`, `logs`, `destroy`), usable as `dyn Runtime`, with a recording fake behind the `testing` feature that validates specs and scripts ready, never-ready, and unavailable rollouts. The `kubernetes` feature builds the release's manifests deterministically: the namespace under the restricted Pod Security profile, quota and limit range, default-deny network policies with the release's doors only, a token-less service account, hardened Deployments, Services, KEDA's HTTP scaled object or a horizontal autoscaler, disruption budgets, and Ingresses with wildcard or cert-manager certificates — refusing, before anything is applied, sleep without the HTTP add-on, cookie stripping a plain Ingress cannot do, a secret with no value, and an issued certificate with no issuer. _Owner:_ Ifiok Jr. · _Introduced in:_ [a66ec54](https://github.com/leptoskit/leptoskit/commit/a66ec5415deb156d6ac5e38f2c3aa29c4e172003) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **A release can route to a service the platform runs.** `ReleaseSpec.platform` names services the platform runs outside the environment, such as its cluster's shared notifications hub. A route may name one instead of a process. The manifests give each a bridge in the environment's namespace, an `ExternalName` Service with the service's port, route to it, and open the namespace's egress to that service's namespace on that port and nothing more of it. A spec without platform services serializes as before, and one written before they existed reads with none. _Owner:_ Ifiok Jr. · _Introduced in:_ [8af1a5d](https://github.com/leptoskit/leptoskit/commit/8af1a5d4bf541ce8291c93badfa7bc5e179be046) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **Reserve one surge pod for every process that rolls, and expose `Quota::for_processes` so control-plane quotas match runtime validation.** Processes with persistent volumes use Recreate and need no surge capacity. _Owner:_ Ifiok Jr. · _Introduced in:_ [ce06091](https://github.com/leptoskit/leptoskit/commit/ce06091df4bfe19985bb279678f2776aea1744dd) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### Add cloud backups, egress metering, and CDN asset offload

_Owner:_ Ifiok Jr. · _Introduced in:_ [0eb7d37](https://github.com/leptoskit/leptoskit/commit/0eb7d37bafde53ad211ab73615c3e912cd325ad9)

Completes three LeptosKit Cloud cluster/build worker and platform capabilities:

- **Managed Postgres backups and restores (`leptoskit_cloud_worker`):** implements `BackupDatabase` (`pg_dump --format=custom --no-owner --no-privileges` with streaming `max_bytes` abort and atomic `.meta.json` ownership/SHA-256 sidecars) and `RestoreDatabase` (ownership + checksum verification, safety backup before restore, locked-down staging restore via `pg_restore`, connection termination + atomic database rename swap with rollback on failure) across both local directory storage (`--backup-dir`) and SigV4 S3/R2 buckets (`--backup-s3-*`), plus expired-backup pruning and destroy cleanup.
- **Real pod network egress telemetry (`leptoskit_cloud_runtime`, `leptoskit_cloud_worker`, `leptoskit_cloud_platform`):** populates `Observed::egress_bytes` from an optional Prometheus/Traefik exposition scrape URL (`--egress-metrics-url` / `Cluster::with_egress_metrics_url`) with automatic fallback to deduplicated kubelet `/api/v1/nodes/{node}/proxy/stats/summary` queries (including interface-level `txBytes` fallback and graceful `None` degradation), and adds `nodes/proxy` + `nodes/stats` read access to `worker_rbac`.
- **Static web-asset SigV4 offload and CDN routing (`leptoskit_cloud_worker`, `leptoskit_cloud_platform`):** adds `--web-assets-s3-*` flags and concurrency-bounded AWS SigV4 `HEAD`-deduplicated immutable `PUT` uploads with accurate `Content-Type` / `Content-Encoding` headers in `build-app`, plus `object_storage.web_assets_public_url` validation, Traefik `/pkg/*` CDN offload manifests, build-worker offload environment wiring, and OpenTofu `cloudflare_r2_custom_domain` generation.

### Fixes

#### Repair the failures blocking the push gate

_Owner:_ Ifiok Jr. · _Introduced in:_ [81054a0](https://github.com/leptoskit/leptoskit/commit/81054a09cf174adcc8509131104b170f42054055) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

Test-only fixes: a missing semicolon in a `leptoskit_cloud_runtime` test that clippy rejects with `semicolon_if_nothing_returned`, the `pushes_paused` field in a `leptoskit_cli` cloud test's notifications fixture, the `lk cloud notifications` help and output snapshots that `leptoskit_cli` was missing or held stale, and the migration count a `leptoskit_notifications` restart test pins, which the push acceptance ledger's migration left behind.

The demo's generation fixture also builds its git repository outside the one a `pre-push` hook names, so the hook's own tests no longer stage into the repository being pushed. Its pinned workspace schema snapshot is refreshed for the notification tenant, lease, and push-acceptance tables that landed after it was pinned.

# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.6.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.6.0) (2027-01-02)

### Features

#### Web push needs no keys on LeptosKit Cloud

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1957](https://github.com/leptoskit/leptoskit/pull/1957)

Each environment with hosted notifications now gets a Web Push key pair of its own when it deploys. You no longer generate one or set any `LEPTOSKIT_NOTIFICATIONS_WEB_PUSH_*` variables, and a pair you already set is still used.

- `browser::EnrollOptions::from_service()` asks the notifications service which public key to subscribe with, wherever the service runs. The new `web_push_key` query answers the same to your server.
- On LeptosKit Cloud, a push provider that is only half set up turns off that provider alone. The inbox and the other providers keep working, and `lk cloud notifications` says what is missing. Before, the whole service stopped for that environment.
- A service you run yourself still refuses to start when a provider is half set up. Its message about `LEPTOSKIT_NOTIFICATIONS_APNS_ENVIRONMENT` no longer repeats the value.
- `PushConfig::each_from_vars` and `PushRuntime::build_each` read each provider on its own, for a host that serves many apps.

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-27)

### Changed

- **No package-specific changes were recorded; `leptoskit_cloud_notifications` was updated to 0.5.2 as part of group `release`.**

## [0.5.1](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.1) (2026-12-14)

### Changed

- **No package-specific changes were recorded; `leptoskit_cloud_notifications` was updated to 0.5.1 as part of group `release`.**

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-12)

### Changed

#### No package-specific changes were recorded; `leptoskit_cloud_notifications` was updated to 0.5.0 as part of group `release`.

## [0.4.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.4.0) (2026-12-02)

### Features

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

#### A free plan's hosted pushes stop at its monthly allowance

_Owner:_ Ifiok Jr. · _Introduced in:_ [3d2887b](https://github.com/leptoskit/leptoskit/commit/3d2887b72737ef9972a8374a5a6d79b24500ff5a) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

When an organisation on a plan that costs nothing has used its plan's `notification_pushes` allowance for the month, LeptosKit Cloud stops its hosted notifications from sending pushes until the next month or until it moves to a paid plan. The inbox, live updates and every other operation keep working, and `lk cloud notifications` says `Pushes are paused`. The pushes a service sends before it hears are free up to the allowance again, so they don't reach the free plan's spend cap and stop deploys; past twice the allowance they are priced and reach it, as before. A free plan that lists no `notification_pushes` allowance is billed as before. The price itself is the operator's catalogue: for example 10,000 pushes a month on every plan, then 10 cents per 1,000 on paid plans.

The control plane's `notification_tenants` answer gains `paused`, the cluster's tenants whose pushes are stopped, and the `notifications` summary gains `pushes_paused`; both default to empty and `false`. The hub stops and starts each tenant's pushes on its answer without reopening it.

`leptoskit_notifications` gains `service::push::Paused`, a switch on `service::push::Push` that a server's runner can flip while it runs. While it is on, each push is skipped with the new delivery reason `paused`, and `send_test` is refused with a `400`. Code that builds `Push` by hand adds `paused: Paused::default()`.

#### Rotate notifications credentials when a worker is revoked

_Owner:_ Ifiok Jr. · _Introduced in:_ [188e2b9](https://github.com/leptoskit/leptoskit/commit/188e2b93aa068084af3ef2791751026d83ee9465) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

Revoking a cluster's worker or its notifications hub now gives every hosted notifications tenant on that cluster a new database password and token. The next deployment applies them: until then, the hub accepts the old and the new values, and the `notifications` summary reports `rotating`.

`ServiceCallers::forwarded_identity` can now be called more than once, so a service accepts people forwarded with either token while its token is being replaced.

When the cluster's worker sets a notifications tenant's database password, it now ends that role's other sessions, so a connection made with the old password doesn't outlive it. Its Postgres administrator needs superuser access or the `pg_signal_backend` role.

#### Add worker concurrency, batch telemetry, and hibernation

_Owner:_ Ifiok Jr. · _Introduced in:_ [0ac67f4](https://github.com/leptoskit/leptoskit/commit/0ac67f44bbf2ec11dd8324b009a5b858b664f0d7)

Scales the LeptosKit Cloud cluster worker, control-plane telemetry path, idle environment lifecycle, and hosted notifications hub:

- **Concurrent cluster worker (`leptoskit_cloud`, `leptoskit_cloud_worker`, `leptoskit_cloud_app`):** Adds `ShippingSettings.max_cluster_worker_concurrency` (`LEPTOSKIT_CLOUD_MAX_CLUSTER_WORKER_CONCURRENCY`, default `32`, `1..=256`) and backwards-compatible `claim` `max_in_flight` so cluster workers hold multiple leases concurrently across distinct environments while preserving per-environment serialization and keeping build workers strictly single-job. `leptoskit-cloud-worker` adds per-job state files under `jobs/<id>.{marker,result}.json`, `--concurrency` (`LEPTOSKIT_CLOUD_WORKER_CONCURRENCY`, default `16` for cluster workers), and a `Semaphore` + `JoinSet` dispatch loop with graceful in-flight drain.
- **Batched status & metering (`leptoskit_cloud`, `leptoskit_cloud_worker`):** Adds `report_status_batch` (up to `MAX_STATUS_BATCH = 100` environments in one transaction with secret-redaction fast-path) and updates `ClusterRole::report_all` to scrape up to 16 environments concurrently, paginate `cluster_environments`, and submit batched reports with automatic 404 fallback to `report_status`.
- **Zero-footprint idle hibernation (`leptoskit_cloud`, `leptoskit_cloud_app`):** Adds `ShippingSettings.hibernation_after_days` (`LEPTOSKIT_CLOUD_HIBERNATION_AFTER_DAYS`, `0` disables, `1..=3650` enables), queues `SuspendEnvironment` (`Hibernate`) for sleeping zero-replica environments past the threshold during `jobs::sweep` (`Swept.hibernated`), skips hibernated namespaces in `cluster_environments`, and adds `wake_environment` to replay a hibernated environment's saved `ReleaseSpec` while enforcing billing and plan limits.
- **Sharded notifications hub (`leptoskit_cloud`, `leptoskit_cloud_worker`, `leptoskit_cloud_notifications`):** Adds deterministic SHA-256 `shard_for_environment`, optional `shard_index`/`shard_count` parameters on `notification_tenants`, and `--shard-count` / `--shard-index` / `POD_NAME` StatefulSet ordinal derivation on `leptoskit-cloud-notifications`.

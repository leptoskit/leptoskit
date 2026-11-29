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

#### Invite-only launch mode and control-plane scaling controls

_Owner:_ Ifiok Jr. · _Introduced in:_ [9885c2a](https://github.com/leptoskit/leptoskit/commit/9885c2ad26b99a71175efffd1779f43e6332638d)

- **Invite-only launch mode (`LEPTOSKIT_CLOUD_INVITE_ONLY=true`)**: adds `cloud_invites` and `cloud_grants` tables (SQLite and Postgres migrations), operator RPCs (`issue_cloud_invite`, `cloud_invites`, `revoke_cloud_invite`), person redemption (`redeem_cloud_invite`), and `lk cloud invite redeem <code>` with redacted error handling. When enabled, uninvited accounts see `admitted: false` from `whoami`, receive `403 invite_required` on other operations until they redeem an invite code (`lki_<8hex>_<32hex>`) or accept an organisation invitation, and operators remain unconditionally admitted.
- **High-concurrency control-plane scaling**: shards the in-memory `Throttle` across 64 hash-partitioned buckets, exposes `LEPTOSKIT_CLOUD_DB_MAX_CONNECTIONS` (default 32 on Postgres, 1..=512), `LEPTOSKIT_CLOUD_RATE_LIMIT_*` overrides, and `LEPTOSKIT_CLOUD_SWEEP_BATCH` / `LEPTOSKIT_CLOUD_SWEEP_INTERVAL_SECONDS` settings.
- **Worker hot-path optimizations**: replaces the 3N+1 query loop in `cluster_environments` with chunked batched lookups (skipping `removing` placements) and backwards-compatible keyset pagination (`after`, `limit`), and adds a fast path in `report_status` that skips vault decryption on clean heartbeats with no logs or failure diagnostics while preserving authorization and full secret redaction whenever diagnostic text is present.

#### Publish cloud CLI crates and prebuilt release binaries

_Owner:_ Ifiok Jr. · _Introduced in:_ [e47b3de](https://github.com/leptoskit/leptoskit/commit/e47b3de2192792651b71741c9094b14cf49492be)

- Registers `leptoskit_cloud_platform` (`leptoskit-cloud-platform`), `leptoskit_cloud_worker` (`leptoskit-cloud-worker`), and `leptoskit_cloud_app` (`leptoskit-cloud-control`) in `monochange.toml` and removes `publish = false` so all three crates version and publish with the main release group.
- Adds `[package.metadata.binstall]` to all three crates and extends `.github/workflows/publish.yml` to build, archive, upload, and provenance-attest prebuilt binaries for all release targets alongside `leptoskit` and `lk`.
- Bundles the console's two Latin font subsets inside `crates/leptoskit_cloud_app/assets/fonts/` so `leptoskit_cloud_app` packages cleanly for crates.io.
- Updates `lk cloud <name>` missing-binary hints to recommend `cargo binstall` and `cargo install`.

### Fixes

- **Promote the bootstrap operator once per database.** With `LEPTOSKIT_CLOUD_BOOTSTRAP_OPERATOR_EMAIL` set, `leptoskit-cloud-control` makes that address an operator while the database has never had one. Before, it did so again at every start or `migrate` that found no operator, so revoking that address was undone by the next start. The promotion now stops once the audit log holds an `operator.bootstrap` or `operator.grant` entry, so `operator revoke` stays final. `operator revoke` says so when it removes the configured address and no operator remains. _Owner:_ Ifiok Jr. · _Introduced in:_ [a53a454](https://github.com/leptoskit/leptoskit/commit/a53a4542f7ffd915ae725ede071581ebb9891300)

#### Console pages can't be framed by another site

_Owner:_ Ifiok Jr. · _Introduced in:_ [81054a0](https://github.com/leptoskit/leptoskit/commit/81054a09cf174adcc8509131104b170f42054055)

The console sent no `frame-ancestors` policy with its pages, so a site on the console's own domain could show a console page inside a frame. Tenant apps are served on the apps domain, and nothing keeps that domain off the console's site: the example configurations put both on `example.com`. A browser then sends the console's session cookie to the framed page, and one click inside the frame approves a terminal on `/device`, signs out a device on `/account`, or resets an organisation's spend cap.

Every page the console answers with now carries `Content-Security-Policy: frame-ancestors 'none'`, with `X-Content-Type-Options: nosniff` and `Referrer-Policy: no-referrer`, so a browser refuses to draw the page in a frame. The pages the control plane answers itself, which the console's own middleware never sees, get `frame-ancestors 'none'` too, added to a policy the page already sets.

#### The control plane's sweeper runs with several replicas

_Owner:_ Ifiok Jr. · _Introduced in:_ [1dc5cd4](https://github.com/leptoskit/leptoskit/commit/1dc5cd4261a10990a6b1a49726698cca5f276ed6)

A control plane generated with two or more `[control_plane] replicas` was deployed with `LEPTOSKIT_CLOUD_SWEEPER=false`. A Deployment gives that value to every replica, so none of them ran the background sweeper: a worker's expired lease was not taken back, and expired archives and logs were not deleted. The generated manifest now sets the variable to `true` whatever the replica count. The sweeper already lets one replica sweep at a time with a Postgres advisory lock, and `LEPTOSKIT_CLOUD_SWEEPER=false` still switches it off.

The documentation of `LEPTOSKIT_CLOUD_SWEEPER` in `leptoskit_cloud_app` no longer says to set it to `false` on secondary replicas. The `run_sweeper` setting's documentation in `leptoskit_cloud` no longer tells operators to set it to `false` on secondary replicas.

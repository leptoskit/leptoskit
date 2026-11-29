---
"leptoskit_cloud": minor
"leptoskit_cloud_runtime": minor
"leptoskit_cloud_platform": minor
"leptoskit_cloud_worker": minor
"leptoskit_cloud_app": minor
---

# Cloud metering, Stripe meter exports and auto-sleep

- **Default price catalogue & unit-economics cost model (`leptoskit_cloud_platform`)**: adds `pricing.rs` with a validated USD price catalogue covering `hobby`, `pro`, and `team` plans and all 15 `Meter` codes, plus a unit-economics cost model across Launch, Growth, Scale, and Hyperscale tiers, exposed via `leptoskit-cloud-platform catalogue` and `leptoskit-cloud-platform cost-model [--json]`.
- **Complete resource metering (`leptoskit_cloud`)**: extends status-report metering to record `database_storage_mb_months`, `egress_mb`, and dedicated Postgres `database_hours_{s,m,l}` with persisted sub-unit carries on `environment_statuses`, and extends `jobs::sweep` to meter prorated `object_storage_mb_months` (with sub-unit carry in `meter_states`) and idempotent high-water `custom_hostname_months`.
- **Stripe Billing Meter Events (`leptoskit_cloud`, `leptoskit_cloud_app`)**: adds `Payments::report_meter_event` / `Stripe::report_meter_event` (`POST /v1/billing/meter_events` with `Idempotency-Key`), `LEPTOSKIT_CLOUD_STRIPE_METER_EVENTS`, the `meter_exports` table, and periodic idempotent delta exports during `jobs::sweep`. When metered billing is configured, paid organisations can raise their spend cap past the plan default.
- **Automatic spend-cap & downgrade sleep enforcement (`leptoskit_cloud_runtime`, `leptoskit_cloud`, `leptoskit_cloud_worker`)**: adds `Runtime::suspend` (scaling Deployments to 0 and deleting managed autoscalers on `Sleep`, or tearing down compute workloads on `Hibernate`, without touching managed databases or PVCs), `JobKind::SuspendEnvironment`, `Placement::{suspended_reason, suspended_at}`, automatic sleep/auto-resume enforcement on spend caps and plan downgrades, and SQLite + Postgres `metered_billing_and_suspension` migrations.

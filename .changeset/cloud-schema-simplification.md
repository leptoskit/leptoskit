---
leptoskit_cloud: patch
---

# Simplify LeptosKit Cloud schema and prune stale rows

Consolidated seven fragmented control-plane tables into two unified tables
(`org_metering_state` and `cloud_admissions`) and inlined single-row billing
state onto `billing_accounts` and `meter_exports`, yielding a net reduction
of 5 tables and 18 dead or duplicate columns across both SQLite and Postgres
with lossless data-preserving forward migrations:

- **Schema & Query Simplification**: Merged `log_usage` + `meter_states` into
  `org_metering_state` (with `ON DELETE CASCADE` to eliminate orphan log-usage
  rows), merged `cloud_grants` + `waitlist_entries` into `cloud_admissions`,
  collapsed 6 `billing_accounts.solana_*` columns into `solana` JSON (reusing
  indexed `subscription`), inlined `subscription_reconcile_holds` and
  `pending_export_periods` onto `billing_accounts`, and inlined
  `pending_meter_exports` onto `meter_exports.pending`.
- **Performance & Indexing**: Added missing indexes on
  `billing_accounts(subscription)`, `payment_events(organization_id)`, and
  `worker_pairings(expires_at)`; eliminated 2 extra queries per `billing::usage`
  call and collapsed Solana collection event persistence from 3 round-trips
  to 1 atomic insert.
- **Bounded Growth**: Added sweeper pruning for expired `worker_pairings`
  (> 24h) and terminal `jobs` (> 30d).

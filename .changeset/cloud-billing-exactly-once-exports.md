---
"leptoskit_cloud": minor
---

# Make Stripe usage export exactly-once and report charges

Stripe Billing Meter Events are now persisted to `pending_meter_exports` before calling Stripe and retried with the exact same idempotency identifier, delta, and timestamp until confirmed, preventing lost acknowledgements from double-billing.

Failed exports and start-up reconciliation holds (`subscription_reconcile_holds`) are stored in the database and carry their original month in `pending_export_periods`, so UTC midnight rollovers clamp timestamps inside the closed month and standby leaders honor holds across handoffs.

`UsageBill` adds `recorded_overage` and `estimated` so the `usage` report shows recorded Stripe exports (including pre-grant R2 overage) and Solana collection receipts, keeps cap usage in `over` without billing unbillable plans (`hobby`, grant months, or fixed-allowance subscriptions) into `total`, and labels recomputed amounts as estimates. SQLite and Postgres migrations include a forward repair backfilling `grant_months` from `plan_grants.created_at`.

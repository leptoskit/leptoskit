---
leptoskit_rpc: patch
leptoskit_cloud: patch
leptoskit_cloud_worker: patch
leptoskit_cloud_app: patch
---

# Remove dead Cloud/RPC code and pre-launch rollout shims

- Delete the orphaned `leptoskit_rpc/src/server/effects.rs` legacy stub.
- Remove obsolete pre-launch Cloud rollout shims (`plans::repair_redemptions`, `account::admitted_with`, and `subscriptions::misplaced`), eliminating per-sweep full-table scans over `cloud_grants` and Stripe `billing_accounts` while retaining startup reconciliation (`reconcile_at_start`).
- Delete unused write-only `Org.created_by`, dead `FakeSolanaRpc` helpers (`remove_account`, `account_calls`), unused `Stop::is_stopped`, and redundant `build_server_output` wrapper.
- Unify `leptoskit_cloud_worker` job reporting (`finish_and_clear_job`) and crash-recovery state on per-job `jobs/<job>.{marker,result}.json` files, deleting the legacy single-file state path.
- Remove dead `Deployments`/`Billing` trait-object indirection and `NotAvailableYet`/`Services` allocations in `leptoskit_cloud_app`.

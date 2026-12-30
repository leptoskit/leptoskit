---
leptoskit_axum: patch
leptoskit_query: patch
---

# Add fast PR performance benchmarks and regression reports

Add deterministic `verify_bench` (`leptoskit_axum`) and `reactive_query_bench` (`leptoskit_query`) benchmark runners to lock in verification audit/crypto/receipt latency, reactive graph speed, and wire/cache byte budgets on every pull request. Optimize `.github/workflows/performance.yml` with zero-checkout PR classification, shallow base worktrees, shared single-compile Cargo target directories, `main` cache warming, and two-phase progressive sticky PR reporting that surfaces advisory performance and bandwidth regressions unmistakably while preserving mergeability.

---
leptoskit_cli: patch
---

Clarify linked LeptosKit Cloud shipping guidance in the embedded `lk skill` and Cloud docs:

- Distinguish `lk cloud link` (writes `[cloud]` in `leptoskit.toml` only) from automatic deployment; linked repos ship through their configured branch/merge flow and release CI when present, otherwise through an explicit `lk cloud deploy` from the merged checkout (Cloud does not deploy from Git pushes yet).
- Document checking `lk cloud --help` and subcommand help, supported deploy/status/deployments/logs/rollback commands, verifying the newest deployment is live and checking `lk cloud status` readiness before any health claim, preserving a prior live release, and rolling back only for an unhealthy or wrong live release when a prior live deployment exists.
- State that app agents must not request Kubernetes access, patch cluster resources, or administer managed Postgres directly; store secret values in Cloud secrets (never the repo or `leptoskit.toml`), document managed Postgres `PGSSLROOTCERT` handling, and escalate unresolved platform issues through Cloud with safe deployment evidence.
- Add reusable blind-agent eval scenarios with scoring and failure criteria in `docs/agents/cloud-agent-evals.md` (normal merge, failed rollout, misleading proposed infra fix, managed database CA, app bug, unconfigured CI).

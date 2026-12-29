---
"leptoskit_cli": patch
---

# Explain Cloud-managed rollout conflicts instead of blaming the app

When a release fails rolling out because the environment's cluster already holds a different release, `lk cloud deploy` now reports it as a Cloud-managed rollout conflict rather than an app startup failure. It keeps the previous live deployment's status accurate, points to `lk cloud status` and `lk cloud deployments` with the same target flags, and refers persistent conflicts to LeptosKit Cloud support with the deployment number, without advising an app fix, a redeploy, or a rollback.

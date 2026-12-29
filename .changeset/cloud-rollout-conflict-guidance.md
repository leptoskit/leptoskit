---
"leptoskit_cli": patch
---

# Explain Cloud-managed rollout conflicts instead of blaming the app

When a release fails rolling out with a Cloud-managed rollout conflict, `lk cloud deploy` now reports it as a rollout conflict rather than an app startup failure. It keeps the previous live status accurate, points to `lk cloud status` and `lk cloud deployments` with the same target flags, and refers persistent conflicts to LeptosKit Cloud support with the deployment number, without advising an app fix, a redeploy, or a rollback.

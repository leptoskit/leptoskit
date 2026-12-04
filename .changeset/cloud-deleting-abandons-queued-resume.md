---
"leptoskit_cloud": patch
---

# Deleting an environment abandons its queued resume release

Deleting an environment, or its project, while its wake-from-hibernation release was still waiting for a cluster worker left that release queued forever. Every claim the cluster's worker made then failed on the environment's already-deleted deployment, so no job on that cluster — of any organisation on it — could start again until an operator repaired the database by hand. The removal now abandons the queued release (and a queued suspend) the way it already abandoned queued backups and publishes, and a release claim whose deployment has since been removed fails that release cleanly instead of failing the claim.

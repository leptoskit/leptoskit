---
"leptoskit_cloud": minor
"leptoskit_cloud_worker": patch
---

# Give each environment its own managed analytics tenant

The control plane can now assign environments to a shared analytics collector on their cluster. Each environment gets its own database name, password and token, sealed for its organisation. The collector pairs as a worker with the new `analytics` role. It asks `analytics_tenants` what changed, and reports each tenant's state and event count with `report_analytics`.

The owner's collection choices, verified domains, replaced credentials and project transfers reach the collector without a deployment. A tenant stays assigned after its app drops the service, so stored events still expire. Event counts are never charged for.

No cluster runs the collector yet, so apps keep the analytics service they have today.

---
"leptoskit_cloud_runtime": patch
---

# Resume suspended environments from zero

Suspending an environment scales its Deployments to zero in place, and resuming quickly brings them back from zero. Resume respects external scaling changes and only recovers Deployments this runtime suspended; autoscaled processes return to their configured minimum, while later scale changes update their autoscalers without resetting running replicas.

Suspending also removes managed autoscalers, including when Kubernetes list items omit individual kinds.

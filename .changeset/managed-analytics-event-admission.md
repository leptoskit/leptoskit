---
"leptoskit_analytics": patch
---

# Limit event traffic per Cloud analytics collector

Each collector instance for an environment accepts 200 events per second with a burst of 2,000 by default. Client and server events share this budget across JSON and binary requests. Replicas have independent budgets. Responses count dropped events in `rate_limited`. The managed writer caps its queue budget at 4 MiB and respects smaller limits.

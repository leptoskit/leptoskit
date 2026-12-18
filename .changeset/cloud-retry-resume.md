---
"leptoskit_cloud": patch
---

# Retry failed Cloud environment resumes

Cloud keeps a spend-cap or plan-limit suspension recorded until the live release is ready. If a wake fails, the next sweep checks both limits before trying again. Repeated failures delay further attempts by 15 minutes.

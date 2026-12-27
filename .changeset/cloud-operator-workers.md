---
"leptoskit_cli": minor
---

# See whether a cloud's workers are working

`lk cloud operator workers` lists the workers paired with a cloud and when each last asked for work, and `lk cloud operator jobs` lists what waits for them:

```sh
lk cloud operator workers
lk cloud operator jobs
```

A running worker asks all the time, so one that hasn't for a few minutes is stopped or can't reach the cloud. A deployment that no build worker picked up now points operators to this list.

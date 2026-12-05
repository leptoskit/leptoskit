---
"leptoskit_cloud": patch
"leptoskit_cloud_platform": patch
---

# Sharded notifications hubs pair every shard with one code

`issue_pairing` takes `uses` for the `notifications` role, so one code pairs one worker per hub shard (up to 64, the most shards a cluster runs) instead of only the first shard that asks. The platform's sharded render names that count in the `hub-pairing` requirement it asks the operator to issue, and every hub pod now receives its `StatefulSet` pod name as `POD_NAME`, which is the variable `leptoskit-cloud-notifications` reads its shard index from. Unsharded codes pair once, as before.

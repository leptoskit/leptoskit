---
"leptoskit_notifications": patch
---

# An erasure holds the service's own jobs back

`forget_person` now leaves each erased person a marker that the `wake_send`, `wake_batch`, `wake_local`, and `fanout_send` jobs check inside their write, so a wake or a fanout batch still in flight when the erasure commits writes no notification or wake row for the person again; the deferred `forget_rows` erasure also ends by taking the person's wake row back. The marker holds the person's identifier and nothing else, and it goes when a genuine act names the person again: a topic subscription, person attributes, a push enrollment, a category preference, or a send that names them. The service's migrations gain the `forgotten_people` table, so apps apply a migration — the service does it on start from its embedded migrations; an app running its own database generates one with `lk db migration create`.

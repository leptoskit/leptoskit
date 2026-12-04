---
"leptoskit_notifications": minor
---

# Send to everyone except the people a condition matches

`SendTarget::EveryoneExcept(condition)` reaches every person in the service's registry except the ones the condition matches, as `!(condition)` would judge them: a device predicate leaves out devices, not people. The condition is one `SendTarget::Condition` would take. It walks the whole registry like `SendTarget::Everyone`, and it is as loud: `launch_campaign` and `create_recurrence` refuse it without `broadcast: true`, and `SendTarget::is_broadcast()` says which targets need that. Send lists name it with `TargetKind::EveryoneExcept` and the condition. No migration.

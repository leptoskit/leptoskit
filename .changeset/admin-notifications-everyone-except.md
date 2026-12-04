---
"leptoskit_admin": minor
"leptoskit_admin_pages": minor
---

# Compose a notification to everyone except some people

In the notification composer, a sentence made only of _unless_ clauses ("Everyone, unless subscribed to `terms.accepted` or whose plan is free") now saves as `SendTarget::EveryoneExcept`, and so does a condition written by hand as one `!( … )` around the whole. It is a broadcast whatever it counts to: the meter says it needs the broadcast role, and sending needs that role, a fresh sign-in and the count typed. The Workings, the copied Rust, the send list and the results say who it leaves out.

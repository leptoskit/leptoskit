---
"leptoskit_admin": minor
"leptoskit_admin_pages": minor
---

# Notifications Workings and Copy as Rust in the admin

The notification composer has a Workings drawer with five stations, Write, Address, Check, Fan out and Deliver, each showing the draft's real values as the admin's server saved it: the `SendSpec` and `SendTarget` as Rust, which index the fanout walks, the service's checks and each provider's bytes, the batches and devices, and the launch call. It is drawn again after each save, with what changed washed mint. Each card has a mint tab to its station.

The review card shows the Workings in five lines and the `Send` launching makes as Rust, from `leptoskit_admin_pages::send_code`, which writes `call_as_app(leptoskit_notifications::Send { … })` with every field, `options` included. A send's results page shows the Workings of what was sent.

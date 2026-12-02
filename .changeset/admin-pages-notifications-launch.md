---
"leptoskit_admin_pages": minor
---

# The composer's delivery, test, and review cards

`Draft` gains `delivery` (`Delivery`: the `DeliveryFields` with `When`, the zones to pick from, the earliest time, your devices) and `sending` (`Sending`: whether your account may send and broadcast). `Ledger` gains `cancel`, set for a scheduled campaign that may be cancelled.

`compose_save` takes an optional `delivery`. New typed operations: `compose_devices`, `compose_test` (answering `TestOutcome`s), `compose_check` (answering `Checked`), `compose_launch` (answering `Launched`) and `compose_cancel`, with the matching `Compose` methods. The shell now draws the confirm sheet on the Notifications, results and composer pages, so Archive on the send list asks as it should.

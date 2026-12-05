---
"leptoskit_notifications": patch
---

# Cancelling a finished scheduled send stops its pushes

Cancelling a scheduled send whose audience took more than one batch to write handed its rows to a background job and left the send reading `complete` until that job ran: a push round that started in between delivered the send the app had just cancelled. The cancel now marks the send `cancelled` in its own transaction, so `send_status` answers `cancelled` from that moment and no push round delivers any of it, whatever the background job still owes. A send part of whose audience has already seen it still cancels only what hasn't been seen, as before.

---
"solana_kit_leptoskit": patch
---

# Publish `solana_kit_leptoskit` with LeptosKit

`solana_kit_leptoskit` now depends on the Solana Kit SDK from crates.io (0.2.2+, which includes the Android Kotlin wallet sources) instead of a pinned git revision, and joins the lockstep LeptosKit release group so its version follows LeptosKit on every release. A one-time 0.4.0 backfill publishes `solana_kit_leptoskit` 0.4.0 for LeptosKit 0.4.0 users.

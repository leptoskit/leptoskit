---
"leptoskit": minor
"leptoskit_bridge": minor
"leptoskit_bridge_ffi": minor
"leptoskit_cli": patch
---

# Guard app-wide recovery across mobile scenes

On iOS and Android, call `leptoskit::guest::rollout::capture_recovery` before saving or reconciling all scenes. Pass the captured receipt to `saved_or_recovered_with` only after the save is durable. A new grant invalidates the receipt even if the operation finishes during the save. Capture again and reconcile the newer work before acknowledging it.

An older host cannot acknowledge a guarded save. An explicitly disabled host returns `RecoveryCapture::Disabled`. Keep `saved_or_recovered` for single-owner flows that exclude new grants through acknowledgement.

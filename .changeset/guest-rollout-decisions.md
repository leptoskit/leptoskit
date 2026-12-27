---
"leptoskit": minor
"leptoskit_bridge": minor
"leptoskit_bridge_ffi": minor
"leptoskit_cli": patch
---

# Check mobile rollout decisions from a Wasm guest

On iOS and Android, `leptoskit::guest::rollout` lets an app check for a signed deadline, protect an operation before it starts and acknowledge recovery after saving. An explicit disabled reply keeps the app's existing flow. A missing or failed host cannot grant new sensitive work. Cancelling a wait or closing the guest never clears the hold on updates.

---
"leptoskit_codepush": minor
"leptoskit_bridge_ffi": patch
"leptoskit_cli": patch
---

# Show a download notice only while an update is eligible

The iOS and Android hosts recheck a staged release without consuming the app's one-time rollout prompts. The notice stays hidden during protected work and snoozes. Dismissing a download hides the same bundle across windows and restarts.

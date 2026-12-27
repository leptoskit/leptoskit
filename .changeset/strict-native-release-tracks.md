---
"leptoskit_cli": minor
"leptoskit_codepush": minor
"leptoskit_config": minor
---

# Target updates to an eligible native build

Set `[codepush.native_track]` with `distribution = "internal"` on iOS or Android, or `"direct"` on Android. Strict releases require a positive `--build-number` and cannot target mobile stores. Archive the generated `codepush.json` and point `baseline` at that file to release a compatible guest. Strict hosts reject updates for a different track, a different major or a version below the native baseline. Existing configurations keep their current channels. Rust callers constructing `UpdateConfiguration` directly can set `track: None` for the existing behavior.

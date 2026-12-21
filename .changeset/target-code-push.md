---
"leptoskit_config": minor
"leptoskit_cli": minor
---

# Set code push independently for each app target

Use `[targets.<name>.codepush]` to replace the app-wide settings for one target. Keep store targets disabled and opt in to a strict internal iOS or Android track, or a direct Android track. The release planner and evidence checks use the target's policy at each commit. Targets without an override retain the existing root settings.

Rust callers using exhaustive `TargetConfig` literals need to add `codepush: None` to keep the app-wide policy.

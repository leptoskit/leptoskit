---
"leptoskit_config": minor
"leptoskit_cli": minor
---

# Build staging and production apps from one project

Write the parts of `leptoskit.toml` that differ again under `[flavors.staging]`, and `lk build --flavor staging` builds a second app that installs next to the production one. It gets its own package id, name ("Water Staging") and code push channel without further settings, and can have its own icon, endpoints and stores. Its web build goes to `.leptoskit/flavors/staging/dist`, so it never mixes with production's `dist`.

Two new settings help here and work without flavors too: `app.display_name` is the name people see, and `[env]` holds public values that are compiled into the app and read with `env!`. `lk dev` uses `[flavors.dev]` when there is one. Commands for servers and HarmonyOS builds refuse a flavor.

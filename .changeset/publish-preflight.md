---
"leptoskit_cli": minor
---

# Check store listings before building a release

Run `lk publish --preflight` to check local store files without credentials, builds or uploads. Pass `--json` to separate errors from warnings and manual checks in CI. An explicit build number must match the counter in `build.json` when present.

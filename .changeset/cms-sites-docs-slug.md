---
"leptoskit_config": patch
---

# Allow `[cms.sites.docs]` and other site slugs in `[cms]`

Validate `[cms.sites.<name>]` table keys as clean kebab-case content site slugs instead of Cloud Console org/project slugs so official site names such as `[cms.sites.docs]` pass configuration validation.

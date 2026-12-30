---
"leptoskit_config": minor
"leptoskit_lint": minor
"leptoskit_cli": minor
---

# `[cms]` configuration, static CMS lint rules, docs, and agent skill

Adds the `[cms]` configuration table (`mode`, `studio_enabled`, `studio_path`, `space`, `locales`, `default_locale`, `strict_keys`, `[cms.workflow]`, `[cms.media]`, `[cms.cache]` with `default_freshness` / `client_persist` / `loading_delay_ms` / `live_only_slots`, `[cms.environments]`, and `[cms.sites.<name>]`) with full validation and updated JSON Schema contracts (`leptoskit.v0.schema.json`).

Adds four pre-deploy CMS content-safety rules to `leptoskit lint`:

- `cms_no_raw_key` (elevated to `deny` when `[cms] strict_keys = true`): rejects raw magic-string slot keys and directs authors to typed `#[derive(cms::Slots)]` enum variants.
- `cms_unused_slot`: cross-file check flagging declared `#[derive(cms::Slots)]` variants never referenced anywhere in the project.
- `cms_deprecated_slot`: flags references to deprecated slot variants before deployment.
- `cms_missing_fallback`: requires `.fallback(...)`, `.empty_if_unpublished()`, `#[cms(fallback = "...")]`, or (for `live-only` slots) `.unavailable(...)` / `.pending(...)` on CMS slot, image, region, zone, and document views.

Updates the public documentation (`guide/48-cms.md`, `guide/03-configuration.md`, `guide/23-linting.md`) and embeds the new `cms-and-content` reference inside `lk skill`.

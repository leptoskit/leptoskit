---
"leptoskit_config": minor
"leptoskit_apm": minor
"leptoskit_cli": minor
"leptoskit_admin_pages": patch
---

# The APM infra plugin is now `[infra.plugins.apm]`

Route metrics and product analytics shared the name "analytics". The infra plugin that turns on route metrics, its settings and its command now say `apm`, so "analytics" means product analytics only:

| Before                       | Now                    |
| ---------------------------- | ---------------------- |
| `[infra.plugins.analytics]`  | `[infra.plugins.apm]`  |
| plugin `leptoskit.analytics` | plugin `leptoskit.apm` |
| `LEPTOSKIT_ANALYTICS_*`      | `LEPTOSKIT_APM_*`      |
| `lk infra analytics`         | `lk infra apm`         |

Rename the table in `leptoskit.toml`, and rename `LEPTOSKIT_ANALYTICS_READ_KEY` and `LEPTOSKIT_ANALYTICS_WRITE_KEY` wherever you keep them, such as your CI secrets.

The old names keep working until the next release, and each one prints a warning naming the new one. Setting both tables is an error. Until then, generated deployments also give the app the old variable names, so an app still on the previous `leptoskit_apm` keeps reporting. The generated CI workflow reads each key from its new secret name, or else its old one.

`leptoskit_config::infra::InfraAnalytics` is now `InfraApm`. The old name is a deprecated alias. Read the plugin with `InfraPlugins::apm()`, which takes either table.

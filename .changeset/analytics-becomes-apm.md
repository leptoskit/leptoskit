---
"leptoskit_analytics": major
---

# Route metrics are now `leptoskit_apm`

In-process route metrics, request correlation, the browser module at `/_leptoskit/analytics.mjs`, and OTLP export now live in `leptoskit_apm`. The `leptoskit_analytics` crate now provides the product analytics client and service.

If you depend on `leptoskit_analytics` directly for route metrics, switch the dependency to `leptoskit_apm` and change imports such as `leptoskit_analytics::Analytics` to `leptoskit_apm::Analytics`. The `server` feature moved with the route metrics. Enable `leptoskit_apm`'s `server` feature and import `leptoskit_apm::server::mount` if you instrument Axum directly.

If you use the `leptoskit` facade, replace its `analytics` feature with `apm` and use `leptoskit::apm` for imports. The facade keeps its old feature and module aliases for this release. The endpoints, `[infra.plugins.analytics]`, and `lk infra analytics` are unchanged.

---
"leptoskit_analytics": minor
"leptoskit_admin": patch
---

# Call the analytics service without compiling it

`leptoskit_analytics` has a new `ops` feature: the service's reads without the service. It holds the operations in `service::query` and `service::read` (running queries, saved insights and dashboards, the live tail, people and their events and sessions) and the views they answer with, with no database and no operation bodies. Depend on it from an app's server that reads its own analytics, and call the operations with `AppCaller`:

```toml
leptoskit_analytics = { version = "0.3", features = ["ops"] }
```

`service::query::Tile` is where a dashboard's tile now lives. `service::tables::Tile` still names it when the `service` feature is on.

The admin now depends on `ops` instead of `service`, so building it no longer compiles the analytics service's storage and operation bodies.

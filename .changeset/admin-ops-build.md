---
"leptoskit_admin": patch
"leptoskit_analytics": patch
---

# `lk` builds again outside the workspace

`leptoskit_admin` asked `leptoskit_analytics` only for `ops`, but its Workings read the service's migrations and the wire format's typed events. In this repository other crates turned those on, so it built; installed on its own, as `cargo install leptoskit_cli` builds it, it didn't. The admin now asks for `typed` too, and reads the migrations' SQL from `leptoskit_analytics::service::MIGRATION_SQL`, which `ops` provides without the database. CI now checks `lk` on its own.

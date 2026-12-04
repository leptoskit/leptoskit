---
"leptoskit": major
---

# The facade's `analytics` alias of `apm` is gone

The `leptoskit` facade no longer has an `analytics` feature or a `leptoskit::analytics` module. They were the old names of `apm` and `leptoskit::apm`, kept for one release. If your `Cargo.toml` turns on `analytics` on `leptoskit`, turn on `apm` instead, and change `leptoskit::analytics` imports to `leptoskit::apm`.

Product analytics, the events your app records about its people, comes from the `leptoskit_analytics` crate, which you depend on directly.

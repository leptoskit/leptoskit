# Configuration schema

The JSON Schema for `leptoskit.toml` is generated directly from the Rust configuration types in `leptoskit_config`, including field documentation, defaults, enum choices, and unknown-field checks. It uses JSON Schema draft 2020-12 and is published alongside this book.

| Contract           | Public URL                                                                           |
| ------------------ | ------------------------------------------------------------------------------------ |
| Latest alias       | [`schema.json`](https://leptoskit.dev/schema.json)                                   |
| Latest named alias | [`leptoskit.schema.json`](https://leptoskit.dev/schemas/leptoskit.schema.json)       |
| Version 0          | [`leptoskit.v0.schema.json`](https://leptoskit.dev/schemas/leptoskit.v0.schema.json) |

For autocomplete and diagnostics in schema-aware TOML editors such as Taplo, keep this directive at the top of `leptoskit.toml` (generated projects include it automatically):

```toml
#:schema https://leptoskit.dev/schemas/leptoskit.v0.schema.json

schema_version = 0

[app]
name = "my_app"
```

The aliases follow the latest schema contract. Configuration versions are non-negative integers independent of LeptosKit's crate version, and the CLI validates file paths and cross-field constraints whenever it loads `leptoskit.toml`.

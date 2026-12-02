---
"release": minor
---

# Email cloud admins when deployment env vars change

- Added `environment_variables_changed_mail` to `crates/leptoskit_cloud/src/server/emails.rs` using `leptoskit_email` so `LeptosKit` Cloud sends branded responsive HTML + plain-text `multipart/alternative` config alerts with a warning whenever any control-plane environment variable is added, modified, or removed.
- Added `control_env_snapshots` (SQLite and Postgres migrations) and `crates/leptoskit_cloud/src/server/env_monitor.rs` to detect environment variable changes on control-plane startup using vault-keyed HMAC-SHA256 fingerprints (never storing raw values or unkeyed hashes), deduplicate alerts across concurrent replicas via optimistic concurrency, record an append-only `control.env.changed` audit entry, and notify every active cloud operator's verified email address.
- Wired `leptoskit-cloud-control` (`crates/leptoskit_cloud_app`) to track all `LEPTOSKIT_CLOUD_*` environment variables (including unknown/custom ones from the process environment) plus security-sensitive runtime variables (`HTTPS_PROXY`, `SSL_CERT_FILE`, `LD_PRELOAD`, `RUST_LOG`, etc.) in `ControlConfig.environment_variables`.

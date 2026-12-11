---
leptoskit_config: minor
leptoskit_cloud: minor
leptoskit_cloud_worker: minor
leptoskit_cli: minor
---

# Support monorepo contexts, Dockerfiles, and services

- Add optional `[cloud] context` and `[cloud] dockerfile` settings to `leptoskit.toml`, automatic Cargo workspace root detection for nested workspace crates, and app-scoped `.leptoskitignore` merging (`archive::pack_with_app_ignore`) when packing from a parent build context.
- Detect `rust-toolchain.toml` / `rust-toolchain` channels and propagate `[serve] port`, `app_dir`, `dockerfile`, and `toolchain` in `AppFacts` to control-plane build jobs and `leptoskit-cloud-worker build-app`.
- Add `[services.<name>] share_database = true` so `first-party` companion services can share the app's managed Postgres database (`DATABASE_URL` and pool cap `LEPTOSKIT_DB_MAX_CONNECTIONS`).
- Propagate per-service `env`, custom public `routes`, `port`, and `/app/services/<name>` commands into `ReleaseSpec`, along with cloud-managed `PORT`, `LEPTOSKIT_PUBLIC_ORIGIN`, `LEPTOSKIT_SERVICE_NAME`, `LEPTOSKIT_SERVICE_ADDR`, `LEPTOSKIT_APP_URL`, and `LEPTOSKIT_SERVICE_<NAME>_URL` variables.
- Validate `[cloud]` configuration, project slug collisions, and custom domain collisions across workspace apps in `lk workspace check` and report `cloud_project` in `lk workspace explain`.

# admin_demo

A complete main site and its companion `leptoskit_admin` console running side by side on one machine.

## What it runs

- **Main site (`http://localhost:4800`)**: runs `leptoskit_auth` and `leptoskit_idp` with two seeded accounts — Ada (admin) and Grace (standard user) — plus the real `leptoskit_analytics` and `leptoskit_notifications` services.
- **Admin console (`http://127.0.0.1:4801/_leptoskit/admin`)**: authenticates through the main site's identity provider (`roles` scope) and manages a demo project's `[infra]`, Analytics dashboards, and Messaging campaigns.
- **Simulated or real executor**: by default, operations generate real OpenTofu `main.tf.json` and diff against the last simulated apply without touching any cloud provider. Passing `--executor lk` runs the real `lk infra` commands instead.

## Run it

```bash
cargo run -p admin_demo                  # simulated operations
cargo run -p admin_demo -- --seed        # seed 30 days of analytics and sample campaigns
cargo run -p admin_demo -- --executor lk # run real `lk` infrastructure commands
```

Run its tests with:

```bash
cargo test -p admin_demo
```

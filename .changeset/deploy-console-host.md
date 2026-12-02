---
"leptoskit_deploy_console": minor
"leptoskit_cli": minor
---

# Host the deployment service without `lk`'s library

`leptoskit_deploy_console` has a new `host` feature with what `lk console serve` uses to host the service: `host::CommandRunner`, the worker that carries out each operation by running `lk` in the repository, plus `host::data_directory`, `host::directory_lock` and `host::open_service`. An app that embeds the service, and the admin's own binary, no longer need `leptoskit_cli` as a library to run the same worker:

```toml
leptoskit_deploy_console = { version = "0.4", features = ["host"] }
```

`leptoskit_cli::console::CommandRunner` still re-exports it. The `leptoskit_cli::console::runner` module is gone; use the re-export or the new path.

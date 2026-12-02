---
"leptoskit_admin": minor
---

# `leptoskit-admin` from crates.io has its client built in

The admin's pages run in the browser as Wasm, and until now `leptoskit-admin serve` needed that client built from a checkout and passed with `--client-dir`. Each release now builds it from the same pages and packages it with `leptoskit_admin`, so a `leptoskit-admin` installed with `cargo install` serves it with nothing to set up. `--client-dir` and `LEPTOSKIT_ADMIN_CLIENT_DIR` still take precedence, and a binary built from a checkout says when it has no client.

An admin mounted in your own binary serves the built-in client with `AdminBuilder::embedded_client()`, and `leptoskit_admin::has_embedded_client()` says whether there is one.

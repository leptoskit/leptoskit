# demo_service

The public daily-resetting demo service (`package = "demo_service"`) and its shared SSR/hydrated UI crate (`pages/`, `package = "demo_pages"`).

## Architecture

- **One generation per process image**: each UTC day's demo state (main site, sign-in with an in-memory mailbox, identity provider, private notes, analytics service, and admin console) lives under `gen/<UTC day>.f<format>` and is rotated cleanly via `execve`.
- **Durable markers and kernel file locks**: `build.lock`, `lifetime.lock`, and `worker.lock` coordinate builds, active readers, and cleanup across processes on Unix (`cfg(unix)`).
- **Shared SSR + Wasm hydration (`pages/`)**: `demo_pages` renders the front door, sign-in, and Notes notebook as builder components on the server and hydrates the same Rust tree in the browser.

## Run tests

```bash
cargo test -p demo_service
cargo test -p demo_pages
```

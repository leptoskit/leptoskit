# notifications_guest

A compiled `wasm32` guest probe (`package = "notifications_guest_probe"`) that exercises `leptoskit_notifications::native` enrollment, retirement, and push-receipt handling inside the `leptoskit_wasm` interpreter.

The crate compiles only for `wasm32` (it is empty on native hosts). Acceptance tests in `crates/leptoskit_wasm/tests/notifications_guest.rs` load the compiled `.wasm` module and drive scripted OS (`notifications` plugin) and HTTP service responses across the bridge boundary.

## Build for Wasm

```bash
cargo build --target wasm32-unknown-unknown -p notifications_guest_probe
```

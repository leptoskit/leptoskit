# plain_guest

A compiled Wasm guest (package `plain_guest_probe`) that proves the native runtime builds a screen that keeps its state in plain values once per event, and not at all for an event its handler says changed nothing.

The screen reads no signal, so the runtime cannot see what a handler changed and builds it again after every event. Its buttons add to a count and render by hand twice in one handler, call `leptoskit::guest::unchanged()`, and spawn a task that adds and renders. It exports the same entry points a shipped bundle does (`leptoskit_main`, `leptoskit_event`, `leptoskit_alloc`, `leptoskit_poll`, `leptoskit_abi_version`).

It is not an app and has no host target: the crate is empty outside `wasm32`. The ignored test `a_plain_screen_builds_once_per_event_and_not_for_one_that_changed_nothing` in `crates/leptoskit_wasm/tests/plain_guest.rs` loads the built `.wasm`, presses each button, and checks the count the screen shows and how many commits each press made.

```sh
devenv shell test:plugins:guest
```

That task builds this crate for `wasm32-unknown-unknown`, then runs the test with `LEPTOSKIT_PLAIN_GUEST` pointing at the result.

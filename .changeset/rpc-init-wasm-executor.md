---
leptoskit_reactive: minor
leptoskit_rpc: patch
---

# Auto-init browser wasm executor in RPC client configure

- Add `Executor::try_init_wasm_bindgen()` in `leptoskit_reactive` so framework entrypoints can install the browser wasm executor without overwriting a caller's custom executor.
- Enable `leptoskit_reactive/wasm-bindgen` from `leptoskit_rpc`'s `web` feature and call `Executor::try_init_wasm_bindgen()` inside `LiveClient::new` / `live::install` so calling `leptoskit_rpc::client::configure` before `hydrate_body` or `hydrate_lazy` never panics in the browser.

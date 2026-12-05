---
leptoskit_router: minor
leptoskit_router_codegen: minor
---

# Support #[lazy] and async pages in file routes

- Add `leptoskit_router::__private::render_lazy` with instant noop-poll for already-loaded chunks, reactive completion updates, and stale-navigation cancellation.
- Recognise `#[lazy]`, `#[leptos::lazy]`, `#[wasm_split]`, and `async fn` on route `page`/`Page` exports in `leptoskit_router_codegen`, wiring optional `loading`/`Loading` fallbacks in `Render::render` and emitting `Route::is_lazy` and `Route::render_async` for SSR `wasm-split` chunk preloading.
- Report a clear diagnostic when a lazy/async page takes `route` or `navigation` by reference instead of by value.

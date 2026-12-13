---
"leptoskit": minor
"leptoskit_agent_ui": minor
"leptoskit_apm": patch
"leptoskit_cli": minor
"leptoskit_devtools": patch
"leptoskit_l10n": minor
"leptoskit_l10n_codegen": minor
"leptoskit_log": patch
"leptoskit_macros": patch
"leptoskit_native": minor
"leptoskit_plugin_http": minor
"leptoskit_reactive": minor
"leptoskit_router": minor
"leptoskit_skribble": patch
"leptoskit_web": minor
---

# Cut Wasm bundle size and runtime overhead across crates

Reduces Wasm binary size and runtime overhead across the LeptosKit stack:

- Removes `url` (`idna` / ICU tables) from `leptoskit_router` and `leptoskit_plugin_http` on `wasm32`, and removes `parking_lot` from `leptoskit_reactive` and `leptoskit_web` on `wasm32`.
- Gates `#[track_caller]`, `flight_recorder`, and arena tombstones in `leptoskit_reactive` behind the opt-in `diagnostics` feature, switches `SourceSite::file` to `Cow<'static, str>`, and avoids `Vec` allocations on `Store` field hits.
- Fixes `leptoskit_web` hydration SSR style duplication, latches `lift_splash_after_render`, gates `MemoryDom` out of `wasm32`, fixes `props_changed` / `bindings.text` / allocation-free hydration child walking, and outlines `Pattern::href` and high-fanout `Element` builders.
- Adds a release guest `Tailwind::from_guest_raw` fast path, drops workspace-wide `serde_json/float_roundtrip`, caches `leptoskit_skribble` rough drawings, inlines simple `leptoskit_l10n` plural rules, gates `leptoskit_agent_ui` prompt docs behind `reference`, and tightens `leptoskit_cli` release/guest profiles and `.ttf`/`.otf` precompression.

---
leptoskit_cloud_app: patch
---

# Hydrate the console in the production image

The control-plane image copied its compiled WebAssembly without running wasm-bindgen, so every console page asked for `/_leptoskit/pkg/leptoskit_cloud_app.js` and `/_leptoskit/pkg/leptoskit_cloud_app_bg.wasm` that were never built. The image now runs the lockfile's `wasm-bindgen-cli` for the web target under the console's stem, ships the glue, bound Wasm and snippets, and fails the build if either file or the `hydrate` export is missing.

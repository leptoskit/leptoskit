---
"leptoskit": minor
"leptoskit_cli": minor
"leptoskit_native": minor
"leptoskit_tui": patch
"leptoskit_web": minor
"leptoskit_yoga": minor
---

# Build-time static Tailwind CSS and slimmer Wasm bundles

- Extract static Tailwind utilities at build time into `pkg/leptoskit-tailwind.css` for release web and browser extension builds, stripping the runtime Tailwind parser, palette tables, and CSS emitter from the `.wasm` binary while automatically falling back when dynamic class parsing (`try_class`, `Tailwind::parse`, `leptoskit_agent_ui`, `leptoskit_auth_ui`) is used.
- Target-gate `leptoskit_yoga`'s layout solver, `leptoskit_native`'s `NativeSurface` / gesture arena, and `leptoskit`'s `config` / `plugin` crates off `wasm32` targets, and parse SSR hydration payloads without pulling `serde_json` into browser clients.
- Gate `--emit-relocs` on actual `#[lazy]` / `wasm_split` usage, make `schemars` optional behind `server` in scaffolded `shared` crates, and count `pkg/*.css` honestly in `BundleReport` and `size_bench.ts`.

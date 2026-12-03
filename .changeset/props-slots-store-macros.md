---
"leptoskit": minor
"leptoskit_macros": minor
"leptoskit_native": minor
---

# Add Props, slot, Store, Patch, island, and lazy macros

Adds the core component, props, slots, store, and code-splitting macros to `leptoskit_macros` and re-exports them through `leptoskit`:

- `#[derive(Props)]` generates compile-time-checked builders for explicit prop structs with required/optional/default/`into`/single & repeated `#[prop(slot)]` fields and `.child(...)`/`.children(...)` helpers without `typed-builder`.
- `#[slot]` declares Leptos-style slot structs with typed builders and the `Slot` marker trait.
- `#[component]` supports uppercase explicit prop-struct components (`fn Card(props: CardProps)` and destructured `fn Card(CardProps { .. }: CardProps)`), `#[component(props)]`, `#[component(island)]`, `#[component(island, lazy)]`, and the `#[island]` shorthand.
- `#[derive(Store)]` and `#[derive(Patch)]` target `leptoskit_reactive::store` for zero-capture `Subfield` getters and path-minimal `.patch(next)` diffing.
- `#[lazy]` provides unified fallible-by-default Wasm code splitting through `wasm_split_helpers` (`leptoskit::split::SplitLoaderError`).

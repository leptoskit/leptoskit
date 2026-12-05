---
"leptoskit_router_codegen": patch
---

# Long route tables pass clippy's line limit

The generated `Route::render` has one match arm for each route, so an app with a few dozen routes went past `clippy::too_many_lines` and needed the lint allowed for the whole crate. The generated function now allows it on its own, with the reason. Run `lk routes` again to pick it up.

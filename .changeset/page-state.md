---
"leptoskit_native": minor
"leptoskit_router": patch
"leptoskit_router_codegen": patch
"leptoskit_cli": patch
---

# Each page keeps its own remembered state

A component that calls `remember` and is used on two pages carried its value from one page to the next: text typed into a search box on one page showed up in the box on another, and an open menu stayed open. Generated routes now keep a value for each page, and a layout keeps its own as before. Run `leptoskit routes` once to update `routes.rs`.

An app that writes its `Render` by hand can wrap each page in the new `remember::within`.

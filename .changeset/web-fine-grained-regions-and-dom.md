---
"leptoskit_native": patch
"leptoskit_web": patch
---

# Fine-grained web regions and fast browser DOM patching

- Keep deferred reactive regions (`For`, `Show`, `ErrorBoundary`, and `Suspense`) isolated in their own child `RenderEffect`s in both `MemoryDom` and browser CSR/hydration, so signal updates inside a region patch only that container without rebuilding the enclosing screen and incrementally adopt newly discovered CSS scopes.
- Replace intermediate `NodePatch`/`ChildOp`/`VNode::clone()` browser diff allocations with single-pass in-place DOM patching (`patch_browser_node` / `patch_browser_children_keyed`), `DocumentFragment` batch appends, O(1) `textContent = ""` clears, cached inline text-node `CharacterData.data` mutations, and a compact `fast_dom` inline JS bridge that collapses styled `div`/`span` creation and append into one call with zero `instanceof` or `try/catch` overhead.
- Add per-render scope caching in `leptoskit_web::vdom` for plain `View` and `Text` elements, cache `RootStyles` base stylesheet generation against `Theme::generation()`, short-circuit `Tailwind::arranges_children()` on `FLAG_ARRANGES`, eliminate unnecessary `Element` clones in `mount_html_to_body`/`hydrate_html_body`, and add regression tests locking in zero-rebuild reactive region updates and disposal cleanup.

---
leptoskit_native: minor
leptoskit_web: patch
---

# Fix Web reactive bindings, hydration arms, and island leaks

Subscribe `leptoskit_web` (`MemoryDom` and browser `web_sys`) directly to `Element` fine-grained `Bindings` so `Text(move || ...)` and the expanded `bind_*` builders (`bind_text`, `bind_background`, `bind_color`, `bind_opacity`, `bind_value`, `bind_checked`, `bind_enabled`, `bind_hidden`) update leaf DOM nodes in place without rebuilding the enclosing screen. Also add browser hydration arms for `VNode::Fragment`, `VNode::Island`, `VNode::RawHtml`, and `RichText`, skip redundant listener patches when handler slices are pointer-identical, preserve stylesheets in `register_element_island`, and manage hydrated island handles without leaking via `std::mem::forget`.

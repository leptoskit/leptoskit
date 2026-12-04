---
"leptoskit_native": minor
---

# Keep a wrapper along with the memoized child it holds

`Element::memo_around(deps, child, wrap)` keeps the element `wrap` builds around a child that comes from `Element::memo`, for as long as `deps` and the child's own dependencies are unchanged. A wrapper that only places a memoized child, such as a list's row container, was otherwise built and compared on every render while its child was kept. A child that is not memoized is wrapped every time.

Memo dependencies also hash faster: the renderer's hasher now folds a `u32` or `usize` in one step instead of byte by byte.

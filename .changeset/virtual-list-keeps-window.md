---
"leptoskit_virtual": patch
---

# Skip a virtual list's window when a scroll keeps every row

A `VirtualList` whose items are memoized now keeps its whole window when a scroll leaves the same items in it: the guest no longer matches a stand-in for every row it shows. A dragged scroll step costs about 8% less in the native guest; a hard fling, whose window changes on every frame, about 0.6% more.

---
"leptoskit_virtual": minor
---

# Add `MemoVirtualList`, which skips a kept window whole

`MemoVirtualList` is a `VirtualList` that takes each item's dependencies. A scroll that leaves the same items in the window, with the same dependencies, skips the window without calling the item builder or building anything for its rows; an item that scrolled in, or whose dependencies changed, is built as before. In the native benchmark's feed, a dragged scroll step costs about 13% less than with memoized items in a `VirtualList`, and first showing the feed about 5% less. The benchmark screen and the arena's feed now use it.

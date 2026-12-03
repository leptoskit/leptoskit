---
"leptoskit_virtual": patch
---

# A scrolled virtual list keeps the rows it still shows

When a `VirtualList`'s items come from `Element::memo`, each row's container is now kept with its item while the row stays at the same place in the list. A scroll step in a native app no longer builds, compares, and drops a container for every row it shows. In the native benchmark's 10,000-item feed this cuts host CPU instructions by 23% for a dragged scroll step and 12% for a flung one; a jump to an unrelated offset, where every row is new, costs 1.2% more.

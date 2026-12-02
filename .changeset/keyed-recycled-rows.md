---
"leptoskit_native": minor
"leptoskit_virtual": minor
"leptoskit_wasm": patch
---

# Keyed children, and a virtual list that recycles its rows

`Element::key` names a child among its siblings, so a rebuild that moves it keeps its widget and everything inside it. Children without a key still match by position. Give the rows of a list that reorders or gains rows at the top the key of what they show, and a rebuild sends only the rows that arrived or left, moving the rest:

```rust
View().children(messages.iter().map(|message| MessageRow(message).key(message.id)))
```

`Element::recycle_children` goes further for lists that show content rather than keep state: when a rebuild drops some keyed children and adds others, the new ones take over the widgets of the ones that left, the way `RecyclerView` and `FlashList` reuse their cells. A move puts back only the children that changed order, so a window that shifted by a row moves one row.

`VirtualList` now does both: each row is keyed by its index and the list recycles. Scrolling rewrites only the rows that scrolled in, on widgets that already exist, and creates nothing however long the list is. On the 10,000-item feed benchmark a fling step sends 15 mutations instead of 99 and takes less than half the time on Linux, and a drag step sends 4 instead of 29. Since a row's widget can move to another item, keep per-item state in the screen's data rather than in the row.

Native apps that run their UI as a Wasm guest get the same matching: the host keys each node by the guest's own identity for it, so a row the guest moved keeps its widget on the device.

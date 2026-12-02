---
"leptoskit_native": minor
---

# `Element::memo` skips rows a native screen already shows

A native app's screen is built again after every event, so a list that scrolls a few points rebuilds every row it shows only to find most of them unchanged. `Element::memo(deps, || row)` builds the row only when `deps` changed since the screen last showed it from the same call site. Otherwise the native guest keeps the widgets it has, without building, comparing, or sending anything for that row.

```rust
fn feed_item(item: &VirtualItem) -> Element {
	let index = item.index;
	Element::memo(index, || feed_row(index))
}
```

`deps` must name everything the row shows and everything its handlers read when they are built, as with a dependency list in React's `useMemo`. Values bound with `text_from` and `background_from` keep following their signals in a kept row, and elements that rebuild their own children, such as `For`, are always built. Other renderers build the row every time, so `memo` changes how much work a frame does, never what it shows.

In the native benchmark, wrapping the 10,000-item feed's rows in `memo` cut the host's CPU instructions for a drag scroll step by 49% and a fling step by 37%, and the guest's fuel by 65% and 56%. Mounting the feed costs about 6% more CPU and 2% more fuel, for the bookkeeping of its first rows, and screens that do not use `memo` cost about 1% more fuel and no more CPU.

---
"leptoskit_native": minor
"leptoskit_bridge_ffi": patch
"leptoskit_tui": patch
"leptoskit_android": patch
---

# Keep rarely set props behind one pointer

`NativeProps` now holds the props most widgets set (text, source, colors, borders, opacity, fonts, alignment, direction, ARIA, and id) and keeps the rest in `RareProps`, behind one pointer in its `rare` field that stays unset until one of them is set. The props shrink from 640 to 192 bytes and an element from 1,000 to 552, so comparing, copying, and dropping a common widget touches about half the memory it did. In the native benchmark's screen guest, each scenario costs 6–12% fewer host CPU instructions: drag scrolling 9.9%, fling scrolling 9.5%, a ticker frame 12.2%, creating 1,000 cards 9.9%, and updating them 11.5%.

Reading and assigning a rarely set prop is unchanged: `props.checked` reads `props.rare.checked` through `Deref`, and `props.checked = Some(true)` sets it through `DerefMut`. Serialized props keep the same flat keys. Code that names rarely set props in a `NativeProps` struct literal or pattern moves them into `RareProps`:

```rust
let props = NativeProps {
	text: Some("Search".into()),
	rare: RareProps {
		placeholder: Some("Type to search".into()),
		..RareProps::default()
	}
	.into(),
	..NativeProps::default()
};
```

Moving a rarely set prop out of owned props takes it from `props.rare.into_props()`, or clones it. To clear one without allocating, check `props.rare.get_mut_if_set()` first.

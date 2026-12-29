---
"leptoskit": minor
"leptoskit_game": minor
"leptoskit_3d": minor
---

# Haze can begin further away

`Sky::haze_start` is how far from the viewer the haze begins, in metres. The air is clear up to there, and thickens from there on as it did from the viewer before. A place with thick haze between its trees can now keep the colours of what stands close by.

```rust
let sky = Sky {
	haze_start: 40.0,
	visibility: 800.0,
	..Sky::default()
};
```

`visibility` counts from the start: here, 2% of the contrast is left 840 metres away. The default is 0, and draws the same picture as before.

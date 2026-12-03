---
"leptoskit_yoga": patch
---

# A native guest sends only the style fields it changed

With the `serde` feature, a `Style` now writes only the fields that differ from `Style::default()`, and reading one fills the missing fields from the default, as it already did. A native guest sends each styled element's layout style this way, so a virtual list row that sets a position, an offset, and a size sends those fields instead of all twenty-seven, and the host parses as little. In the native screen benchmark this cuts host CPU instructions by 28% for a scroll jump, 10% for mounting the feed and for a fling step, and 5% for a drag step. Ticker frames and cards, which style through classes, are unchanged.

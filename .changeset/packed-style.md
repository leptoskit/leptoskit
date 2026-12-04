---
"leptoskit_yoga": minor
---

# Write a style as compact bytes

`Style::write_packed` appends a field mask and only the fields that differ from `Style::default`, with a rect writing only the edges that differ from its field's default; `Style::read_packed` reads them back and fills the rest from the default. A style with grid properties has no packed form, and `write_packed` returns `false` without writing. Malformed bytes are refused with a `PackedStyleError`.

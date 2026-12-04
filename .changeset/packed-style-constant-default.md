---
"leptoskit_yoga": patch
---

# Write packed styles against the default constant

`Style::write_packed` compares each field with the default style constant in place instead of a copy of it, and writes each edge of a rectangle with a direct call. A build that puts the default style and the writer in separate codegen units no longer copies the default for every packed style: in the native benchmark's screen guest built with sixteen codegen units, replacing every row of a list costs 1.0% fewer host instructions.

---
"leptoskit_yoga": patch
---

# Stop checking a style at its first non-default field

`Style::is_default` returns at the first field that differs from the default instead of comparing every field before deciding. In the native benchmark's screen guest, replacing every row of a list costs 0.9% fewer host instructions, and the other scenarios 0.2% to 0.7% fewer.

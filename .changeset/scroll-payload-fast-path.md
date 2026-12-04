---
"leptoskit_native": patch
---

# Read scroll events without the JSON parser

A native guest reads a scroll event's `{"x":…,"y":…}` payload, in the exact shape hosts send it, with two number parses instead of the general JSON parser, and falls back to the parser for any other shape. Every scroll step sends one. In the native benchmark's screen guest, drag scrolling costs 0.8% fewer host instructions and fling scrolling 0.4%.

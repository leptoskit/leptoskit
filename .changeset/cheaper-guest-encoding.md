---
"leptoskit_yoga": minor
"leptoskit_native": patch
---

# Encode guest elements without comparing whole styles

`Style::is_default` says whether a style is the default by comparing each field with a constant, and a native guest now asks it of each element it sends instead of comparing the whole style with a default copy, which cost about 4,000 host instructions per element inside the interpreter. The guest's encoder also skips the rarely set props in one check when an element sets none, and `Rare::get_if_set` gives other code the same check. In the native benchmark's screen guest, a ticker frame costs 6.1% fewer host CPU instructions, creating 1,000 cards 8.0%, updating them 5.8%, a jump to an unrelated scroll offset 4.1%, fling scrolling 2.0%, and drag scrolling and mounting about 1%.

---
"leptoskit_native": patch
---

# Remember which nodes have a default style

The native guest's tree remembers whether each node's style is the default. Classes carry most elements' look, so most styles are, and a rebuilt element whose style is the default now needs only that one check, which encoding reuses, instead of a field-by-field comparison with the old style. In the native benchmark's screen guest a ticker frame costs 3.6% fewer host instructions, the first showing of a screen 2.6% fewer, scrolling 1.2% to 1.6% fewer, and showing 1,000 cards 0.5% fewer.

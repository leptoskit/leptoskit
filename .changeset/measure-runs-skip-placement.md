---
"leptoskit_yoga": patch
---

# Skip placing flex items when only measuring

A flex container measured for its size, as a parent sizing its children does before placing them, no longer lays out and positions its own items at their final sizes; the run that commits the layout does that once. Yoga skips positioning the same way when it is not performing layout. On the native benchmark's screen this costs 3.8% fewer host instructions to create 1,000 cards on the compiled engine (2.2% interpreted), and 2.1% fewer for a jump through the feed (1.2% interpreted).

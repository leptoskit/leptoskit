---
"leptoskit_yoga": patch
---

# Resolve a box's padding and size limits once per style

Layout resolves each node's padding, border, size, and size limits several times a pass: as an item of its parent while finding its flex base and cross size, and again as a box of its own. Without a percentage among them they cannot depend on the containing block, which holds for nearly every node (99.5% of those the native benchmark's screen lays out), so they are now resolved when the style is set and read from it after. On the native benchmark's screen this costs 2.3% to 4% fewer host instructions on the compiled engine and 1.3% to 2.1% fewer interpreted: a ticker frame 4.0% (2.1%), jumping through the feed 3.0% (1.7%), flinging 3.0% (1.4%), creating 1,000 cards 2.7% (1.5%), and dragging 2.3% (1.3%).

---
"leptoskit_gtk": patch
---

# Take removed subtrees off the screen at once

The surface removes a subtree children first, so the backend took each frame out of its parent while that parent was still on screen: GTK unmapped and unrealized it, invalidated the parent's style and size, and a deleted frame was then made insensitive and hidden. When a parent goes in the same batch as its child, the child's frame now stays in the parent's until GTK drops the parent, which takes the whole subtree off the screen in one pass. A deleted frame that is in no tree is no longer made insensitive and hidden, since nothing draws it or sends it input, and children leave the backend's lists from the end, where removals start.

With 1,000 cards in the arena under callgrind, mounting, updating, and clearing them five times went from 7.8 to 7.4 billion instructions.

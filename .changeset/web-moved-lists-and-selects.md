---
"leptoskit_web": patch
---

# Keep reordered lists and changing selects right in the browser

- A keyed list that moved rows and gained a new last row in the same update stopped the page with "the node before which the new node is to be inserted is not a child of this node". The new row is now added first.
- A `Select` whose options changed together with its value kept showing the option the person had picked before. It now shows its value once the options are in place.

---
"leptoskit_testing": patch
---

# Screenshots of an iPhone that folds

`leptoskit device screenshot` failed on a simulated iPhone Duo: it has two displays, and `simctl` takes no picture until it is told which. It now returns the picture of the display that is on, folded or open.

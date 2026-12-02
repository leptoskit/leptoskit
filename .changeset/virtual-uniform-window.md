---
"leptoskit_virtual": patch
---

# A fixed-size virtual list finds its window in constant time

A `Virtualizer` built with `VirtualOptions::fixed` now places its window arithmetically until an item is measured at a different size. Before, every new virtualizer built a table of every item's position and allocated two buffers the length of the list, so a 10,000-row list rebuilt on each scroll step did 10,000 rows of work to show twenty. A measurement equal to the fixed size keeps the list on the fast path; any other measurement switches it to the table as before, and windows, total sizes, and scroll targets are unchanged.

On the native guest, a scroll step of the 10,000-item feed benchmark takes 29–42% fewer CPU instructions on the host, and mounting it 13% fewer; the guest's fuel falls 33–41% and 25%.

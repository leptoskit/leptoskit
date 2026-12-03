---
"leptoskit_wasm": patch
---

# A changed child list keeps the rows that did not change

When a wasm guest changes a node's children, the native host now sends each committed child that did not change, with nothing changed below it, as a kept stand-in instead of rebuilding it. In the native benchmark's 10,000-item feed a dragged scroll step costs 25% fewer host CPU instructions and a flung one 35% fewer. A jump to an unrelated offset, where every row is new, costs 0.7% more, and the other scenarios are within 0.3%.

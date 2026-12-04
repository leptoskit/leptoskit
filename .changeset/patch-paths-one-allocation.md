---
"leptoskit_native": patch
---

# Find a patched node's place with one allocation

Each patch to a committed tree first finds its node's path from the root. The path now counts its levels before it is filled, so it is allocated once at its size instead of growing level by level. A jump through the native benchmark's feed, which patches the rows it shows again, costs 1.2% fewer host instructions on the compiled engine and 0.7% fewer interpreted.

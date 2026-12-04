---
"leptoskit_native": patch
---

# Find a kind's wire code with a match

`wire::kind_code` matches the kind to its code instead of searching the list of kinds, and inlines into the native guest's tree. In the native benchmark's screen guest, every scenario costs 0.5% to 0.9% fewer host instructions, except the first showing of a screen, which is unchanged.

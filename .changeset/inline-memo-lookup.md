---
"leptoskit_native": patch
---

# Look up a memoized element inline in each memo call

The lookup that decides whether a `memo` call can hand back a stand-in is inlined into the app's `memo` calls instead of called across crates. In the native benchmark's screen guest, drag scrolling costs 2.4% fewer host instructions and fling scrolling 1.4%.

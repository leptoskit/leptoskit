---
"leptoskit_native": patch
---

# Match a scrolled list's rows by position first

Matching a rebuilt element's keyed children against its previous children looks first at the previous child just past the last one matched, then scans, and builds a map of keys only when many children moved. A scrolled list keeps its rows in order, so a frame no longer hashes every row's key. With one codegen unit, the native benchmark's screen guest spends 1.4% fewer host instructions per drag step and 2.2% fewer per fling step.

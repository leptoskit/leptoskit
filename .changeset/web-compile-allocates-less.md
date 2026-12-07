---
"leptoskit_web": patch
---

# Web renders allocate less per element

A browser render builds each element's class attribute (its utilities, then its style scope) in one allocation, writing the scope straight into it. It writes each element's base declarations into one buffer reused across the render, keeps an element's children without copying them when it has no text of its own, and reserves room for the attributes most elements get. In the web arena's ticker, which rebuilds 300 labels per frame, script time is down about 10%.

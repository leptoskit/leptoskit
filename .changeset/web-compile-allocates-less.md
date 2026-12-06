---
"leptoskit_web": patch
---

# Web renders allocate less per element

A browser render builds each element's class attribute (its utilities, then its style scope) in one allocation. It also reserves room for the attributes most elements get, so their list doesn't regrow. In the web arena's ticker, which rebuilds 300 labels per frame, script time is down about 3%.

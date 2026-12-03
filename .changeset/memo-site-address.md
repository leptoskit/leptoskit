---
"leptoskit_native": patch
---

# Name a memo's call site by its address

`Element::memo` and `Element::memo_around` hash their call site as the address of its `Location` instead of its file name, line, and column. Every call site has its own `Location` for as long as the program runs, and memo hashes never leave it, so the same elements are kept; a `memo` call no longer reads its file name's bytes. In the native benchmark's screen guest, where each visible row of a scrolled list makes two such calls per frame, drag scrolling costs 4.8% fewer host instructions and fling scrolling 2.9%.

---
"leptoskit_native": patch
---

# Measure each list label once instead of twice

A label in a column that shrinks to fit its text, as in most list rows, was measured twice when it first showed: once in the row's width and again in the column's, which is the width the label measured. Lines break greedily on every platform, so text that came out no wider than the width it is offered breaks the same way there and has the same size. The surface now reuses that measurement instead of asking the platform again; buttons, whose native chrome is laid out with their title, still measure each width. In the native benchmark's screen, scrolling now measures half as many labels (jump: 4,804 to 2,402; drag: 84 to 42; fling: 448 to 224), which on Linux, Android, and the Apple platforms are calls into the platform's text layout. With the benchmark's approximate measurer, jump costs 2.7% fewer host instructions on the compiled engine and 1.5% fewer interpreted; fling 1.4% and 0.7%; drag 0.9% and 0.6%.

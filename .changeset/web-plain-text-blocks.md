---
"leptoskit_native": patch
---

# Lay out plain web texts as blocks, not flex boxes

On the web every element was a flex container, a `Text` included, so the browser wrapped each label's own text in an anonymous flex item and ran the flex algorithm around it. A `Text` that holds only its text, with no class or style that sets its display or how it arranges content, is now a block: it lays the text out exactly where the flex box put it, without the flex pass. The benchmark screens render pixel for pixel as before.

In headless Chromium, creating 1,000 cards (2,000 labels) takes 19% less time and their layout 44% less; marking every tenth card takes 10% less, and a ticker frame of 300 labels 17% less.

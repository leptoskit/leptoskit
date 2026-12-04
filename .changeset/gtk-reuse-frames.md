---
"leptoskit_gtk": patch
---

# Reuse GTK frames from deleted text and views

GTK spends about 50,000 instructions making a widget and dropping it again, and a list that replaces its rows or scrolls through them does both all the time. The GTK backend now keeps the frames of deleted text and plain views and gives them to the next text and views it creates, as the Android renderer already does with its labels and containers. A frame is kept only when nothing it was given outlasts the props of its next node: it has no explicit accessible role or other accessibility property, no stylesheet of its own, and no child it could not give back.

With 1,000 cards in the arena, mounting, updating and clearing them five times took 16% fewer instructions, and under Xvfb creating the cards took 59 ms and clearing them 16 ms.

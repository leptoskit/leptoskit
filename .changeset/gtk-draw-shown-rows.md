---
"leptoskit_gtk": patch
---

# Draw only the rows a GTK scroll view shows

GTK draws every child a widget hands it, and its Cairo renderer has no culling, so a scroll view over a thousand cards drew the text of all thousand to show the twenty in view, on every frame it painted. A scroll view's content, and any frame inside it with sixteen or more children, now draws only the children within half a page of what the viewport shows, and draws again whenever the viewport scrolls or its content changes size.

With 1,000 cards in the arena, mounting, updating and clearing them five times took 18% fewer instructions, and drawing them 92% fewer. A screen capture of the arena's fast autoscroll shows every row drawn in every frame.

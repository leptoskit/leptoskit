---
"leptoskit_gtk": patch
---

# Draw the text layout Yoga already measured

Yoga measured each text by shaping it in a Pango layout, and the text widget then shaped the same text again in a layout of its own to draw it. On the GTK thread the measurer now shapes with the Pango contexts GTK draws with and keeps each layout until the commit after next, and the text widget draws the one measured for its text, font, and direction when that layout breaks the text into the lines its own width would. A layout kept at a wider width puts a centered or right-aligned line elsewhere, so the widget places a single such line where Pango would at its own width, and lays a paragraph aligned so out again.

Measurement also uses the italic face when a node sets `italic`, as drawing already did.

With 1,000 cards in the arena under callgrind, mounting, updating, and clearing them five times went from 8.9 to 7.8 billion instructions. The gallery draws the same pixels.

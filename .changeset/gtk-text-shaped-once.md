---
"leptoskit_gtk": patch
---

# Shape GTK text once, in the frame Yoga measured

Text drew with `GtkLabel`, which measures its own size. For wrapping text its minimum width lays the text out at zero width, one shaped line per character, and GTK asks for it before every height-for-width query, so a new label was shaped about four times before it drew. Yoga has already measured the text, so text now draws with a widget that asks GTK for no size and shapes its text once, at the width it is given. It draws as the label did: the same Pango layout, alignment, and line height, in the color of a `label` CSS node, so themes still style it. The gallery's screens draw the same pixels. Creating 1,000 cards in the arena under Xvfb went from about 311 ms to 205 ms, and GTK's layout pass from a third of the work to 2%.

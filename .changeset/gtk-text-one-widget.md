---
"leptoskit_gtk": patch
---

# Make each text one GTK widget

A text was a frame that drew its background and border around a text widget that drew the text, so every text cost GTK two widgets. The text widget is now a frame of its own, with the `label` CSS name and role it had: it draws its background, then its text clipped to its bounds as before, then its border, and Yoga's frame places it directly.

With 1,000 cards in the arena under callgrind, mounting, updating, and clearing them five times went from 6.7 to 5.3 billion instructions. The gallery draws the same pixels, and GTK's grid layout parity check finds no mismatches.

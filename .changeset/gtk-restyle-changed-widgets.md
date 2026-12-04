---
"leptoskit_gtk": patch
---

# Restyle only the GTK widgets that changed

Every commit, and every event a control sent, configured every widget in the tree again. Setting a label's font, even the same one, makes GTK lay the label out again, so a commit that changed one card measured the text of every card on screen once more. The backend now configures the widgets created or given new props since the last refresh, the ones GTK mapped or unmapped, and the controls a person can change. A label gets new attributes only when its font changes.

A frame also gets its corner-radius stylesheet only once it has corners. GTK keeps a style cascade for each widget with its own stylesheet, and dropping one searches the signal handlers of all the others, so removing many widgets took time quadratic in their number.

With 1,000 cards in the arena under Xvfb, updating a hundred titles went from 183 ms to 17 ms, clearing the cards from 724 ms to 203 ms, and creating them from 375 ms to 311 ms.

---
"leptoskit_gtk": patch
---

# Give GTK text and plain views no stylesheet of their own

Every control got a stylesheet of its own, and GTK keeps a style cascade for each, parses each stylesheet, and searches every other cascade's signal handlers when one is dropped. Text now sets its font and color itself, and a plain view gets a stylesheet only when it has a color for the text inside to inherit. The backend also hashes node ids with a multiply-rotate hash instead of `SipHash`, and inserting a child no longer copies its siblings' ids. Mounting 1,000 cards in the arena under Xvfb now runs 10.1 billion instructions, against 59.8 billion before these GTK changes, and creating them takes about 160 ms, against 375 ms.

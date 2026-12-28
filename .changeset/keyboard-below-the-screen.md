---
"leptoskit_cli": patch
"leptoskit_testing": patch
---

# Fields under an iPhone's keyboard stay reachable

A tap on a field that the keyboard hides could press the page's own "Done" instead, which saved a new contact half filled in. It happened while the keyboard was still below the screen, sliding in or with a hardware keyboard attached: a bar as large as the page then counted as the bar on top of the keys. LeptosKit now ignores such a keyboard and such a bar, and closes the keyboard only with a "Done" that belongs to it.

`lk device snapshot` also left out what the keyboard hides on a page that lies over another one. It shows it again, marked `under-keyboard`.

---
"leptoskit_router": minor
---

# Screen readers hear which route you came to

When a web app goes to another route, the browser loads nothing and tells a screen reader nothing, so a pressed link seemed to do nothing. The router now has it say the title of the new screen, or its level 1 heading when the title stays the same. It waits up to a second for a screen that loads its data first, and says nothing when only the query changes or when the app focuses the new heading, which is read out anyway.

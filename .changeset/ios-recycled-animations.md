---
"leptoskit_bridge_ffi": patch
---

# Stop a finished `animate-pulse` from playing on in later screens

On iOS, a view or label that wore a repeating animation kept it after it left the screen, and passed it to the next element that got the same view. After one pulsing loading line, unrelated buttons, cards and sheets faded in and out for as long as the app ran. A view now leaves its animations behind.

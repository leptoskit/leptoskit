---
"leptoskit_cli": minor
"leptoskit_testing": minor
---

# Drag an icon or a row somewhere else

`lk device drag "@e3" 200,640` picks something up and puts it down elsewhere: an app's icon, a row of a list, or a card on a website. Each end is a ref, visible text, or a point, and `--before` or `--after` puts a row between two others in its list. `swipe` can't do that, because it moves at once and the page scrolls instead. On a website the pointer moves in small steps, so pages that follow it themselves notice the drag too. Agents have the same step as `drag` in `lk mcp serve`. On Android the finger keeps still long enough at the end for the newest Chrome to drop a card. A slow `swipe` through a driver, as on an iPhone, no longer takes twice the time it was given.

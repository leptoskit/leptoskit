---
"leptoskit_cli": minor
"leptoskit_testing": minor
---

# Drag an icon or a row somewhere else

`lk device drag "@e3" 200,640` picks something up and puts it down elsewhere: an app's icon, a row of a list, or a card on a website. Each end is a ref, visible text, or a point. `swipe` can't do that, because it moves at once and the page scrolls instead. Agents have the same step as `drag` in `lk mcp serve`. A slow `swipe` on an iPhone no longer picks things up by accident.

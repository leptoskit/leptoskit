---
"leptoskit_native": patch
---

# Send web scrolls and changes up the page

A scroll, and a change from a text field, switch, checkbox, radio or slider, still reach the handlers of the node it happened on and then of each ancestor, until one handles it. The web renderer now finds those handlers from the page when the event arrives: each element with handlers carries a number that names its entry in a table, every render rewrites the entry in place, and the event walks from its target up to the render root. Before, every node inside a scroll view with a scroll handler carried a scroll listener and its own copy of its ancestors' handlers, made again on each render. Now one listener on the render root hears every scroll under it.

In the arena in headless Chromium, `autoscroll` spends 8.1% less time in script and 4.6% less on the main thread, and `mount` 15% less in script and 10.8% less on the main thread. `ticker` is unchanged within noise.

A modal or popover without a dismiss handler of its own still asks the nearest ancestor that has handlers.

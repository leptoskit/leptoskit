---
"leptoskit_native": patch
---

# Keep web event listeners attached across renders

On the web, an element's press, key, focus, blur, scroll, and text input listeners now stay attached while the screen is built again, and call the handlers of the latest render. Before, each rebuild removed every listener and added a new one with a new JavaScript function, since one closure cannot be told from another. Every node inside a scroll view listens for scroll, because a scroll event does not bubble, so a scrolled list re-attached a listener for each node of each row it showed on every frame.

In the arena in headless Chromium, the `autoscroll` scenario runs 27% less script and `ticker` 5.8% less. Pressing a button still reaches the app, and the `mount` scenario is unchanged.

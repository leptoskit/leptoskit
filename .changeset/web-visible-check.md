---
"leptoskit_native": patch
---

# Check a web event's target is shown in two calls

Before a scroll, a press, a key or a control's change reaches the app, the web renderer checks that its target is shown and enabled. It read the computed style and two attributes of every ancestor, five crossings into the browser per ancestor, on every scroll event. Where the browser has `Element.checkVisibility`, the renderer now asks it, and finds a disabled ancestor with one `closest` call. Other browsers walk the ancestors as before.

In a CPU profile of the arena's `autoscroll` in headless Chromium, the check took 2.7 ms of every second of scrolling, and now takes 0.1 ms.

An element with `visibility: visible` inside a `visibility: hidden` ancestor now counts as shown, as the browser shows it. Before, the hidden ancestor made it count as hidden.

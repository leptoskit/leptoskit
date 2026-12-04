---
"leptoskit_native": patch
---

# Adopt a web frame's new styles in one sheet

The web renderer now adopts the new scoped styles of every memoized element a frame renders in one stylesheet, and merges the document's stylesheets in eights of like size. Before, each row a list scrolled into view added its scopes in a sheet of its own, and small sheets merged in pairs, which happened on most adds. A merge takes sheets out of the document, so the browser rebuilds its index of every rule and restyles each element the merged sheets match, where a sheet added after the others costs only the elements its own rules match. A scope is now parsed again only a few times, the largest merge holds about two thousand scopes and happens at most once per 256 new ones, and the document holds a few dozen sheets at most. The computed styles are the same as before on every arena screen.

In the arena's `autoscroll` scenario in headless Chromium, the document changes its sheets 62 times instead of 124, and merges 8 times instead of 76, so the page spends 8.9% less time restyling and 5.1% less in script. `mount` and `ticker` are unchanged within noise.

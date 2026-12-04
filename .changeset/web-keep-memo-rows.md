---
"leptoskit_native": patch
---

# Keep memoized elements' DOM nodes on the web

The web renderer now keeps what it shows for an element built with `Element::memo`, `memo_around` or `memo_children` whose dependencies are unchanged, as the native guest already did. A memoized child is rendered only once it is matched to the node that showed it before: a node that last showed the same memo, from the same parent facts and in the same place, is left as it is, so a list scrolled by a few points neither renders nor compares the rows it keeps. A row that scrolled in, or whose dependencies changed, renders as before. Its handlers are the ones its dependencies built it with, as the documentation of `memo` already says, and scrolls and changes from inside it reach its ancestors' current handlers.

A memoized element above a `For` or `Show`, or above a switch or field whose bound value only a new render writes, renders every time, as the native guest never keeps a subtree with a region. A server render, and a browser without adopted stylesheets, renders every element as before.

In the arena's `autoscroll` scenario in headless Chromium, where the React Native app keeps its rows with `memo` too, the page spends 30% less time in script and 14.5% less on the main thread. `mount` and `ticker` build no memoized elements and are unchanged within noise.

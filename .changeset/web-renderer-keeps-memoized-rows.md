---
"leptoskit_web": minor
"leptoskit_native": minor
---

# The web renderer keeps memoized rows

A browser screen built again keeps every `Element::memo` subtree it already shows when its dependencies are unchanged, as the native guest does. It neither builds, compiles nor compares the subtree. A scrolled virtual list now does the work of the rows that scroll in rather than of every row it shows: in the web arena's autoscroll, script time is down 31% and total time 11%.

A subtree tied to the rest of the screen is always built: one holding a value bound with `text_from`, an id, a text field or other input, a focus, scroll or reveal request, or an overlay. So is one whose parent now disables or hides it. A memoized element that a disabled or hidden parent wraps now shows that state, which it did not when only its dependencies were compared.

Only an element that can scroll listens for scroll events, rather than every element inside one with a scroll handler. Scroll events reach only the element that scrolls, so every row of a list attached and detached a listener it never used.

`leptoskit_native::memo` is public for renderers that keep what they show. `memo::keep` opens a render that skips the elements it names, and `memo::release` closes it. `Element::shown_memo` names an element for the next render. `Tailwind::may_scroll` is now public.

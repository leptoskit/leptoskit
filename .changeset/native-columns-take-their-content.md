---
"leptoskit_yoga": patch
---

# Keep `flex-1` in a column as tall as its content

On a native host, a child with `flex-1` or `grow` in a column with no height of its own grew to the height of the window, so one card in a list could fill many screens. A browser gives such a column the height of what it holds, and native hosts now do the same. Content that does not fit still shrinks and scrolls, and the root still fills its window.

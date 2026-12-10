---
"leptoskit_web": patch
---

# Layout reports for late-mounted elements, and reveals that scroll only scrollers

An element whose layout listener attaches before it joins the document (as one a rebuild mounts does) now reports its laid-out rectangle on the next animation frame as well, so a pane mounted later is measured. Revealing an element scrolls only its nearest scroller on each axis (or the page), rather than every ancestor: `scrollIntoView` also scrolled panes with `overflow: hidden`, hiding what sat above the target, such as a toolbar, for good.

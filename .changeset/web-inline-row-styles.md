---
"leptoskit_native": patch
---

# Write per-row web styles in the style attribute

The web renderer now writes typed styles that would make a new style scope in the node's own `style` attribute once nodes of its shape (the same classes, kind and typed properties) have shown more than eight different values, as the rows of a virtual list do with their offsets or a list of swatches with their colours. Before, each such value made a style scope of its own, so every row that scrolled into view added rules to the document's stylesheets and the browser restyled the page for them. Nodes that look alike keep sharing a scope, since a scope's rules are parsed once where an inline style is parsed for each node. A shape goes inline only when none of its classes, in any variant, and none of its control's rules set one of its properties or a shorthand or longhand of one, so classes still override typed styles. Bound backgrounds, modals and popovers, nodes with motion, and `pointer-events` and `visibility` keep their styles in scopes. The computed styles are the same as before on every arena screen.

In the arena's `autoscroll` scenario in headless Chromium, the document no longer changes its stylesheets while scrolling, so the page spends 42.0% less time restyling and 5.3% less in script. `mount` and `ticker` add no inline styles and are unchanged within noise.

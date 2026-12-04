---
"leptoskit_web": patch
"leptoskit_native": minor
---

# Web labels lay out as blocks

A `Text` holding only its own words now renders with `display:block` instead of as a flex container, unless something arranges its words: a typed or utility flex direction, wrap, gap, justification, child or content alignment, or a grid. As a flex container its words sat in an anonymous flex item, one more layout object for every label. The two lay out the same, because that item stretched across the label as a block's lines do. A screen of changing labels now lays out a third faster: in the web arena's ticker, layout time is down 33% and total time 17%, level with React Native Web's layout.

`Tailwind::arranges_children` tells whether any utility in a class list arranges an element's children rather than the element itself.

---
"leptoskit_virtual": minor
---

# A moving virtual list builds ahead of the scroll

A scroll view moves its content before the app hears of the move, so a virtual list built only for the offset it was told shows blank space for a frame whenever a fling outruns its overscan. A `Virtualizer` kept from one scroll to the next now remembers how far the last `scroll_to` moved and builds that far past the viewport in the same direction, so the next frame lands on items that already exist. The side the list moves away from keeps one item of overscan, enough for a turn back, so the extra rows ahead are mostly paid for by fewer rows behind. While it moves, a list of one item size also keeps its window one size, so a recycling list moves a row from edge to edge instead of creating and deleting one on alternate frames. A move longer than the viewport is a jump and builds nothing extra, and a list at rest renders exactly the window it did before.

In the browser benchmark, a 20,000 px/s flick of the 10,000-item feed left blank space in 75 of 120 frames; it now leaves none, and drag and fling steps cost a little less than before on the web and on the native guest. Keep the virtualizer in the screen's state, rather than building it on every render, to get this.

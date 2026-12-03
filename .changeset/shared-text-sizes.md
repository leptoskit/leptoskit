---
"leptoskit_native": patch
---

# Share measured text sizes across labels

A surface now keeps the sizes its text measurer returned, by text, style, and width, and every label reads them, so text one label measured is not measured again for another: a ticker that shifts its numbers along a row of tiles, a list scrolled back to rows it showed before, or the same title on every row. On a device each measurement is a call into the platform's text layout. The newest 512 sizes are kept, with the 512 before them while they are still read, and replacing the measurer forgets them. In the native benchmark's screen, a ticker frame that rewrites 300 labels now measures 1 instead of 300. With the benchmark's approximate measurer, which costs about as little as a lookup, scrolling costs 1% to 1.5% fewer host instructions and creating 1,000 cards 1.2% more.

---
"leptoskit_native": patch
---

# Match keyed web children by key, not position

On the web, a child with a key (`Element::key`) now keeps the DOM node of the child that had its key when the screen is built again, as the native renderers already did. Before, the web renderer matched children by position, so a virtual list that scrolled by one row rewrote every row it kept with its neighbour's text, colour, place, and position in the set, and the browser restyled them all. A list that recycles its children (`Element::recycle_children`) hands the node of a row that left to the row that arrived. Children without a key still match by position, and the server's markup is unchanged.

In the arena's `autoscroll` scenario in headless Chromium, the feed's DOM writes over two seconds of scrolling drop from 1,858 text and 1,858 class changes to 54 of each, layout time drops by 66%, and script time by 7.5%. Creating, updating, and clearing the `mount` scenario's 1,000 cards cost the same as before.

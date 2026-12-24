---
"leptoskit_native": patch
---

# Menus open beside their button on a scrolled page

On Linux, Windows, Android and in the terminal a `Popover` was placed where its anchor is before anyone scrolls. A `Menu`, a `ComboBox` list or a `Tooltip` further down a page opened that much too low, or at the bottom edge of the screen. It now opens beside its anchor wherever the page is scrolled to, and above it only when there is no room below.

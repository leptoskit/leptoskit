---
"leptoskit_router": minor
---

# Tab bars and drawers tell screen readers where you are

A screen reader now hears that the built-in tab bar and drawer are navigation and which entry is the current one, and a drawer's button says whether its panel is open. The current entry is also in bold, not only brighter.

Each tab opens at the top. A layout with one `ScrollView` around every screen used to open the next tab as far down as the last one was scrolled, with its title out of sight.

A screen that is taller than the room above the bar no longer runs under the bar when the layout is a `ScrollView`.

New: `Tabs::class` colors the screen and the bar together, `Drawer::menu_title` and `Stack::back_title` change the two English labels, and the stack's edge target is on the right in right-to-left languages.

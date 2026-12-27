---
"leptoskit_bridge_ffi": patch
---

# Open a modal from a menu on iPhone and iPad

On iOS a `Modal` that opened as a `Popover` closed could stay off the screen, as when a menu's item asks "Delete this note?". UIKit shows nothing over a presentation that is on its way out, and takes down whatever is over it. An overlay now waits until the other one is gone, and one that was taken down along with another comes back.

A popover that is opened again while it is still closing comes back too, and one removed from the page while it is still opening no longer stays on screen.

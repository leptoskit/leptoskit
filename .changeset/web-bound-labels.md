---
"leptoskit_native": patch
---

# Update bound web labels without rebuilding the screen

On the web, a label made with `Element::text_from` (or `Text(move || …)`) now rewrites its own text node when a signal it read changes, and a colour bound with `background(move || …)` sets its own node's colour. Before, building the screen read every bound value in the screen's own effect, so changing one label rebuilt the whole screen around it, as `move || leptoskit::web::render(screen())` does. Binding reads while an element is built are now untracked on every platform; the native guest already refreshed its bindings on its own.

In the arena's `mount` scenario in headless Chromium, marking 100 of 1,000 cards now reaches the screen in one frame (update 19.5 → 16.4 ms), and the script it runs drops from 6.4 ms to 0.4 ms. Creating and clearing the cards cost the same as before: each label subscribes through one small subscriber rather than an effect, and the labels whose signals changed are refreshed together in one task.

A text field's bound value and a switch's bound colour are still read by the screen, which rebuilds when they change.

---
"leptoskit_native": patch
---

# Read only the labels whose signals changed

A label bound to state with `Text(move || …)` or `Element::text_from`, and a background bound with `Element::background_from`, was read again whenever the native guest settled a turn, which it does on every frame it is woken for. A screen of a thousand cards each with a bound title formatted all thousand titles every frame to find the hundred that changed. On a screen of more than sixteen bound labels and backgrounds, each bound node now subscribes to the signals its binding reads, the first time a refresh reads it, and a refresh reads only the nodes whose signals changed since. A screen of sixteen or fewer still reads them all, which costs less than following their signals: on the interpreter, following the starter counter's one label made each tap take half again as long.

There, a binding follows the signals it reads, as it does on the web. A value it reads from state kept outside a signal reaches the screen when the view is built again, not on the next frame.

In the arena's Linux mount scenario (1,000 cards created, a hundred titles updated, and the cards cleared, five times), the whole app ran 8% fewer instructions, and the guest's share fell from 160,000 title reads to about 5,500.

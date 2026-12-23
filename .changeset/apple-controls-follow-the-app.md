---
"leptoskit_bridge_ffi": patch
---

# Give native controls the app's own light or dark look

An app set to light on a dark Mac or iPhone kept dark native controls: a slider lost its track and a text box its hint. The controls now follow the choice made with `appearance::set`, also in a sheet or a popover.

A long hint in a `TextArea` on a Mac goes on to the next line. It was cut off at the right.

---
"leptoskit_gtk": minor
---

# Announce live regions on Linux

A screen reader now says what changed in a `Status`, an `Alert`, or any element with `aria_live`, on systems with GTK 4.14 or newer. Assertive regions interrupt. The function is looked up when the app runs, so apps still start on GTK 4.6.

An element that stops setting an ARIA property, such as `aria_selected` or `aria_expanded`, no longer keeps the old value.

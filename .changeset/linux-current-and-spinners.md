---
"leptoskit_gtk": patch
---

# Linux screen readers hear the current page and spinners

An element with `aria_current`, such as the current tab or breadcrumb, is now read as the selected one on Linux. Before, a screen reader wasn't told.

An `ActivityIndicator` is read as a progress bar with its `aria_label`. Before, it had no name.

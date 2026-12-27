---
"leptoskit_gtk": minor
"leptoskit_native": minor
---

# Linux apps show Select and ColorPicker

A `Select` and a `ColorPicker` were blank on Linux. A `Select` is now a GTK drop-down: it shows its placeholder until the app has a value, names its groups, greys out options that are off, and tells the app only what a person chooses. A `ColorPicker` is GTK's colour button and reports `#rrggbb`. A screen reader says the name of either and what it shows.

`NativeProps::select_rows` gives other native backends the same list, one `SelectRow` for each line. A `Select` now also carries its padding in `content_insets`, as text fields do.

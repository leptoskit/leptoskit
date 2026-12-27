---
"leptoskit_aria": minor
"leptoskit_native": minor
---

# A `ComboBox` says its suggestions

The list of a `ComboBox` opens while focus stays in the field, so screen reader users did not learn that it was there. They now hear how many options it shows, "Suggestions: 3", or that nothing matches. On iOS, Android, macOS, Windows and Linux they also hear each option the arrow keys move to, which only browsers said, and whether it can be picked.

`ComponentLabels` holds these words as `suggestions`, `no_matches`, `loading` and `unavailable`, so an app translates them once. `empty_text` and `loading_text` still set them for a single `ComboBox`. The new `component_labels()` returns the words in force, for component libraries that have built-in words of their own.

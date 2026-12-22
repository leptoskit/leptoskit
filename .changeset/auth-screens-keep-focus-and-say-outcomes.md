---
"leptoskit_auth_ui": minor
"leptoskit_auth": patch
"leptoskit_config": minor
---

# Account screens keep focus and say what happened

The drop-in account and organization screens now keep keyboard focus when a form is refused or a row goes away, and announce what was done, such as "Removed ana@example.com". A code can be sent again after 30 seconds, with the wait counted down. A slug is checked as it is typed, and a problem with it names every character that has to go.

`Messages` has new methods for these sentences, each with an English default. `SlugError::characters` in `leptoskit_config` returns the same list for your own forms.

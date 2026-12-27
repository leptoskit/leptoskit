---
"leptoskit_appkit": patch
"leptoskit_bridge_ffi": patch
---

# Say what a described control is on a Mac

VoiceOver said only the name of a button, field, drop-down or radio button in a generated Mac app once the app said anything more about it, such as a description, an error, or that it is required. "Country" came without "pop up button", and "Seats" without "edit text" or its value. It now says what the control is, as it does for one without a description.

`aria_hidden` had no effect on most of AppKit's controls and on pictures: VoiceOver stopped at a decorative picture without a word. They are left out now, in direct AppKit hosts too.

A `TextArea` gives its name, description and placeholder to the text that takes the keyboard. They were on the scroll view around it, so VoiceOver didn't say them when Tab came to the text.

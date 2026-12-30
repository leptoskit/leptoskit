---
"leptoskit_cli": patch
"leptoskit_testing": patch
---

# Text typed into a Mac app keeps all its letters

Programs that listen to the keyboard, such as launchers and dictation tools, can swallow a letter while LeptosKit types: "Dear Ada" arrived as "DearAda". `lk device enter-text` now compares what the input shows with the text, and types it again if letters are missing. If the input leaves them out itself, as one for numbers does with spaces, the answer says what it shows.

`--device host`, as `lk device list` calls the computer, and no `--device` at all now share their refs. The error of a command that names no app says to add `--app`.

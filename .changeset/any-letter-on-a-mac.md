---
"leptoskit_cli": patch
"leptoskit_testing": patch
---

# Any character can be typed into a Mac app

`lk device enter-text` and `type-text` with `--kind macos` got most characters outside of ASCII wrong: "Zoë" could become "Zoe" in Safari, and "→", Russian, Japanese, and emoji became other characters in every app. A line with such characters is now pasted. What you had copied before is on the clipboard again as soon as the app has taken the text.

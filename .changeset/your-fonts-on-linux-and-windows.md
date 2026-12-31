---
"leptoskit_cli": minor
"leptoskit_gtk": minor
"leptoskit_windows": minor
---

# Your app's fonts on Linux and Windows

Text on Linux and Windows is now drawn and measured in the fonts `[theme.fonts]` declares, chosen with the same `font-[var(--name)]` class as everywhere else. Before, both drew every text in the system font and said nothing. An app you already have needs no change to its own files: build it again. Its texts take the room the font needs, so lines can become longer or shorter than they were.

Not supported yet:

- Windows draws a variable font at the one weight its file starts at, so `font-bold` changes nothing there. Declare a file for each weight you use. Linux draws every weight of a variable font.
- Windows refuses a font whose own family name is longer than 31 characters, and draws the system font.
- HarmonyOS, watchOS and the terminal still draw the system font.

---
"leptoskit_cli": patch
"leptoskit_testing": patch
---

# Control a Mac's apps the way a person does

`lk device` and the MCP server now work with Apple's own Mac apps, such as TextEdit, Finder, Preview, Calculator, and System Settings:

- A snapshot shows what a person sees: windows from front to back, rows by their names, inputs by the words in front of them, and a menu only while it is open. It used to list every item of every closed menu, and most controls had no name.
- `hold` is a right click, `enter-text` picks from pop-up menus and moves sliders, `scroll` turns the wheel, `back` presses `cmd+[`, and `delete` deletes backwards, as the key on a Mac does.
- An error about an item of a closed menu says which menu it is in, and a menu that is longer than the screen scrolls to the item you tap.
- `lk device open-url` opens links on a Mac, with `--app Safari` in the app you name.
- A screenshot shows only the app that you named. The rest of the screen is grey, so other windows stay private.

The guide has a section on [Mac apps](https://leptoskit.dev/docs/controlling-devices#mac-apps).

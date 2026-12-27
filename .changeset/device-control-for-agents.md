---
"leptoskit_cli": minor
"leptoskit_testing": minor
---

# Drive phones with refs that stay valid

`lk device snapshot` prints refs such as `@e3`, and every later command takes them, on iPhones as on Android:

```sh
lk device snapshot --device "$ID" --app com.example.app
lk device tap @e3 --device "$ID" --show
lk device enter-text @e5 "ada@example.com" --device "$ID"
```

Before it touches an element, a command finds where that element is now. It scrolls it out from under the keyboard, and it taps a wide settings row on its switch. `--show` prints the screen afterwards.

- An app, a text, a URL, and a colour mode are plain arguments: `open com.example.app`, `type-text "Ada"`, `open-url https://example.com`, `appearance dark`. The options still work.
- New commands and steps: `press-key`, `scroll`, `scroll-to`, `hold`, `back`, `rotate`, and `swipe`; `tap --at X,Y`; `screenshot --out PATH`.
- `lk device run` takes the file as its argument, a file with only the steps, and the target as options. A locator can be `"@e3"` or `"Save"`, and an application `"com.example.app"`.
- `enter_text` by ref replaces the text of the input. It used to add to it.
- Android finds elements by text and id, types, and presses keys without Appium.
- Snapshots leave out scroll bars, keyboard keys, and what a sheet covers, and say what is further down the page.

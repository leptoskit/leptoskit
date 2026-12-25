---
"leptoskit_cli": minor
"leptoskit_testing": minor
---

# Control phones faster, by app name, in plain words

An action that prints the new screen takes 3 to 5 seconds on an iPhone simulator, where it took 8 to 22. The accessibility tree is read as JSON, which WebDriverAgent writes much faster than XML, and a session opens without collecting the device's log.

```sh
lk device apps --device "$ID"
lk device open Settings --device "$ID" --show
lk device enter-text Volume "70%" --device "$ID"
```

- `lk device apps` (`list_apps` in a document) lists the installed apps. Every command that takes an app also takes its name.
- `enter-text` sets sliders, and the wheels of an iPhone's date and time pickers.
- `snapshot` lines up everything on one level, calls headings `heading`, keeps the name of a card that is partly scrolled away, and gives a web page's drop-down a ref.
- `swipe 200,600 200,200` and `screenshot home.png` work without options.
- The MCP tools `control`, `snapshot`, and `read_logs` answer in plain text in place of JSON, with up to four screenshots as pictures. A run that takes longer than 50 seconds answers "Not done yet", and the same call again returns its result.
- When no Appium server answers, the error comes after 10 seconds and says how to install and start one. When a Mac asks for a password before its apps may be controlled, the error says so.
- `rotate` turns the phone back and says why when the app on the screen has only one orientation.

---
"leptoskit_cli": minor
"leptoskit_testing": minor
---

# Agents find device control, and what is off the screen

Agents that use the CLI or its MCP server are now told that LeptosKit controls devices: any app on simulators, emulators, phones, and desktops, and websites. `lk skill show device-control` has it on one page, `lk mcp serve` explains it when an agent connects, and `lk device --help` begins with the loop to follow and the commands used most.

```sh
lk skill show device-control
```

A step that names something beside the screen, further down the page or on another page of an iPhone's home screen, now scrolls to it first. `scroll-to "Settings"` on the home screen goes to the page with Settings instead of opening the search.

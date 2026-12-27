---
"leptoskit_cli": patch
"leptoskit_testing": patch
---

# A Mac app stays open between commands

Every `lk device` command with `--kind macos` started the app anew and quit it afterwards, and what wasn't saved went with it. Now a command works with the app as it is, and leaves it open.

On a Mac whose screen is locked, a command says so after ten seconds. It had tried for a minute and then said that the driver's process had probably crashed.

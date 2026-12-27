---
"leptoskit_cli": patch
"leptoskit_testing": patch
---

# Notice when a command fails on a Mac behind Tailscale SSH

Tailscale's own SSH server on a Mac reports that every command succeeded. On such a remote, `lk device` took a failure for an empty answer: an Android device's first snapshot ended with "accessibility tree XML was empty", because LeptosKit never learnt that its helper wasn't there yet. The exit code now comes back in words as well, so failures on every `ssh://` remote are noticed and explained.

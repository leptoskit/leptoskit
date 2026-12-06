---
"leptoskit_testing": minor
"leptoskit_cli": minor
---

# Control devices on other machines with named remotes

`leptoskit device` and `leptoskit mcp` can now discover and control simulators, phones, emulators, AVDs, and macOS/Linux desktops attached to other machines without installing anything on those machines.

Register a remote once in `$XDG_CONFIG_HOME/leptoskit/devices.toml` using `leptoskit device remote add <name> ssh://[user@]host[:port]` or `adb://host[:port]`, inspect configured remotes with `remote list` and `remote check`, or discover Tailscale and `~/.ssh/config` candidates with `remote scan [--add]`. `leptoskit device list` merges local and remote devices concurrently (with `--local` and repeatable `--remote <name>` filters) and reports unreachable remotes instead of failing. Passing a unique `--device <id>` automatically routes commands to the machine holding that device, while control documents and MCP tools (`list_devices`, `control`, `screenshot`, `read_logs`) accept configured remote names only and automatically tunnel Appium traffic over SSH when needed.

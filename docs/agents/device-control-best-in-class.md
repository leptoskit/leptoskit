# Design brief: best-in-class device control for agents

Written 6 December 2026. **Status: accepted, in progress.** The first two steps of the order of work are built; the rest is listed at the end.

## What the owner asked for

`leptoskit device` and `leptoskit mcp` let an agent control simulators, phones, desktops, and browsers. The ask was to survey the other tools agents use for this, bring the best of them in, and make devices that are attached to a different machine discoverable and controllable: a phone plugged into another Mac, a device farm, a machine reached over SSH or another protocol.

## What the survey found

Read from each project's own README, docs, or source on 6 December 2026. The links are the pages the claims come from.

| Tool                                                                                                                                                                             | The idea worth taking                                                                                                                                                                                                                 |
| -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| [agent-browser](https://github.com/vercel-labs/agent-browser) (Vercel)                                                                                                           | A compact accessibility snapshot whose lines carry refs (`@e1`) that later commands target; `snapshot -i` for interactive nodes only; snapshot and screenshot diffs; annotated screenshots; one warm daemon per named session.        |
| [agent-device](https://github.com/callstack/agent-device) (Callstack)                                                                                                            | The same loop for phones, TVs, and desktops; an action can wait for the screen to settle and return only the tree diff; devices are claimed per worktree so parallel agents do not fight; an authenticated HTTP proxy for remote use. |
| [Dart and Flutter MCP server](https://github.com/dart-lang/ai/blob/main/pkgs/dart_mcp_server/README.md)                                                                          | Framework-level tools next to device tools: widget tree, runtime errors, hot reload. Tool categories are opt-in, so the default tool list stays short.                                                                                |
| [marionette_mcp](https://github.com/leancodepl/marionette_mcp)                                                                                                                   | Two lanes: the app's own widgets, and the operating system's UI for permission dialogs and web views.                                                                                                                                 |
| [mobile-mcp](https://github.com/mobile-next/mobile-mcp)                                                                                                                          | Refs or coordinates on every pointer tool; batched commands; device housekeeping as tools (clear app data, orientation, open a URL, crashes, screen recording).                                                                       |
| [Maestro](https://github.com/mobile-dev-inc/Maestro) (`maestro mcp`)                                                                                                             | A hierarchy that drops default and empty attributes; screenshots scaled to a size vision models accept.                                                                                                                               |
| [Appium MCP](https://github.com/appium/appium-mcp)                                                                                                                               | Bundled drivers, so no separate Appium server; a remote W3C endpoint as an alternative.                                                                                                                                               |
| [MobileBuildMCP](https://github.com/getsentry/MobileBuildMCP)                                                                                                                    | iOS simulator automation without Appium; a snapshot that answers "unchanged" when given the last screen's hash.                                                                                                                       |
| [idb](https://github.com/facebook/idb)                                                                                                                                           | A companion process per device and a thin client, built for remote iOS labs.                                                                                                                                                          |
| [Playwright MCP](https://github.com/microsoft/playwright-mcp), [Chrome DevTools MCP](https://github.com/ChromeDevTools/chrome-devtools-mcp)                                      | Snapshots with refs; searching a snapshot instead of re-reading it; an action returns a snapshot only when asked.                                                                                                                     |
| Vendor computer use ([Anthropic](https://platform.claude.com/docs/en/agents-and-tools/tool-use/computer-use-tool), [Gemini](https://ai.google.dev/gemini-api/docs/computer-use)) | Screenshots are scaled down and the agent's coordinates are scaled back up, so the scale must be stated; a `zoom` on a region at full resolution; chorded keys and modified clicks.                                                   |

Three things not to copy: dozens of tools in the default MCP list, which crowds every prompt; live video polled through WebDriverAgent, which competes with the automation session; and a network listener with no authentication or with usage tracking on by default.

## Reaching a device on another machine

| Approach                                                | Needs on the other machine           | Covers                                 | Main cost                                                                                  |
| ------------------------------------------------------- | ------------------------------------ | -------------------------------------- | ------------------------------------------------------------------------------------------ |
| Run `adb`, `simctl`, `devicectl` there through `ssh`    | The platform SDKs and `sshd`         | Every device step and discovery        | One `ssh` per tool call, unless the connection is shared; the login shell may not be POSIX |
| Use that machine's adb server (`adb -H -P`)             | A reachable adb server               | Android only                           | No simulators or AVDs; the client and server versions must match; no encryption by itself  |
| Forward the Appium port                                 | Appium and its drivers               | UI session steps only                  | Cannot list, boot, install, or read logs                                                   |
| Run `leptoskit` there and pipe documents to it over SSH | The same `leptoskit` version         | Everything, one round trip per journey | Version skew between the two copies                                                        |
| An HTTP service on that machine                         | A long-running authenticated service | Everything, plus leases                | Something to start, secure, and keep alive                                                 |

**Decision: the first, with the second and third as its companions.** A remote is a named entry in a user-level file with a URL. `ssh://` runs the platform tools on the other machine and installs nothing there; UI session steps go through an SSH port forward to that machine's Appium; `adb://` uses an adb server directly. Running a second copy of `leptoskit` remotely was the survey's suggestion for speed, and it remains the obvious next transport, but the first machine it was tried against already had an older `leptoskit` installed, which is exactly the version skew that approach has to solve first.

What made the agentless approach workable, found by probing a real Mac rather than assumed:

- **The login shell was Nushell.** sshd hands the command string to the login shell, and `2>&1`, `$VAR`, and `'\''` do not parse there. The command sent is `sh -c '<fixed bootstrap>' _ <base64 script>`, which reads the same in sh, bash, zsh, fish, and Nushell and leaves standard input and binary standard output alone.
- **Non-interactive SSH has a bare `PATH`.** `adb` lived under `~/Library/Android/sdk` with `ANDROID_HOME` unset, so the script adds the usual SDK locations itself rather than sourcing a login profile, which is slow and can print into a screenshot.
- **A fresh handshake per tool call is too slow.** A shared connection took a remote screenshot from 5.8 seconds to 1.5.
- **Names, not URLs, in documents.** A control document or MCP call names a registered remote. It cannot carry a URL, so untrusted input cannot make the machine open SSH connections to a host nobody registered.
- **An id is not proof of a machine.** Emulator serials such as `emulator-5554` repeat across machines. A bare `--device` that matches one device still fails when another remote did not answer, and asks for `--remote` or `--local`.

## Gaps, ranked, and where each stands

| #  | Gap                                                                  | Best reference                  | Status                                                                                                                    |
| -- | -------------------------------------------------------------------- | ------------------------------- | ------------------------------------------------------------------------------------------------------------------------- |
| 1  | Devices on other machines                                            | agent-device proxy, plain SSH   | **Built**: remotes over `ssh://` and `adb://`, merged inventory, `remote check` and `remote scan`.                        |
| 2  | A compact snapshot with refs that later steps target                 | agent-browser, Playwright MCP   | **Built** for Android without a driver and for Appium sessions; refs work across separate commands through a saved table. |
| 3  | "Unchanged" when the screen has not moved                            | MobileBuildMCP                  | **Built**: `unchanged_since` with the snapshot's hash.                                                                    |
| 4  | Screenshots a vision model accepts, with the coordinate scale stated | Maestro, Anthropic computer use | **Built** in the MCP `screenshot` tool. Region zoom and annotated refs are not.                                           |
| 5  | Housekeeping steps: open a URL, clear app data, wait, appearance     | mobile-mcp                      | **Built**. Orientation, clipboard, screen recording, and crash logs are not.                                              |
| 6  | A session that stays open between commands                           | agent-browser, agent-device     | Not built. Every command still opens and closes its own UI session; Android avoids this only because it needs no session. |
| 7  | Web and desktop snapshots                                            | agent-browser                   | Not built. `snapshot` covers Android, iOS, and macOS sessions; the web and Windows and Linux desktops still use `source`. |
| 8  | iOS simulator input without Appium                                   | MobileBuildMCP, idb             | Not built.                                                                                                                |
| 9  | Claims, so two agents do not drive one device                        | agent-device                    | Not built. With remotes the claim has to live on the device's machine to mean anything.                                   |
| 10 | Chorded keys, double and right clicks                                | vendor computer use             | Not built; `perform_actions` is the workaround.                                                                           |
| 11 | Reload and tap by devtools node                                      | Dart and Flutter MCP            | Not built. `inspect_tree` already reports frames, so a tap by node needs no driver.                                       |

## Order of work

1. Remotes. Done.
2. Snapshots with refs, the unchanged check, scaled screenshots, and the four housekeeping steps. Done.
3. A session that stays open between commands (gap 6). This is the largest remaining cost for iOS and the web, where every look and every tap pays for a session start.
4. Web snapshots (gap 7), which need the session from step 3 to be worth using.
5. Claims on the device's own machine (gap 9), once several agents share a farm.
6. Running `leptoskit` on the remote as a second SSH transport, with a version check, when a journey's round trips matter more than installing nothing.

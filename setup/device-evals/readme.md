# Device evals

These evals ask a small model to do ordinary things on a phone or a Mac, with only LeptosKit to do them. They answer one question: is `lk device`, or the MCP server that `lk mcp serve` starts, clear enough for an agent that has never seen it?

Each task is one sentence, such as "add a contact named Ada Lovelace". The runner prepares the device, starts the agent, and then checks the result itself: in the app's database, in the system's settings, or in what a page sent to the runner's own server. What the agent says about its work doesn't count.

## Run them

```sh
xcrun simctl create lk-evals "iPhone 17"
node setup/device-evals/run.mjs --suite ios --surface cli --device <udid> --lk target/debug/lk
```

The Android suite takes an emulator whose AVD is named `lk-…`, with Google's apps and root access:

```sh
sdkmanager "system-images;android-36;google_apis;arm64-v8a"
avdmanager create avd -n lk-evals -k "system-images;android-36;google_apis;arm64-v8a" -d pixel_8
emulator -avd lk-evals -no-window &
node setup/device-evals/run.mjs --suite android --surface mcp --device emulator-5554 --lk target/debug/lk
```

The `apksim` suite runs the LeptosKit Trail Maps app locally on Google's single-APK Android 17 simulator (booting a fresh headless instance automatically when `--device` is omitted):

```sh
node setup/device-evals/run.mjs --suite apksim --surface cli --agent agy --model gemini-helium-medium --app <path-to-debug.apk> --lk target/debug/lk
```

Both `ios` and `android` can drive an app made with LeptosKit too: `app/make.sh` builds it and prints its path, and `--app <path>` adds its tasks.

A device can also be attached to another machine that `lk device remote` reaches with `ssh`. Pass its name with `--remote`, and with `--host` an address of this machine that the device can open.

The iOS suite erases its simulator first, so it only takes one whose name starts with `lk-`. It needs an Appium server on port 4723; `setup/native-ui` holds the version that CI uses.

The Mac suite controls the Mac that it runs on, with `--kind macos`:

```sh
node setup/device-evals/run.mjs --suite mac --surface cli --lk target/debug/lk
```

It needs the same Appium server, `automationmodetool enable-automationmode-without-authentication` once, and a screen that stays unlocked. The agents use the real mouse and keyboard, so leave the Mac alone while a task runs. Between two tasks the suite waits for as long as someone uses the Mac, and for two minutes after that.

It quits the apps it uses after every task, but only those it started. It skips a task whose app is open already, or shows a window of someone's own. `agents/guard.mjs` stands between the agent and `lk` there and refuses every other app, but it can't see what someone does within one: in Finder an agent can reach every folder. `--without "Safari,System Settings"` leaves out the two apps that show a person's tabs and account.

| Option               | Meaning                                                                                                                                |
| -------------------- | -------------------------------------------------------------------------------------------------------------------------------------- |
| `--suite`            | A file in `tasks/`                                                                                                                     |
| `--surface`          | `cli` gives the agent a shell with `lk` and its skill, `mcp` only the MCP tools, `unaided` the same as `cli` without a word about `lk` |
| `--agent`            | `claude` (Claude Code), `opencode`, or `agy` (Antigravity); the chosen CLI has to be signed in                                         |
| `--model` `--effort` | `claude-haiku-5-5` and `low` unless given                                                                                              |
| `--remote`           | The name of a machine from `lk device remote`, for a device that is attached there                                                     |
| `--filter`           | Only the tasks whose id matches this pattern                                                                                           |
| `--host`             | The address of this machine as the device sees it, when the device is somewhere else                                                   |
| `--app`              | The path of the app that `app/make.sh` builds, as it prints it; adds the tasks in it                                                   |
| `--browser`          | The path of a `ChromePublic.apk`, for Android: the pages open in that Chromium instead of the emulator's own, older Chrome             |
| `--without`          | Apps to leave alone, with their tasks, as in `"Safari,System Settings"`; for the Mac suite                                             |
| `--repeat`           | How many times each task runs                                                                                                          |

## Read the results

Every run gets a directory under `target/device-evals` with `results.jsonl`, `summary.json`, and one directory for each task. `show.mjs` prints what the agent did in it:

```sh
node setup/device-evals/show.mjs target/device-evals/<run>/contacts-create
```

An `unaided` run also records `found`: whether the agent came across `lk device` through the installed skill alone.

A failure is worth reading, and so is a pass that took thirty calls. Look for commands the agent expected to exist, for errors that didn't say what to do instead, and for elements the snapshot left out or named badly. Those are what to fix.

## Limits

An agent gets `lk` and a few programs that read text, and nothing else. The runner doesn't start OpenCode unless OpenCode reports the same limits, and it stops a run in which an agent used something it wasn't given. When the model's account has too many sessions open, the runner waits and repeats the task.

Keep an agent away from devices and apps with a person's own data in them. The tasks change contacts, reminders, and settings.

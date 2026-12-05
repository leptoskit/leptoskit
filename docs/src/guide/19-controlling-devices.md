# Controlling devices, apps, and browsers

Testing tells you a build works on your machine. Building a product asks a different question: _what is on the screen of every device on my desk right now?_ An agent fixing a layout bug needs to boot a simulator, launch the app, tap through the flow, read what actually rendered, and see the logs — on an iPhone, an Android phone, a desktop app, and the website, in one loop.

`leptoskit device` answers that. One control document names a target and lists ordered steps; the same document runs from shell flags, from JSON piped into the CLI, or through an MCP server that agents connect to. Every step reports what it did and where its screenshots and logs landed.

## What is attached

`leptoskit device list` reads the machine directly — `simctl` for simulators, `devicectl` for connected iPhones, `adb` for Android devices and emulators and installed AVDs, plus the desktop and every browser whose driver is installed:

```sh
leptoskit device list            # a table for humans
leptoskit device list --json     # the same inventory for scripts
```

## One command at a time

Every action command prints a JSON outcome and exits non-zero when its step failed, so they compose in scripts and shell loops:

```sh
leptoskit device boot "278DD3BE-CDCE-4D60-B5CE-A998A979A078"   # a simulator UDID or AVD name
leptoskit device screenshot --device SM02E4060324957           # the whole screen, no driver needed
leptoskit device start-app --device SM02E4060324957 --identifier dev.example.app
leptoskit device tap --device emulator-5554 --app dev.example.app --locator-text "Sign in"
leptoskit device expect-text --device emulator-5554 --app dev.example.app --locator-id title --text "Welcome"
leptoskit device logs --device SM02E4060324957 --tail 100
leptoskit device install --kind android --device emulator-5554 --path app.apk
leptoskit device open --kind android --device emulator-5554 --app dev.example.app
leptoskit device sanity --kind android --device emulator-5554 --app dev.example.app --path app.apk
```

`--device` looks the id up in the inventory to pick the target kind; `--url https://example.com` targets a website; `--app` names the app a UI session attaches to (an installed identity, a path with a separator, or `desktop` for the whole screen on Windows and Linux).

## One document for whole journeys

The unit of composition is the [control document](https://leptoskit.dev/schemas/control.schema.json): a target and ordered steps, stopping at the first failure. `device run` reads it from a file or standard input:

```json
{
	"schema_version": 1,
	"target": {
		"kind": "ios_simulator",
		"device": "278DD3BE-CDCE-4D60-B5CE-A998A979A078",
		"application": { "kind": "identifier", "value": "dev.example.app" }
	},
	"steps": [
		{ "action": "boot" },
		{ "action": "start_app", "identifier": "dev.example.app" },
		{ "action": "tap", "locator": { "by": "text", "value": "Sign in" } },
		{
			"action": "expect_visible",
			"locator": { "by": "accessibility_id", "value": "email" }
		},
		{
			"action": "enter_text",
			"locator": { "by": "accessibility_id", "value": "email" },
			"text": "a@example.com"
		},
		{ "action": "screenshot", "label": "sign-in filled" },
		{ "action": "logs", "minutes": 2 }
	]
}
```

```sh
leptoskit device run --from journey.json
cat journey.json | leptoskit device run --from -
```

The reply reports every step with its status, any text it read, and its artifact paths; screenshots are real pixels and sources are the real accessibility tree or DOM.

### The steps

Driver steps work through one W3C session per run: `tap`, `enter_text`, `type_text`, `press_key`, `swipe`, `expect_visible`, `expect_absent`, `expect_text`, `alert_text`, `accept_alert`, `dismiss_alert`, `screenshot`, `source`, `native_command`, and `perform_actions` for raw W3C action sequences. `locator` picks controls by `accessibility_id`, `text`, `id`, `xpath` everywhere, or `css` on websites.

Device steps need no driver at all: `boot` and `shutdown` manage simulators and emulators, `start_emulator` boots an AVD detached and waits for it, `start_app` and `stop_app` launch and terminate installed apps, `install_app` installs an `.apk`, `.ipa`, or `.app` (on the desktop it checks that the path exists), `open_app` launches that app, `device_screenshot` captures the whole screen, `device_tap`, `device_swipe`, and `device_key` inject input on Android, and `logs` reads recent `logcat` or unified logs.

`tap_point`, `long_press`, `pan`, and `pinch` are driver steps. A tap does not move. A long press holds for 600 milliseconds when you leave the duration out, which is past a 500 millisecond long press. A pan drags from `start` to `end`. A pinch moves two pointers from `start_span` apart to `end_span` apart around one point. `inject_tap`, `inject_long_press`, `inject_pan`, and `inject_pinch` do the same without a UI session: `adb` on Android, including a two-finger pinch, and `xdotool` on Linux for the one-pointer gestures. `xdotool` cannot pinch.

## A sanity pass

`leptoskit device sanity` installs the package when you pass `--path`, opens `--app`, then runs the gestures that target can inject, and takes a screenshot when the injector can capture one.

| Target                      | Default injector | Gestures                    |
| --------------------------- | ---------------- | --------------------------- |
| Android, emulator or device | `adb`            | tap, long press, pan, pinch |
| iOS simulator, iOS device   | UI session       | tap, long press, pan, pinch |
| Linux                       | `xdotool`        | tap, long press, pan        |
| macOS, Windows              | UI session       | tap, long press, pan        |

`--driver` uses the UI session instead, which is how Linux pinches. A mouse session on macOS or Windows has one pointer, so pinch is reported as omitted rather than run. The reply is one JSON document: the step outcome, plus `gestures`, `omitted`, `arena`, and `notes`.

Android and Linux feed those pointers into the [gesture arena](38-gestures.md). A tap, a 600 millisecond hold, an 80 point drag, and a two-finger pinch are the same gestures `Gesture::tap`, `Gesture::long_press`, `Gesture::pan`, and `Gesture::pinch` recognize. On iOS, macOS, and Windows the widgets still receive presses and clicks; the controller injects the other gestures for the operating system.

### What each target needs

| Target          | Id             | UI steps need                             | Device steps work                       |
| --------------- | -------------- | ----------------------------------------- | --------------------------------------- |
| `ios_simulator` | simulator UDID | Appium with XCUITest                      | boot, shutdown, apps, screenshot, logs  |
| `ios_device`    | device UDID    | Appium with XCUITest                      | apps, (screenshot via the UI session)   |
| `android`       | adb serial     | Appium with UI Automator 2                | everything, including input and logs    |
| `macos`         | —              | Appium with Mac2, `--app` bundle id       | none; drive the app through the session |
| `windows`       | —              | Appium driver, `--app` or `--desktop`     | none; drive the app through the session |
| `linux`         | —              | KDE AT-SPI driver, `--app` or `--desktop` | none; drive the app through the session |
| `web`           | —              | the browser's own driver, spawned         | none; the session covers the page       |

Native UI sessions expect an Appium server at `LEPTOSKIT_APPIUM_ENDPOINT` (default `http://127.0.0.1:4723`) — the same provisioned drivers the native tests use. Website sessions spawn `chromedriver`, `geckodriver`, or `safaridriver` themselves (Safari needs "Allow remote automation" enabled once in Safari's Developer settings), run headless unless `headless` is `false`, and clean both the browser and the driver up when the run ends. Device steps shell out to the platform tools directly, so they work with no Appium server at all.

HarmonyOS devices cannot be driven yet; the experimental ArkUI host has no automation driver.

## Agents: MCP

`leptoskit mcp serve` speaks the Model Context Protocol on standard input and output, the way MCP clients launch servers:

```json
{
	"mcpServers": {
		"leptoskit": { "command": "leptoskit", "args": ["mcp", "serve"] }
	}
}
```

Four tools cover device control: `list_devices` reports the inventory, `control` runs a whole document (its JSON Schema ships with the tool, so clients validate journeys before sending them), `screenshot` returns the capture as image content with its saved path, so vision-capable agents see the screen inline, and `read_logs` reads recent Android or iOS simulator logs.

`leptoskit mcp http --port 7331` accepts the identical JSON-RPC messages as POST bodies on loopback — no MCP client required. The first start generates a bearer token, prints it once, and keeps it in a private file under your configuration directory; every start after that reuses it. Point your client's HTTP entry at the server with that token in an `Authorization` header:

```json
{
	"mcpServers": {
		"leptoskit": {
			"type": "http",
			"url": "http://127.0.0.1:7331",
			"headers": { "Authorization": "Bearer <the token from the printed path>" }
		}
	}
}
```

Direct calls carry the same header:

```sh
curl -s http://127.0.0.1:7331/ -H 'authorization: Bearer <the token>' -H 'content-type: application/json' -d '{"jsonrpc":"2.0","id":1,"method":"tools/call",
  "params":{"name":"control","arguments":{"target":{"kind":"web","url":"https://example.com"},
  "steps":[{"action":"screenshot","label":"landing"}]}}}'
```

Send every message with `content-type: application/json`. The server refuses anything a web page could send, so a site open in your browser cannot drive your devices: requests that carry an `Origin` header, other content types, and `Host` names other than the address it listens on. The tools drive real devices and spend your stored cloud credential, so requests without the token are refused before any tool runs — another user on the machine or a sandboxed process cannot use them just because it can reach the port. It listens on loopback by default; `--address` can expose it to the network, where the token travels in plain-text headers, so only do that on a network you trust.

The same document reaches all three surfaces: flags build one for a single command, `device run` takes the file, and the MCP tools take it as tool arguments.

## Agents: debugging a running app

A screenshot shows what went wrong on screen, but not why: which node is too wide, which class it has, which line built it, or what the query cache holds. `leptoskit dev` starts a devtools hub, and apps running with leptoskit's devtools report their element tree, layout, queries, and named state to it. The same `leptoskit mcp` server reads them through ten more tools. `leptoskit debug` prints the same tree, errors, and commits in the terminal, and `leptoskit debug open` prints the hub address so you can open the inspector.

| Tool                | What it does                                                                                                 |
| ------------------- | ------------------------------------------------------------------------------------------------------------ |
| `devtools_sessions` | Lists the apps reporting to the hub: id, app, platform, device, and what each can show.                      |
| `inspect_tree`      | Prints the element tree one node per line, with kind, text, classes, frame, and source line, to a `depth`.   |
| `inspect_node`      | Returns one node as JSON, with its match key, parent, source, frame, classes, text, and children.            |
| `explain_styles`    | Returns a node's active classes, and the declarations they resolved to when the app sends them.              |
| `query_cache`       | Returns the query cache and mutations, or one `key`.                                                         |
| `navigate`          | Opens a route in the app, such as `/settings`.                                                               |
| `highlight`         | Highlights a node; with `all_sessions`, the same node on every platform the app is running on, by match key. |
| `set_state`         | Sets a piece of named state the app exposes to the devtools. On native, a hot reload resets it.              |
| `runtime_errors`    | Lists plugin calls that failed or were cancelled, and server attempts that recorded an error.                |
| `performance`       | Lists render commits, and layout and draw time while profiling is on.                                        |

For example, with the web page and the iOS simulator both running under `leptoskit dev`, an agent asks for the iOS tree and then highlights a row everywhere:

```json
{ "name": "inspect_tree", "arguments": { "session": "ios", "depth": 3 } }
{ "name": "highlight", "arguments": { "session": "ios", "node": 42, "all_sessions": true } }
```

`session` takes a session id or the start of one, a platform such as `web` or `ios`, or the app's name. Leave it out when only one app is reporting; when several are, the tool lists them. Run the MCP server from the project: the tools find the hub through `.leptoskit/devtools.json`, which `leptoskit dev` writes, and say "no hub is running — start `leptoskit dev`" when there is none.

<Hero start="guide/01-installation.md">

# One Rust tree. Web DOM and real native widgets.

leptoskit is a full-stack Rust toolkit for building an app once—typed builder components, built-in Tailwind, backend RPC, database, auth, MCP, and cloud deploys—and rendering it directly to the browser DOM and as real native widgets on every platform.

</Hero>

<Cards>
	<Card title="Get started" href="guide/01-installation.md">
		Install the CLI (`leptoskit` / `lk`), scaffold a multi-platform workspace, and run it in minutes.
	</Card>
	<Card title="Build a shared screen" href="guide/07-shared-components.md">
		Compose screens with uppercase builder components, signals, and built-in Tailwind on every target.
	</Card>
	<Card title="Component library" href="components/readme.md">
		Interact with forms, overlays, navigation, and rich-content components live in your browser.
	</Card>
	<Card title="MCP and AI agents" href="guide/43-mcp.md">
		Expose a spec-compliant MCP server from your app, render generative UI, and drive live DevTools.
	</Card>
	<Card title="Ship to LeptosKit Cloud" href="guide/41-leptoskit-cloud.md">
		Launch a full-stack Rust app with Postgres, secrets, domains, and logs straight from `leptoskit.toml`.
	</Card>
	<Card title="Pick your platforms" href="platforms/readme.md">
		See what every target renders, how native hosts work, and where each platform stands today.
	</Card>
</Cards>

## What leptoskit is for

Most cross-platform toolkits make you choose between embedding a web view everywhere or maintaining separate UIs per platform—and then stitching together routing, data fetching, auth, databases, notifications, and deployment yourself. leptoskit brings the entire application into one Rust workspace configured by `leptoskit.toml`.

<!-- {=leptoskitOverview} -->

leptoskit is a full-stack Rust toolkit for taking an app from one codebase to every screen and to production:

- **One UI, real native widgets:** describe screens once as a tree of typed Rust builders (`View`, `Text`, `Button`, `TextInput`, `ScrollView`, …) styled with built-in Tailwind. On the web, `leptoskit_web` renders directly to the DOM with SSR, CSR, hydration, or partial-hydration islands; on macOS (AppKit), iOS (UIKit), Android, Linux (GTK 4), Windows (Win32), the terminal, browser extensions, and experimental HarmonyOS, Meta Quest, Wear OS, and watchOS it renders real native controls with no web view and built-in signed WebAssembly over-the-air updates.
- **Full-stack by default:** typed RPC queries, mutations, channels, and binary `LKW v1` wire transport (`leptoskit_rpc`, `leptoskit_wire`), file-based routing, cached queries, Rust-struct SQLite and Postgres schemas and SQL migrations (`leptoskit_db`), passkeys/OAuth/OIDC IdP (`leptoskit_auth`, `leptoskit_idp`), durable notifications and transactional HTML email (`leptoskit_notifications`, `leptoskit_email`), background jobs, real-time live queries, product analytics (`leptoskit_analytics`), and 95+ native device plugins live in one workspace configured by `leptoskit.toml`.
- **Built for AI agents:** compiler-checked builder syntax (`[lint] markup = "builder"`), first-class app MCP servers (`leptoskit::mcp` with OAuth 2.1, scoped PATs, MRTR confirmations, MCP Apps, and 10 provider plugins), a built-in CLI developer MCP server (`lk mcp serve` / `lk mcp http`) for live DevTools, reactive-graph forensics, offline crash replay, device control, and cloud deploys, safe runtime generative UI (`leptoskit_agent_ui`), offline-embedded `lk skill` docs, and `llms.txt` documentation.
- **Two clear ways to ship:** deploy straight from `leptoskit.toml` to **LeptosKit Cloud** (`lk cloud launch` / `lk deploy`), or self-host on your own Linux VMs with **OpenTofu + Kamal** (`lk infra`).

<!-- {/leptoskitOverview} -->

## A screen in leptoskit

A screen is a Rust function returning an `Element`. Built-in Tailwind utilities style it on the web and on native targets without a JavaScript build step:

```rust
use leptoskit::prelude::*;

#[component]
pub fn Welcome(name: &str, on_start: impl Fn() + Send + Sync + 'static) -> Element {
	View()
		.class("gap-4 rounded-2xl bg-white p-6 dark:bg-slate-900")
		.child(Text(format!("Hello, {name}")).class("text-2xl font-bold"))
		.child(Text("Your interface, everywhere.").class("text-slate-500"))
		.child(
			Button("Start")
				.class("rounded-lg bg-rose-500 px-4 py-2 text-white")
				.on_press(on_start),
		)
}
```

The same function renders as DOM elements in a browser and as `NSView`s, `UIView`s, Android views, GTK 4 widgets, Win32 controls, terminal cells, or ArkUI components natively. Start with the [shared components guide](guide/07-shared-components.md) and the [component catalog](reference/components.md).

## See it render

These screens are real leptoskit element trees running here as their web build: tap, type, and scroll in them. Switch any player to **AppKit** to see the same Rust tree committed as real macOS AppKit views rendered offscreen. [Explore all examples](examples.md).

<Gallery>
	<Play app="gallery" start="?screen=profile" title="Profile" description="A profile screen with a landscape header, an avatar overlapping it, Message and Follow buttons, a bio, a stats row, and three recent work thumbnails." native="https://f002.backblazeb2.com/file/leptoskit/examples/macos/profile.png">An avatar over the header and wrapping text measured with each platform's font metrics. Press **Follow**.</Play>
	<Play app="gallery" start="?screen=counter" title="Counter" description="A counter screen in the leptoskit palette: a large count of 12, a progress bar at 60%, and a round minus button beside an ember Add one button." native="https://f002.backblazeb2.com/file/leptoskit/examples/macos/counter.png">A centred card, a progress bar of nested flex boxes, and a pill button. Press **Add one**.</Play>
	<Play app="gallery" start="?screen=chat" title="Chat" description="A chat thread with grey incoming bubbles, indigo outgoing bubbles, an image message, a read receipt, and a message composer." native="https://f002.backblazeb2.com/file/leptoskit/examples/macos/chat.png">Bubbles capped with `max_width`, aligned by `align_self`. Type in the composer.</Play>
</Gallery>

## How the pieces fit

The logo is the architecture. The ember boxes are layout: elements placed by the layout engine and committed as native widgets. The mint piece is the next version of your interface arriving over the air and dropping into place. Hover over it at the top of this page.

Twenty crates make up the toolkit, from the `leptoskit` crate your app depends on to the renderers, the runtime that runs your interface on a device, and the services behind sign-in, data and deploys. [The crates](reference/crates.md) lists what each one does.

## Shipping your app

<!-- {=deploymentTracks} -->

| Track                         | Best for                                                                               | Primary commands                                                                     | What it manages                                                                                                                                                                          |
| ----------------------------- | -------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------ | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **LeptosKit Cloud** (managed) | Shipping fast with zero infrastructure boilerplate, including from AI agents           | `lk cloud login`, `lk cloud launch`, `lk deploy`, `lk cloud status`, `lk cloud logs` | Source archiving, OCI builds, rolling releases, scale-to-zero, managed Postgres, secrets vault, custom domains, notifications hub, and usage metering from `[cloud]` in `leptoskit.toml` |
| **Self-hosted** (`lk infra`)  | Running on your own Hetzner, DigitalOcean, or Linux servers with full provider control | `lk infra generate`, `lk infra plan`, `lk infra apply`, `lk deploy`                  | OpenTofu VMs/networks/Cloudflare tunnels, Kamal app + Postgres containers, and encrypted Restic backups (`infra.mode = "graph"` is experimental)                                         |

<!-- {/deploymentTracks} -->

See [LeptosKit Cloud](guide/41-leptoskit-cloud.md) for managed hosting or [Deploying a server](guide/24-deploying.md) for self-hosted infrastructure.

## Over-the-air updates

<!-- {=codePushOverview} -->

An installed native app is a thin platform host that runs your interface as a WebAssembly bundle inside an interpreter (`wasmi`) rather than shipping a web view or JavaScript runtime. When you ship a UI fix, `lk codepush publish` compiles a fresh `.wasm` guest, signs it with Ed25519, and uploads a versioned release manifest. Installed iOS and Android hosts verify the signature and host capability contract on startup, swap to the new guest without waiting for store review, and automatically roll back to the previous known-good bundle if the new guest fails to start.

<!-- {/codePushOverview} -->

[Code push](guide/05-code-push.md) covers Ed25519 keys, release signing, channels, hosting, provenance approvals, and rollback.

## Where things stand

leptoskit is explicit about what works today and where each platform still has gaps. Every platform page and the [plugin support matrix](platforms/plugin-inventory.md) maintain the full per-feature breakdown.

<Callout kind="note" title="Ready today">

- **Web & Server:** Direct browser DOM renderer, Async SSR, single-pass hydration, partial-hydration islands, `wasm-opt`, Axum server toolkit (`LeptoskitRoutes`, `ShellOptions`, `SsrOptions`, readiness, graceful shutdown), and service workers.
- **UI & Components:** Shared flexbox/grid layout engine (`leptoskit_yoga`), built-in Tailwind compiler with `[theme]` CSS tokens and `[theme.fonts]`, full form primitives (`Form`, `TextInput`, `PasswordInput`, `Select`, `NumberInput`, `DatePicker`, `TimePicker`, `DateTimePicker`, `FileInput`, `ColorPicker`, `RichText`, `Link`), composable UI kit (`AlertDialog`, `Sheet`, `Tooltip`, `Callout`, `Accordion`, `Breadcrumb`, `Pagination`, `SegmentedControl`, `Avatar`, `Skeleton`, `EmptyState`, `StatCard`), toasts, tables, virtualized lists, and typed `l10n` translations.
- **Native Hosts:** Real widget backends and generated hosts for macOS, iOS, Android, Linux, Windows, browser extensions (Chromium, Firefox, Safari), and the terminal, plus Wasm code push on iOS and Android.
- **Full-Stack & AI:** File routes, typed RPC (`LKW v1` binary wire + TypeScript/OpenAPI generation), cached queries, real-time live queries/channels/presence, SQLite/Postgres `leptoskit_db`, passkey/OAuth/OIDC sign-in, durable notifications + push (APNs/FCM/Web Push) + transactional email, product analytics, embedded admin console, app MCP servers (`leptoskit::mcp`), CLI developer MCP (`lk mcp`), `leptoskit_agent_ui`, trace flight recorder/replay, and LeptosKit Cloud / `lk infra` deploys.

</Callout>

### Platform status at a glance

| Target                                       | Maturity     | Key working capabilities                                                                                                                                                                                                    | Notable current gaps                                                                                                                                                                       |
| -------------------------------------------- | ------------ | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| [Web](platforms/web.md)                      | Production   | Full DOM, SSR, hydration, islands, transforms, animations, motion, `Scene3d` (WebGPU/WebGL2), Rive, `CanvistEditor`, Web Push                                                                                               | No `exiting` / `layout_transition` animations; CSS shadows, gradients, and filters not in shared utility compiler                                                                          |
| [Browser extensions](platforms/extension.md) | Production   | Popup, side panel/sidebar, options, new tab, isolated Shadow DOM content scripts, devtools panel, `lk publish` for Chrome/FF/Edge                                                                                           | Safari omits side panel, new tab, and devtools panel (browser limits); Mac App Store Safari host still needs sandboxing                                                                    |
| [iOS & iPadOS](platforms/ios.md)             | Active       | All built-in controls, code push, custom fonts, transforms/animations, Metal `Scene3d`, Rive, passkeys/Sign in with Apple, Live Activities, WidgetKit snapshots                                                             | `Checkbox`/`Radio` drawn via `UIButton`; narrower VoiceOver roles; per-edge borders & system italic upright; custom widgets empty until registered; gestures press-only                    |
| [Android](platforms/android.md)              | Active       | All built-in controls, code push, custom fonts, transforms/animations, italic & per-edge borders, OpenGL ES/Vulkan `Scene3d`, Rive, Credential Manager passkeys, foldables, Android 16+ Live Updates, intents, exact alarms | Narrower TalkBack roles; custom widgets empty until registered; generated host gestures press-only (backend arena supports full gestures); OAuth needs Chrome 137+ Auth Tab                |
| [macOS](platforms/macos.md)                  | Active       | All built-in controls, custom fonts, transforms/animations, Metal `Scene3d`, Rive, passkeys, file drop, AppKit menu/tray/window APIs                                                                                        | No automatic code push checks; per-edge borders & system italic upright; generated Swift host ships minimal Edit menu; gestures press-only                                                 |
| [Linux](platforms/windows-linux.md)          | Active       | All built-in controls (GTK 4), italic & per-edge borders, Rust `Sync`/`Worker`/`Async` plugins, browser OAuth + Secret Service                                                                                              | System font only; no code push checks, animations/transforms, `Scene3d`, passkeys, or `TextArea` placeholder; live regions need GTK 4.14+                                                  |
| [Windows](platforms/windows-linux.md)        | Active       | All built-in controls (Win32), shared Rust `Sync`/`Worker`/`Async` plugins (`http`, `sqlite`, `store`, `shell`, `clipboard`, …)                                                                                             | `Switch` drawn as checkbox; non-antialiased rounded corners; system font & font line-height only; no code push checks, animations/transforms, `Scene3d`, or auto `web-auth`/`secure-store` |
| [Terminal](platforms/tui.md)                 | Active       | All built-in controls except `Rive`, `on_key` / controlled focus, styled text runs, shared Rust plugins                                                                                                                     | User's terminal font only; `Image`/`Vector`/`Scene3d` draw placeholders; no RTL reordering or programmatic scroll                                                                          |
| [HarmonyOS](platforms/harmonyos.md)          | Experimental | 8 core components via ArkUI + Node-API, italic & per-edge borders, sync Rust + ArkTS plugins (`posture`, `health`, wearables)                                                                                               | Other components error; no code push, dark mode, RTL, custom fonts, or worker/async Rust plugins; not yet run on device CI                                                                 |
| [Meta Quest & Horizon](platforms/quest.md)   | Experimental | Quest APK + OpenXR immersive `Scene3d` + `lk publish quest`; Horizon Worlds `horizon/ui` templates + MHCP web-zip packaging                                                                                                 | Not yet verified on physical Quest hardware or in Horizon Worlds Desktop Editor; immersive mode renders 3D only                                                                            |
| [Wear OS & watchOS](platforms/watch.md)      | Experimental | `WatchApp` / `WearableApp` surfaces (pages, tiles, glances, complications) with layout budgets, Gradle/Xcode build wiring                                                                                                   | No automated watch emulator/simulator CI, code push, or store watch-track upload automation                                                                                                |

The [platforms overview](platforms/readme.md#cross-cutting-notes) adds the notes that apply across platforms: styling, native media, plugin storage, DevTools, Cloud and the server framework.

## For coding agents and LLMs

Every page in this book is published as plain Markdown via [llms.txt](llms.txt) and the single-file [llms-full.txt](llms-full.txt). Even without network access, the CLI ships the complete agent skill offline: run `lk skill list`, `lk skill show <topic>`, or `lk skill install`, and connect your editor to `lk mcp serve` for live DevTools, trace forensics, and cloud tooling.

To contribute to leptoskit itself, start with [CONTRIBUTING.md](https://github.com/leptoskit/leptoskit/blob/main/CONTRIBUTING.md).

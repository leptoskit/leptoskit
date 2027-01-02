<Hero start="guide/01-installation.md" next="overview.md" next-label="How leptoskit works">

# leptoskit documentation

leptoskit is a full-stack Rust toolkit. Build an app once, with its backend in the same codebase, and it renders to the browser DOM and as real native widgets everywhere.

</Hero>

## Explore the docs

<Cards>
	<Card title="Building UI" href="guide/07-shared-components.md" level="3">
		Compose screens from builder functions such as `View`, `Text`, and `Button`, with signals and built-in Tailwind on every target.
	</Card>
	<Card title="Component gallery" href="components/readme.md" level="3">
		Interact with forms, overlays, navigation, and rich-content components live in your browser.
	</Card>
	<Card title="Platforms" href="platforms/readme.md" level="3">
		See what every target renders, how native hosts work, and where each platform stands today.
	</Card>
	<Card title="Project structure" href="platforms/code-reuse.md" level="3">
		Share code across platforms, add a file or a dependency for one platform, embed in host projects, and keep several apps in one workspace.
	</Card>
	<Card title="Motion and media" href="guide/32-animations.md" level="3">
		Animations on every platform, scroll and entrance motion on the web, Rive, sound, 3D scenes, and headsets.
	</Card>
	<Card title="Accessibility" href="guide/15-accessibility.md" level="3">
		The ARIA roles and states every platform maps for its screen reader, and ready-made accessible widget behaviour.
	</Card>
	<Card title="Backend and data" href="guide/06-server-functions.md" level="3">
		Typed server functions, a database with migrations, and real-time screens, in the same Rust codebase.
	</Card>
	<Card title="Sign-in and identity" href="guide/23-sign-in.md" level="3">
		Passkeys, passwords, other sites' sign-in, organizations, and single sign-on, with the screens already built.
	</Card>
	<Card title="Services and notifications" href="guide/32-services.md" level="3">
		App services, product analytics, and notifications, from sending them to the inbox on the device.
	</Card>
	<Card title="AI and agents" href="guide/43-mcp.md" level="3">
		Expose a spec-compliant MCP server from your app, render generative UI, and drive live DevTools.
	</Card>
	<Card title="Quality and debugging" href="guide/08-testing.md" level="3">
		Tests that drive the real apps, DevTools, the runtime's log, crash replay from traces, linting, and formatting.
	</Card>
	<Card title="Shipping and production" href="guide/39-choosing-how-to-deploy.md" level="3">
		Deploy to servers you own with `leptoskit infra`, or launch on LeptosKit Cloud, an invite-only pilot for now; both read the same `leptoskit.toml`.
	</Card>
	<Card title="Reference" href="reference/components.md" level="3">
		Every component's API, the crates, the configuration schema, and the RPC wire format.
	</Card>
</Cards>

## Start in three steps

You need Rust, installed with [rustup](https://rustup.rs). Then install the CLI, create an app, and run it:

```bash
cargo install leptoskit_cli --locked
leptoskit new my_app
cd my_app && leptoskit dev
```

`leptoskit dev` (`lk dev` for short) serves the app at `http://127.0.0.1:3000` and opens it in every simulator and desktop shell this machine can run. [Installation](guide/01-installation.md) checks your setup first, and the [playground](https://leptoskit.dev/play/) runs a component in your browser with nothing installed.

## A screen in leptoskit

A screen is a Rust function returning an `Element`. Built-in Tailwind utilities style it on the web and on native targets without a JavaScript build step:

```rust
use leptoskit::prelude::*;

#[component]
pub fn Welcome(
	name: &str,
	on_start: impl Fn() + Send + Sync + 'static,
) -> Element {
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

The same function renders as DOM elements in a browser and as AppKit views (`NSView`), UIKit views (`UIView`), Android views, GTK 4 widgets, Win32 controls, terminal cells, or ArkUI components natively. Start with the [shared components guide](guide/07-shared-components.md) and the [component API reference](reference/components.md). [Examples](examples.md) runs a dozen screens like it in your browser, each beside the same tree drawn by real AppKit views.

## Where things stand

The web and browser extensions are in production. iOS, Android, macOS, Linux, Windows and the terminal render every built-in control and are in active development. Local Android development defaults to [apksim](platforms/android.md#choose-an-android-runtime) on Apple Silicon Macs and x86-64 Linux with Google’s Android CLI. Use the emulator for Play services, cameras, video recording or API levels other than 37. HarmonyOS, Meta Quest and the watches are experimental. [Where each platform stands](platforms/readme.md#where-each-platform-stands) lists what works on each today and its gaps, and the [plugin support matrix](platforms/plugin-inventory.md) goes feature by feature.

## For coding agents and LLMs

Every page in this book is published as plain Markdown via [llms.txt](llms.txt) and the single-file [llms-full.txt](llms-full.txt). Even without network access, the CLI ships the complete agent skill offline: run `lk skill list`, `lk skill show <topic>`, or `lk skill install`, and connect your editor to `lk mcp serve` for live DevTools, trace forensics, and cloud tooling.

To contribute to leptoskit itself, start with [CONTRIBUTING.md](https://github.com/leptoskit/leptoskit/blob/main/CONTRIBUTING.md).

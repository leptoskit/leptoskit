<Hero start="guide/01-installation.md" next="overview.md" next-label="How leptoskit works">

# leptoskit documentation

leptoskit is a full-stack Rust toolkit. Build an app once, with its backend in the same codebase, and it renders to the browser DOM and as real native widgets everywhere.

</Hero>

## Start in three steps

You need Rust, installed with [rustup](https://rustup.rs). Then install the CLI, create an app, and run it:

```bash
cargo install leptoskit_cli --locked
leptoskit new my_app
cd my_app && leptoskit dev
```

`leptoskit dev` serves the app at `http://127.0.0.1:3000` and opens it in every simulator and desktop shell this machine can run, rebuilding on save. The CLI also answers to `lk` for short, as some guides write it. [Installation](guide/01-installation.md) checks your setup with `leptoskit doctor`, and [Creating a project](guide/02-creating.md) walks through what you just made, and [How leptoskit works](overview.md) shows how the pieces fit. To try it before installing anything, the [playground](https://leptoskit.dev/play/) compiles and runs a component in your browser.

## Explore the docs

<Cards>
	<Card title="Building UI" href="guide/07-shared-components.md" level="3">
		Compose screens from builder functions such as `View`, `Text` and `Button`, with signals and built-in Tailwind on every target.
	</Card>
	<Card title="Component gallery" href="components/readme.md" level="3">
		Interact with forms, overlays, navigation, and rich-content components live in your browser.
	</Card>
	<Card title="Platforms" href="platforms/readme.md" level="3">
		See what every target renders, how native hosts work, and where each platform stands today.
	</Card>
	<Card title="Backend and data" href="guide/06-server-functions.md" level="3">
		Typed server functions, a database with migrations, and real-time screens, in the same Rust codebase.
	</Card>
	<Card title="Sign-in and identity" href="guide/23-sign-in.md" level="3">
		Passkeys, passwords, other sites' sign-in, organizations, and single sign-on, with the screens already built.
	</Card>
	<Card title="AI and agents" href="guide/43-mcp.md" level="3">
		Expose a spec-compliant MCP server from your app, render generative UI, and drive live DevTools.
	</Card>
	<Card title="Shipping and production" href="guide/39-choosing-how-to-deploy.md" level="3">
		Deploy to servers you own with `leptoskit infra`, or launch on LeptosKit Cloud; both read the same `leptoskit.toml`.
	</Card>
	<Card title="Reference" href="reference/components.md" level="3">
		Every component's API, the crates, the configuration schema, and the RPC wire format.
	</Card>
</Cards>

Also in the docs:

- [Project structure](platforms/code-reuse.md)
- [Accessibility and gestures](guide/15-accessibility.md)
- [Motion and media](guide/32-animations.md)
- [Services and notifications](guide/32-services.md)
- [Quality and debugging](guide/08-testing.md)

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

The same function renders as DOM elements in a browser and as AppKit views (`NSView`), UIKit views (`UIView`), Android views, GTK 4 widgets, Win32 controls, terminal cells, or ArkUI components natively. Start with the [shared components guide](guide/07-shared-components.md) and the [component API reference](reference/components.md).

## Where things stand

The web and browser extensions are in production. iOS, Android, macOS, Linux, Windows and the terminal render every built-in control and are in active development. HarmonyOS, Meta Quest and the watches are experimental. [Where each platform stands](platforms/readme.md#where-each-platform-stands) lists what works on each today and its gaps, and the [plugin support matrix](platforms/plugin-inventory.md) goes feature by feature.

## See it render

This screen is a real leptoskit element tree running here as its web build: press **Add one**. Switch the player to **AppKit** to see the same Rust tree committed as real macOS AppKit views rendered offscreen. [Examples](examples.md) has a dozen more.

<Gallery>
	<Play app="gallery" start="?screen=counter" title="Counter" description="A counter screen: a large count of 12, a progress bar at 60%, and a round minus button beside an Add one button." native="https://f002.backblazeb2.com/file/leptoskit/examples/macos/counter.png">A centred card, a progress bar of nested flex boxes, and a pill button. Press **Add one**.</Play>
</Gallery>

## For coding agents and LLMs

Every page in this book is published as plain Markdown via [llms.txt](llms.txt) and the single-file [llms-full.txt](llms-full.txt). Even without network access, the CLI ships the complete agent skill offline: run `lk skill list`, `lk skill show <topic>`, or `lk skill install`, and connect your editor to `lk mcp serve` for live DevTools, trace forensics, and cloud tooling.

To contribute to leptoskit itself, start with [CONTRIBUTING.md](https://github.com/leptoskit/leptoskit/blob/main/CONTRIBUTING.md).
